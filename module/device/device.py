from collections import deque
from time import sleep

from module.base.timer import Timer
from module.base.utils import ensure_time
from module.device.control import Control
from module.device.desktop_device import DesktopDevice
from module.device.screenshot import Screenshot
from module.exception import (DesktopWindowNotFound, GameNotRunningError, GameStuckError,
                              GameTooManyClickError, RequestHumanTakeover)
from module.logger import logger


class DeviceChecks:
    detect_record = set()
    click_record = deque(maxlen=15)
    stuck_timer = Timer(60, count=60).start()
    stuck_timer_long = Timer(300, count=300).start()
    stuck_long_wait_list = ['BATTLE_STATUS_S', 'PAUSE', 'LOGIN_CHECK', 'PREPARE_BEFORE_BATTLE']

    @staticmethod
    def sleep(seconds):
        sleep(ensure_time(seconds))

    def stuck_record_add(self, button):
        """
        当你要设置这个时候检测为长时间的时候，你需要在这里添加
        如果取消后，需要在`stuck_record_clear`中清除
        :param button:
        :return:
        """
        self.detect_record.add(str(button))
        logger.info(f'Add stuck record: {button}')

    def stuck_record_clear(self):
        self.detect_record = set()
        self.stuck_timer.reset()
        self.stuck_timer_long.reset()

    def stuck_record_check(self):
        """
        Raises:
            GameStuckError:
        """
        reached = self.stuck_timer.reached()
        reached_long = self.stuck_timer_long.reached()

        if not reached:
            return False
        if not reached_long:
            for button in self.stuck_long_wait_list:
                if button in self.detect_record:
                    return False

        logger.warning('Wait too long')
        logger.warning(f'Waiting for {self.detect_record}')
        self.stuck_record_clear()

        if self.app_is_running():
            raise GameStuckError(f'Wait too long')
        else:
            raise GameNotRunningError('Game died')

    def handle_control_check(self, button):
        self.stuck_record_clear()
        self.click_record_add(button)
        self.click_record_check()

    def click_record_add(self, button):
        self.click_record.append(str(button))

    def click_record_clear(self):
        self.click_record.clear()

    def click_record_remove(self, button):
        """
        Remove a button from `click_record`

        Args:
            button (Button):

        Returns:
            int: Number of button removed
        """
        removed = 0
        for _ in range(self.click_record.maxlen):
            try:
                self.click_record.remove(str(button))
                removed += 1
            except ValueError:
                # Value not in queue
                break

        return removed

    def click_record_check(self):
        """
        Raises:
            GameTooManyClickError:
        """
        count = {}
        for key in self.click_record:
            count[key] = count.get(key, 0) + 1
        count = sorted(count.items(), key=lambda item: item[1], reverse=True)
        if count[0][1] >= 10:
            logger.warning(f'Too many click for a button: {count[0][0]}')
            logger.warning(f'History click: {[str(prev) for prev in self.click_record]}')
            self.click_record_clear()
            raise GameTooManyClickError(f'Too many click for a button: {count[0][0]}')
        if len(count) >= 2 and count[0][1] >= 6 and count[1][1] >= 6:
            logger.warning(f'Too many click between 2 buttons: {count[0][0]}, {count[1][0]}')
            logger.warning(f'History click: {[str(prev) for prev in self.click_record]}')
            self.click_record_clear()
            raise GameTooManyClickError(f'Too many click between 2 buttons: {count[0][0]}, {count[1][0]}')

    def disable_stuck_detection(self):
        """
        Disable stuck detection and its handler. Usually uses in semi auto and debugging.
        """
        logger.info('Disable stuck detection')

        def empty_function(*arg, **kwargs):
            return False

        self.click_record_check = empty_function
        self.stuck_record_check = empty_function


class Device(DeviceChecks, DesktopDevice, Screenshot, Control):
    is_desktop = True

    def __new__(cls, config=None):
        if cls is Device and isinstance(config, str):
            from module.config.config import Config
            config = Config(config)
        if cls is Device and config is not None and not config.script.desktop.enable:
            from module.device.emulator_device import EmulatorDevice
            return EmulatorDevice(config)
        return super().__new__(cls)

    def __init__(self, config):
        if isinstance(config, str):
            from module.config.config import Config
            config = Config(config)
        try:
            super().__init__(config)
        except DesktopWindowNotFound:
            if not self._desktop_ensure_launched():
                raise RequestHumanTakeover('Desktop client window not found and auto-launch failed') from None
            super().__init__(config)
        self.screenshot_interval_set()
        self.desktop_window_set_size()

    def screenshot(self):
        self.stuck_record_check()
        if not self.desktop_window_exists():
            raise GameNotRunningError('Desktop client window not found')
        return super().screenshot()

    def app_is_running(self):
        return self.desktop_window_exists() and self._desktop_login_done

    def app_start(self):
        if not self._desktop_ensure_launched():
            raise GameNotRunningError('Desktop client auto-launch failed')
        self.desktop_window_set_size()

    def app_stop(self):
        return self.desktop_stop_client()
