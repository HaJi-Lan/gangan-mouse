"""Android emulator device used when desktop client mode is disabled."""

# Install the package metadata shim before importing the Android backends.
from module.device import pkg_resources
from module.device.app_control import AppControl
from module.device.device import DeviceChecks
from module.device.emulator_control import Control
from module.device.emulator_screenshot import Screenshot
from module.device.platform2 import Platform
from module.exception import EmulatorNotRunningError, RequestHumanTakeover
from module.logger import logger


class EmulatorDevice(DeviceChecks, Platform, Screenshot, Control, AppControl):
    is_desktop = False

    def __init__(self, config):
        try:
            super().__init__(config)
        except EmulatorNotRunningError as error:
            if self.emulator_instance is None or not self.emulator_start():
                raise RequestHumanTakeover(str(error)) from error
            super().__init__(config)

        if self.config.script.device.emulatorinfo_type == 'auto':
            _ = self.emulator_instance
        self.screenshot_interval_set()
        if self.config.script.device.screenshot_method == 'auto':
            self.run_simple_screenshot_benchmark()

    def screenshot(self):
        self.stuck_record_check()
        return super().screenshot()

    def capture_emulator_frame(self):
        method = self.config.script.device.screenshot_method
        return self.screenshot_methods.get(method, self.screenshot_adb)()

    def run_simple_screenshot_benchmark(self):
        """
        Perform a screenshot method benchmark, test 3 times on each method.
        The fastest one will be set into config.
        """
        logger.info('run_simple_screenshot_benchmark')
        # Check resolution first
        # self.resolution_check_uiautomator2()
        # Perform benchmark
        from module.daemon.benchmark import Benchmark
        try:
            bench = Benchmark(config=self.config, device=self)
            method = bench.run_simple_screenshot_benchmark()
        finally:
            vars(self).pop('stuck_record_check', None)
            vars(self).pop('click_record_check', None)
        if not method:
            raise RequestHumanTakeover('No usable emulator screenshot method found')
        self.config.script.device.screenshot_method = method
        self.config.save()
