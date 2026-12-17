"""Rust device/vision adapter; original Python methods remain available for comparison."""
import atexit
import json
import mmap
import os
import subprocess
import threading
import queue
import time
import uuid


def array_bytes(array):
    if array.size and array.flags.c_contiguous:
        return memoryview(array).cast('B')
    return array.tobytes()


class NativeClient:
    def __init__(self, executable):
        self.executable = executable
        self.lock = threading.RLock()
        self.frame_mapping = None
        self.frame_name = None
        self._spawn()
        atexit.register(self.close)
        reply, _ = self.request('ping')
        self.features = frozenset(reply.get('features', ()))

    def _spawn(self):
        self.process = subprocess.Popen([self.executable, '--native-worker'], stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=None,
            creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        self.responses = queue.Queue()
        process, responses = self.process, self.responses

        def read():
            try:
                while True:
                    line = process.stdout.readline()
                    if not line:
                        raise RuntimeError('Rust device worker exited')
                    response = json.loads(line)
                    data = bytearray(response['bytes'])
                    # Release the view and buffer before blocking on the next response.
                    with memoryview(data) as view:
                        offset = 0
                        while offset < len(view):
                            count = process.stdout.readinto(view[offset:])
                            if not count:
                                raise RuntimeError('Rust device worker returned an incomplete frame')
                            offset += count
                    responses.put((response, data))
                    del data
            except Exception as error:
                responses.put(error)
        self.reader = threading.Thread(target=read, daemon=True)
        self.reader.start()

    def _stop(self, kill=False):
        if kill and self.process.poll() is None:
            self.process.kill()
        if self.process.stdin and not self.process.stdin.closed:
            try:
                self.process.stdin.close()
            except OSError:
                pass
        try:
            self.process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.reader.join(timeout=2)
        self.process.stdout.close()

    def request(self, command, payload=b'', timeout=30, **fields):
        with self.lock:
            if self.process.poll() is not None:
                self._stop()
                self._spawn()
            parts = payload if isinstance(payload, tuple) else (payload,)
            request = dict(fields, command=command, bytes=sum(map(len, parts)))
            self.process.stdin.write(json.dumps(request).encode('utf-8') + b'\n')
            for part in parts:
                self.process.stdin.write(part)
            self.process.stdin.flush()
            try:
                received = self.responses.get(timeout=timeout)
            except queue.Empty:
                self._stop(kill=True)
                if command in ('desktop_press', 'desktop_input'):
                    from module.exception import RequestHumanTakeover
                    raise RequestHumanTakeover('Rust input timed out; stop to avoid duplicate clicks')
                raise RuntimeError(f'Rust {command} timed out after {timeout}s')
            if isinstance(received, Exception):
                self._stop(kill=True)
                if command in ('desktop_press', 'desktop_input'):
                    from module.exception import RequestHumanTakeover
                    raise RequestHumanTakeover('Rust input connection lost; stop to avoid duplicate clicks')
                raise received
            response, data = received
            if not response['ok']:
                error = response['error']
                if command in ('desktop_press', 'desktop_input') and 'Windows error 5:' in error:
                    from module.exception import RequestHumanTakeover
                    raise RequestHumanTakeover(
                        'Windows blocked mouse input to the selected desktop client. '
                        'Run GanganMouse and the selected client at the same permission level. '
                        'If the client runs as administrator, run GanganMouse as administrator too.'
                    ) from RuntimeError(error)
                raise RuntimeError(error)
            return response, data

    def close(self):
        atexit.unregister(self.close)
        with self.lock:
            self._stop()
            if self.frame_mapping is not None:
                self.frame_mapping.close()
                self.frame_mapping = None

    def capture(self, hwnd, width, height, pid=None):
        fields = dict(hwnd=hwnd, width=width, height=height, client=True)
        if pid is not None:
            fields['pid'] = pid
        size = width * height * 3
        with self.lock:
            if os.name == 'nt' and 'shared_frame' in self.features and 0 < size <= 64 * 1024 * 1024:
                try:
                    if self.frame_mapping is None or len(self.frame_mapping) != size:
                        if self.frame_mapping is not None:
                            self.frame_mapping.close()
                            self.frame_mapping = None
                        self.frame_name = 'Local\\GanganMouseFrame-' + uuid.uuid4().hex
                        self.frame_mapping = mmap.mmap(-1, size, tagname=self.frame_name)
                    reply, data = self.request('capture', shared_frame=self.frame_name, timeout=3, **fields)
                    if reply.get('shared_bytes') == size and not data:
                        # Each returned frame owns its bytes, including frames retained by the task.
                        with memoryview(self.frame_mapping) as view:
                            return reply, bytearray(view)
                    if len(data) == size:
                        return reply, data
                    raise RuntimeError('Rust capture returned an incomplete frame')
                except (OSError, ValueError):
                    pass
                except RuntimeError as error:
                    if str(error) != 'shared frame mapping unavailable':
                        raise
            return self.request('capture', timeout=3, **fields)

    def match(self, source, template):
        response, _ = self.request('match', (array_bytes(source), array_bytes(template)),
            width=source.shape[1], height=source.shape[0],
            template_width=template.shape[1], template_height=template.shape[0])
        return response['score'], (response['x'], response['y'])

    def match_map(self, source, template, mask=None):
        import numpy as np
        payload = (array_bytes(source), array_bytes(template))
        if mask is not None:
            payload += (array_bytes(mask),)
        reply, data = self.request('match_map', payload, width=source.shape[1], height=source.shape[0],
            template_width=template.shape[1], template_height=template.shape[0],
            channels=1 if source.ndim == 2 else source.shape[2], masked=mask is not None)
        return np.frombuffer(data, dtype='<f4').reshape(reply['height'], reply['width'])


def install_native_backend():
    executable = os.environ.get('GANGAN_NATIVE_EXE')
    mode = os.environ.get('GANGAN_NATIVE_MODE', 'rust')
    if not executable or mode == 'python':
        return
    import cv2
    import numpy as np
    from module.atom import image as rule_images
    from module.device.method.windows_impl import Window
    from module.device.method.desktop_impl import dpi_awareness
    from module.base.cBezier import human_track
    from module.logger import logger
    from module.exception import RequestHumanTakeover
    from win32gui import GetClientRect

    client = NativeClient(executable)
    original_desktop = Window.screenshot_desktop_bitblt
    original_press = Window._desktop_press
    original_move = Window.move_desktop_window_message
    original_draw = Window.draw_window_message

    class RuleVision:
        def __getattr__(self, key):
            return getattr(cv2, key)

        def matchTemplate(self, source, template, method, result=None, mask=None):
            supported = (method == cv2.TM_CCOEFF_NORMED and result is None
                and source.dtype == np.uint8 and template.dtype == np.uint8
                and source.ndim == template.ndim and source.ndim in (2,3)
                and source.shape[0] >= template.shape[0] and source.shape[1] >= template.shape[1]
                and (source.ndim == 2 or source.shape[2] == template.shape[2] == 3)
                and (mask is None or mask.dtype == np.uint8 and mask.shape == template.shape[:2]))
            if not supported:
                return cv2.matchTemplate(source, template, method, result=result, mask=mask)
            actual = client.match_map(source, template, mask)
            if mode == 'compare':
                reference = cv2.matchTemplate(source, template, method, mask=mask)
                a = np.nan_to_num(actual,nan=-1,posinf=-1,neginf=-1)
                b = np.nan_to_num(reference,nan=-1,posinf=-1,neginf=-1)
                if not np.allclose(a,b,atol=0.0001,rtol=0.0001):
                    logger.warning(f'Rust template comparison: max difference={np.max(np.abs(a-b)):.6f}')
                return reference
            return actual

    def capture(window):
        window.desktop_window_restore_if_minimized()
        window._desktop_assert_window_pos(window.root_handle_num)
        with dpi_awareness():
            left, top, right, bottom = GetClientRect(window.screenshot_handle_num)
        width, height = right - left, bottom - top
        if width <= 0 or height <= 0:
            raise RequestHumanTakeover('Desktop client window is minimized, screenshot unavailable')
        hwnd = window.screenshot_handle_num
        pid = window.desktop_pid()
        for attempt in range(2):
            try:
                _, data = client.capture(hwnd, width, height, pid=pid)
                image = np.frombuffer(data, np.uint8).reshape(height, width, 3)
                break
            except RuntimeError as error:
                if str(error) in ('invalid window handle', 'window owner changed'):
                    raise RequestHumanTakeover('Desktop target window is no longer available') from error
                if attempt:
                    raise
                logger.warning(f'Rust capture failed, retrying: {error}')
                time.sleep(0.05)
        # A static game view may be valid for arbitrarily long; only fully black frames are tracked.
        if image.any():
            window._native_black_since = None
        else:
            now = time.monotonic()
            since = getattr(window, '_native_black_since', None)
            if since is None:
                window._native_black_since = now
                logger.warning('Desktop client screenshot is black')
            elif now - since >= 15:
                raise RequestHumanTakeover('Desktop client screenshot has remained black for 15 seconds')
        target = window.screenshot_size
        if (width, height) != target:
            image = cv2.resize(image, target)
        if mode == 'compare':
            reference = original_desktop(window)
            logger.info(f'Rust capture comparison: shape={image.shape}, mean difference={np.abs(image.astype(float)-reference).mean():.3f}')
            return reference
        return image

    def desktop_press(window, x, y, seconds):
        if mode == 'compare':
            return original_press(window, x, y, seconds)
        window.desktop_window_restore_if_minimized()
        if 'desktop_input' in client.features:
            return desktop_input(window, (x, y), 'press', hold=float(seconds))
        window.move_desktop_window_message(x, y)
        px, py = window.desktop_message_coord(x, y)
        client.request('desktop_press', hwnd=window.root_handle_num,
                       x=int(px), y=int(py), seconds=float(seconds), timeout=max(30,seconds+5))

    def desktop_input(window, target, operation, end=None, hold=0, drag=()):
        target = tuple(map(int, target))
        start = getattr(window, '_desktop_cursor', None)
        trace = []
        if start is not None and start != target:
            trace = human_track(start, target, interval=window.DESKTOP_MOVE_STEP)
            if len(trace) > window.DESKTOP_MOVE_MAX_POINTS:
                step = len(trace) / window.DESKTOP_MOVE_MAX_POINTS
                trace = [trace[int(i * step)] for i in range(window.DESKTOP_MOVE_MAX_POINTS)]
        moves = [[float(x), float(y)] for x, y in trace] + [list(target)]
        end = tuple(map(int, end)) if end is not None else target
        width, height = window.screenshot_size
        vw, vh = window.desktop_client_size_virtual()
        client.request('desktop_input', hwnd=window.root_handle_num, pid=window.desktop_pid(), operation=operation,
                       moves=moves, end=end, hold=hold, drag=drag, width=width, height=height,
                       virtual_width=vw, virtual_height=vh,
                       timeout=max(30, hold + sum(step['delay'] for step in drag) + 5))
        window._desktop_cursor = end

    def desktop_move(window, x, y):
        if mode == 'compare' or 'desktop_input' not in client.features:
            return original_move(window, x, y)
        desktop_input(window, (x, y), 'move')

    def desktop_draw(window, points):
        if mode == 'compare' or 'desktop_input' not in client.features:
            return original_draw(window, points)
        window.desktop_window_restore_if_minimized()
        trace = [point for p1, p2 in zip(points, points[1:])
                 for point in human_track(p1, p2, interval=10)]
        drag = [dict(point=[float(x), float(y)],
                     delay=0.08 if len(trace) - index <= 3 else
                     (10 + int(np.random.randint(-2, 2))) / 1000.0)
                for index, (x, y) in enumerate(trace)]
        desktop_input(window, points[0], 'drag', end=points[-1], hold=0.05, drag=drag)

    rule_images.cv2 = RuleVision()
    Window.screenshot_desktop_bitblt = capture
    Window._desktop_press = desktop_press
    Window.move_desktop_window_message = desktop_move
    Window.draw_window_message = desktop_draw
    logger.info(f'Rust device/vision backend active: {mode}; template maps use Rust; OCR uses RapidOCR with ONNX Runtime')
    return client
