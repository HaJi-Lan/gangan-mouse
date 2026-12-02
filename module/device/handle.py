from module.config.config import Config
from module.device.method.desktop_impl import DesktopWindow
from module.exception import DesktopWindowNotFound
from module.logger import logger


class Handle(DesktopWindow):
    is_desktop_window = True
    screenshot_size = (1280, 720)

    def __init__(self, config):
        logger.hr('Handle')
        if not hasattr(self, 'config'):
            self.config = Config(config, task=None) if isinstance(config, str) else config
        self.root_handle_title = ''
        self.root_handle_num = 0
        self.root_handle = ''
        pid, hwnd = self._desktop_locate_window()
        if pid and hwnd:
            self.desktop_bind_pid(pid, hwnd, just_launched=False)
            logger.info(f'Desktop client window bound: PID={pid}, hwnd={hwnd}')
            return
        if pid:
            logger.info(f'Desktop client process alive (PID={pid}) but window not ready yet')
        raise DesktopWindowNotFound('Desktop client window not found')

    @property
    def screenshot_handle_num(self):
        return self.root_handle_num
