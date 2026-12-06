"""Inspect, arrange and close desktop game windows."""
import time
from pathlib import Path
from subprocess import TimeoutExpired

import psutil
from pywintypes import error as Win32Error
from win32api import EnumDisplayMonitors, GetMonitorInfo
from win32con import HWND_TOP, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWMAXIMIZED, WM_CLOSE
from win32gui import GetClientRect, GetWindowPlacement, GetWindowRect, IsIconic, PostMessage, SetWindowPos

from module.device.method.desktop_impl import (
    desktop_selected_window, desktop_window_identity, dpi_awareness, list_desktop_windows)
from module.exception import RequestHumanTakeover


def monitors():
    with dpi_awareness():
        screens = [GetMonitorInfo(handle) for handle, _, _ in EnumDisplayMonitors()]
    screens.sort(key=lambda screen: (not screen['Flags'] & 1, screen['Work']))
    return [dict(device=screen['Device'], work=screen['Work']) for screen in screens]


def window_geometry(target):
    _, hwnd = desktop_selected_window(target)
    left, top, right, bottom = GetWindowRect(hwnd)
    minimized = IsIconic(hwnd)
    maximized = GetWindowPlacement(hwnd)[1] == SW_SHOWMAXIMIZED
    return hwnd, (left, top, right, bottom), minimized, maximized


def inspect_windows(windows):
    result = []
    with dpi_awareness():
        for window in windows:
            try:
                hwnd, rect, minimized, maximized = window_geometry(window['target'])
                frame = window_frame(hwnd, rect)
            except (Win32Error, RequestHumanTakeover):
                continue
            result.append(dict(window, rect=rect, frame=frame, minimized=bool(minimized), maximized=maximized))
    return result


def window_frame(hwnd, rect):
    _, _, width, height = GetClientRect(hwnd)
    return max(0, rect[2] - rect[0] - width), max(0, rect[3] - rect[1] - height)


