import time

import cv2
from numpy import frombuffer, random
from win32api import MAKELONG, PostMessage, SendMessage
from win32con import MK_LBUTTON, SRCCOPY, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE
from win32gui import DeleteObject, GetClientRect, GetDC
from win32ui import CreateBitmap, CreateDCFromHandle

from module.base.cBezier import human_track
from module.device.handle import Handle
from module.device.method.desktop_impl import dpi_awareness
from module.exception import RequestHumanTakeover


class Window(Handle):
    DESKTOP_MOVE_STEP = 60
    DESKTOP_MOVE_MAX_POINTS = 12

    def screenshot_window_background(self):
        return self.screenshot_desktop_bitblt()

    def screenshot_desktop_bitblt(self):
        """桌面客户端后台截图：在 DPI 感知上下文内对客户区 DC 做 BitBlt。

        客户端按物理像素原生渲染，感知上下文里取到的就是物理客户区（1280x720），
        与资产 1:1，客户区 DC 原点即画面左上角、不含标题栏，故无偏移、无缩放。
        """
        self.desktop_window_restore_if_minimized()
        # 多开摆位重断言：客户端启动后会自行挪回屏幕中央，只在启动时摆一次压不住
        self._desktop_assert_window_pos(self.root_handle_num)
        with dpi_awareness():
            client_rect = GetClientRect(self.screenshot_handle_num)
            widthScreen = client_rect[2] - client_rect[0]
            heightScreen = client_rect[3] - client_rect[1]
            if widthScreen <= 0 or heightScreen <= 0:
                # 最小化时客户区为 0x0，取不到内容（窗口被遮挡则可以）
                raise RequestHumanTakeover(
                    'Desktop client window is minimized, screenshot unavailable. '
                    '请恢复游戏窗口（可被其他窗口遮挡，但不能最小化）'
                )
            hwndDc = GetDC(self.screenshot_handle_num)
            mfcDc = CreateDCFromHandle(hwndDc)
            saveDc = mfcDc.CreateCompatibleDC()
            saveBitMap = CreateBitmap()
            saveBitMap.CreateCompatibleBitmap(mfcDc, widthScreen, heightScreen)
            saveDc.SelectObject(saveBitMap)
            saveDc.BitBlt((0, 0), (widthScreen, heightScreen), mfcDc, (0, 0), SRCCOPY)
            signedIntsArray = saveBitMap.GetBitmapBits(True)
            imgSrceen = frombuffer(signedIntsArray, dtype='uint8')
            imgSrceen.shape = (heightScreen, widthScreen, 4)
            imgSrceen = cv2.cvtColor(imgSrceen, cv2.COLOR_BGR2RGB)
            DeleteObject(saveBitMap.GetHandle())
            saveDc.DeleteDC()
            mfcDc.DeleteDC()
        # 客户端锁定大小导致未校准到目标尺寸时兜底缩放，保证与资产同尺寸
        target_w, target_h = self.screenshot_size
        if (widthScreen, heightScreen) != (target_w, target_h):
            imgSrceen = cv2.resize(imgSrceen, (target_w, target_h))
        return imgSrceen

    def desktop_message_coord(self, x, y) -> tuple:
        """把资产坐标（截图空间 1280x720）换算成窗口消息坐标。

        截图在 DPI 感知上下文内取得，是物理像素；PostMessage 由 DPI-unaware 的
        OAS 进程发出，lParam 会被系统按虚拟化空间解释，两者相差系统缩放比。
        """
        target_w, target_h = self.screenshot_size
        virtual_w, virtual_h = self.desktop_client_size_virtual()
        return int(round(x * virtual_w / target_w)), int(round(y * virtual_h / target_h))

    def _desktop_press(self, x: int, y: int, press_time: float) -> None:
        """后台按下并保持 press_time 秒。

        客户端是鼠标语义（不是模拟器的触摸协议），控件依赖 hover 状态，必须先把
        鼠标沿轨迹移到目标点再按下；抬起后补一次移动刷新悬停状态。
        """
        self.desktop_window_restore_if_minimized()
        hwnd = self.root_handle_num
        self.move_desktop_window_message(x, y)
        lparam = MAKELONG(*self.desktop_message_coord(x, y))
        PostMessage(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, lparam)
        time.sleep(press_time)
        PostMessage(hwnd, WM_LBUTTONUP, 0, lparam)
        SendMessage(hwnd, WM_CAPTURECHANGED, 0, 0)
        PostMessage(hwnd, WM_MOUSEMOVE, 0, lparam)

    def click_window_message(self, x: int, y: int, fast: bool = False):
        """桌面客户端后台点击，入参为客户区（1280x720）坐标。

        按压时长只保留随机抖动：点击由客户端按 down/up 事件判定，不需要真人按压。
        """
        press_time: float = (random.randint(10, 25) if fast else random.randint(30, 60)) / 1000.0
        self._desktop_press(x, y, press_time)

    def long_click_window_message(self, x: int, y: int, duration: float):
        """桌面客户端后台长按，duration 单位秒。"""
        self._desktop_press(x, y, duration)

    def move_desktop_window_message(self, x: int, y: int) -> None:
        """桌面客户端后台鼠标移动：从上一落点沿拟人轨迹移到 (x, y)，入参为资产坐标。

        _desktop_cursor 记录当前位置，使连续操作之间的移动连贯。移动只为让客户端
        更新悬停状态，因此按 DESKTOP_MOVE_STEP 取点并抽稀到点数上限，
        长距离移动的耗时与距离解耦。
        """
        hwnd = self.root_handle_num
        start = getattr(self, '_desktop_cursor', None)
        target = (int(x), int(y))

        def post_move(px, py):
            PostMessage(hwnd, WM_MOUSEMOVE, 0, MAKELONG(*self.desktop_message_coord(px, py)))

        if start is None or start == target:
            # 没有历史位置（首次操作）或原地不动：直接发一次移动
            post_move(target[0], target[1])
            self._desktop_cursor = target
            return
        trace = human_track(start, target, interval=self.DESKTOP_MOVE_STEP)
        if len(trace) > self.DESKTOP_MOVE_MAX_POINTS:
            step = len(trace) / self.DESKTOP_MOVE_MAX_POINTS
            trace = [trace[int(i * step)] for i in range(self.DESKTOP_MOVE_MAX_POINTS)]
        for px, py in trace:
            post_move(px, py)
        post_move(target[0], target[1])
        self._desktop_cursor = target

    def swipe_window_message(self, startPos: list, endPos: list) -> None:
        self.draw_window_message((startPos, endPos))

    def draw_window_message(self, points) -> None:
        """按住鼠标依次经过客户区坐标，再在最后一个点松开。"""
        self.desktop_window_restore_if_minimized()
        hwnd = self.root_handle_num
        interval: int = 10
        start, end = points[0], points[-1]
        trace = [point for p1, p2 in zip(points, points[1:])
                 for point in human_track(p1, p2, interval=interval)]
        # 先移到起点再按下：客户端靠 hover 状态识别拖拽
        self.move_desktop_window_message(*start)
        start_lparam = MAKELONG(*self.desktop_message_coord(*start))
        PostMessage(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, start_lparam)
        # 最后几个点放慢，避免被判定为瞬移
        manual_control: int = 3
        total_len: int = len(trace)
        for index, pos in enumerate(trace):
            lparam = MAKELONG(*self.desktop_message_coord(pos[0], pos[1]))
            PostMessage(hwnd, WM_MOUSEMOVE, MK_LBUTTON, lparam)
            if manual_control >= total_len - index:
                time.sleep(0.08)
            else:
                time.sleep((interval + random.randint(-2, 2)) / 1000.0)
        time.sleep(0.05)
        end_lparam = MAKELONG(*self.desktop_message_coord(*end))
        PostMessage(hwnd, WM_LBUTTONUP, 0, end_lparam)
        SendMessage(hwnd, WM_CAPTURECHANGED, 0, 0)
        self._desktop_cursor = (int(end[0]), int(end[1]))
