"""Send a small preview of the current execution target to the desktop."""
import sys
import threading


def window_target(device):
    from win32gui import GetWindowText, IsWindow
    from win32process import GetWindowThreadProcessId

    hwnd = getattr(device, 'root_handle_num', 0)
    pid = device.desktop_pid()
    if not hwnd or not IsWindow(hwnd) or GetWindowThreadProcessId(hwnd)[1] != pid:
        raise RuntimeError('未找到配置的窗口，请打开游戏并检查窗口设置')
    device._desktop_assert_selected_window()
    return dict(hwnd=hwnd, pid=pid, title=GetWindowText(hwnd))


def configured_window_target(config):
    if not config.script.desktop.enable:
        raise RuntimeError('模拟器请使用自身窗口查看游戏画面')
    from module.device.method.desktop_impl import DesktopWindow

    # Resolve the same window as the task without initializing a capture device.
    device = DesktopWindow()
    device.config = config
    pid, hwnd = device._desktop_locate_window()
    device.root_handle = str(pid)
    device.root_handle_num = hwnd
    return window_target(device)


def install_task_preview(script, emit):
    subscription = 0
    changed = threading.Event()

    def listen():
        nonlocal subscription
        for line in sys.stdin:
            subscription = int(line) if line.strip().isdigit() else 0
            changed.set()
        subscription = 0
        changed.set()

    def publish_target():
        previous = None
        while True:
            changed.wait(timeout=0.1 if subscription else None)
            changed.clear()
            current = subscription
            if not current:
                continue
            # Reading the cached device lets the task own initialization and rebinding.
            device = vars(script).get('device')
            target = None
            if device is not None and getattr(device, 'is_desktop', True):
                try:
                    target = window_target(device)
                except Exception:
                    # Windows can disappear between validation and reading the title.
                    pass
            if (current, target) != previous:
                emit(dict(event='preview_target', id=current, data=target))
                previous = (current, target)

    if sys.stdin is not None:
        threading.Thread(target=listen, daemon=True).start()
        threading.Thread(target=publish_target, daemon=True).start()


def open_capture_device(name):
    from module.config.config import Config
    from module.device.device import Device
    from module.device.method.windows import Window
    from module.exception import DesktopWindowNotFound

    class PreviewConfig(Config):
        def save(self):
            # Device discovery may populate derived settings in memory.
            pass

    class PreviewDevice(Device):
        def desktop_bind_pid(self, pid, hwnd=0, just_launched=True):
            self.root_handle = str(pid)
            self.root_handle_num = hwnd
            self.is_desktop_window = True

        def desktop_window_restore_if_minimized(self, wait=3.0):
            return False

        def _desktop_assert_window_pos(self, hwnd):
            pass

    config = PreviewConfig(name)
    device = PreviewDevice.__new__(PreviewDevice)
    try:
        Window.__init__(device, config)
    except DesktopWindowNotFound:
        raise RuntimeError('未找到配置的窗口，请打开游戏并检查窗口设置') from None
    return device


def capture_device_frame(device):
    from win32gui import IsIconic, IsWindow

    if not device.root_handle_num or not IsWindow(device.root_handle_num):
        raise RuntimeError('未找到配置的窗口，请打开游戏并检查窗口设置')
    if IsIconic(device.root_handle_num):
        raise RuntimeError('窗口已最小化，请恢复窗口后刷新画面')
    device._desktop_assert_selected_window()
    return device.screenshot_window_background()