def fit_window(cell, frame):
    width, height = cell
    frame_width, frame_height = frame
    # Keep the game client at 16:9 inside the tile, accounting for its frame.
    client_width = min(width - frame_width, (height - frame_height) * 16 // 9)
    if client_width < 2:
        raise ValueError('网格太小，无法容纳客户区')
    return client_width + frame_width, (client_width * 9 + 8) // 16 + frame_height


def window_rect_in_cell(cell, frame, center):
    x, y, width, height = cell
    window_width, window_height = fit_window((width, height), frame)
    if center:
        x += (width - window_width) // 2
        y += (height - window_height) // 2
    return x, y, x + window_width, y + window_height


def place_window(hwnd, original, cell, *, center=False):
    flags = SWP_NOZORDER | SWP_NOACTIVATE

    def set_rect(rect):
        left, top, right, bottom = rect
        SetWindowPos(hwnd, HWND_TOP, left, top, right - left, bottom - top, flags)

    frame = window_frame(hwnd, original)
    target = window_rect_in_cell(cell, frame, center)
    if original == target:
        return
    set_rect(target)
    try:
        actual = GetWindowRect(hwnd)
        # Moving to another display can change the non-client size.
        new_frame = window_frame(hwnd, actual)
        if new_frame != frame:
            target = window_rect_in_cell(cell, new_frame, center)
            set_rect(target)
            actual = GetWindowRect(hwnd)
        if actual != target:
            raise ValueError('窗口未采用网格尺寸，可能已达到最小尺寸')
    except (ValueError, Win32Error):
        set_rect(original)
        raise


def arrange_windows(device, positions, windows, *, quarters=False):
    work = next((screen['work'] for screen in monitors() if screen['device'] == device), None)
    if work is None:
        raise ValueError('显示器已断开，请刷新窗口与屏幕')
    if not isinstance(positions, list) or not positions:
        raise ValueError('请选择要排列的窗口')
    if quarters and len(positions) != 4:
        raise ValueError('请选择 4 个窗口参与四分屏')
    available = {window['target']: window for window in windows}
    requested = {}
    for entry in positions:
        if not isinstance(entry, dict):
            raise ValueError('窗口位置格式无效')
        target, cell = entry.get('target'), entry.get('cell')
        if (not isinstance(target, str) or target in requested
                or not isinstance(cell, list) or len(cell) != 4
                or any(type(value) is not int for value in cell)):
            raise ValueError('窗口位置格式无效或包含重复窗口')
        x, y, width, height = cell
        if not (width > 0 and height > 0 and work[0] <= x <= work[2] - width
                and work[1] <= y <= work[3] - height):
            raise ValueError('网格超出显示器工作区，请刷新窗口与屏幕')
        requested[target] = cell

    errors = []
    moved = 0
    with dpi_awareness():
        for target, cell in requested.items():
            window = available.get(target)
            if window is None:
                errors.append(f'窗口 {target.split(":", 1)[0]} 已关闭或不可用')
                continue
            label = window['bound_to'] or window['title']
            try:
                hwnd, rect, minimized, maximized = window_geometry(target)
                if minimized or maximized:
                    raise ValueError('请先把窗口恢复为普通大小')
                if window['fixed_position']:
                    raise ValueError('运行中的配置设置了固定坐标，请先清除该设置或停止配置')
                place_window(hwnd, rect, cell, center=quarters)
                moved += 1
            except (Win32Error, RequestHumanTakeover, ValueError) as exc:
                errors.append(f'{label} · HWND {int(window["hwnd"]):#X}：{exc}')
    return dict(moved=moved, errors=errors)


def close_desktop_client(window, unselected_pids, selected):
    target = window['target']
    pid, _ = desktop_selected_window(target)
    if pid in unselected_pids:
        return
    process = psutil.Process(pid)
    if process.create_time() != float(target.rsplit(':', 1)[1]):
        return
    if Path(process.exe()).name.lower() not in ('onmyoji.exe', 'onmyoji_future.exe'):
        return
    # The game may leave an in-game exit prompt open. End the client only if
    # it owns no other game window outside the user's selection.
    for other in list_desktop_windows(selectable=True):
        if other['pid'] == pid and desktop_window_identity(other['hwnd'], pid) not in selected:
            return
    process.kill()


def close_windows(targets, windows, running_configs, stop_config):
    if (not isinstance(targets, list) or not targets
            or not all(isinstance(target, str) for target in targets)
            or len(set(targets)) != len(targets)):
        raise ValueError('请选择要关闭的窗口，窗口不能重复')
    available = {window['target']: window for window in windows}
    selected = set(targets)
    unselected_pids = {window['pid'] for window in windows if window['target'] not in selected}
    errors = []
    pending = {}
    for target in targets:
        window = available.get(target)
        if window is None:
            errors.append(f'窗口 {target.split(":", 1)[0]} 已关闭或不可用')
            continue
        label = f'{window["bound_to"] or window["title"]} · HWND {window["hwnd"]:#X}'
        try:
            _, hwnd = desktop_selected_window(target)
            if window['bound_to'] in running_configs:
                stop_config(window['bound_to'])
                _, hwnd = desktop_selected_window(target)
            PostMessage(hwnd, WM_CLOSE, 0, 0)
        except (Win32Error, RequestHumanTakeover, OSError, TimeoutExpired) as exc:
            errors.append(f'{label}：{exc}')
            continue
        pending[target] = label

    def wait_for_close(seconds):
        deadline = time.monotonic() + seconds
        while pending:
            for target in list(pending):
                window = available[target]
                if desktop_window_identity(window['hwnd'], window['pid']) != target:
                    del pending[target]
                    closed.append(target)
            if not pending or time.monotonic() >= deadline:
                break
            time.sleep(0.05)

    closed = []
    wait_for_close(0.5)
    attempted_pids = set()
    for target in pending:
        window = available[target]
        if window['pid'] in attempted_pids:
            continue
        attempted_pids.add(window['pid'])
        try:
            close_desktop_client(window, unselected_pids, selected)
        except (psutil.NoSuchProcess, RequestHumanTakeover):
            pass
        except psutil.AccessDenied:
            pending[target] += '（Windows 拒绝结束客户端进程）'
    wait_for_close(1.0)
    errors.extend(f'{label}：窗口仍未关闭' for label in pending.values())
    return dict(closed=closed, errors=errors)
