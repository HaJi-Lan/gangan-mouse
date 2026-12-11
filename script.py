# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey

from datetime import datetime
from pathlib import Path
from typing import TYPE_CHECKING
import os
import re
import time

from cached_property import cached_property

from module.base.utils import load_module
from module.exception import GameNotRunningError, RequestHumanTakeover, TaskEnd
from module.logger import logger

if TYPE_CHECKING:
    from module.config.config import Config
    from module.device.device import Device


class Script:
    def __init__(self, config_name: str ='oas') -> None:
        logger.hr('Start', level=0)
        self.state_queue = None
        self.config_name = config_name

    @cached_property
    def config(self) -> "Config":
        try:
            from module.config.config import Config
            config = Config(config_name=self.config_name)
            return config
        except RequestHumanTakeover:
            logger.critical('Request human takeover')
            exit(1)
        except Exception as e:
            logger.exception(e)
            exit(1)

    @cached_property
    def device(self) -> "Device":
        try:
            from module.device.device import Device
            device = Device(config=self.config)
            return device
        except RequestHumanTakeover:
            logger.critical('Request human takeover')
            exit(1)
        except Exception as e:
            logger.exception(e)
            exit(1)

    def save_error_log(self):
        """
        Save last 60 screenshots in ./log/error/<timestamp>
        Save logs to ./log/error/<timestamp>/log.txt
        """
        from module.base.utils import save_image
        from module.handler.sensitive_info import (handle_sensitive_image,
                                                   handle_sensitive_logs)
        if self.config.script.error.save_error:
            if not os.path.exists('./log/error'):
                os.mkdir('./log/error')
            folder_name = str(int(time.time() * 1000))
            folder = f'./log/error/{folder_name}'
            logger.warning(f'Saving error: {folder}')
            logger.info('保存详细错误的日志和截图到路径:')
            logger.info(f'{str( Path.cwd() / "log" / "error" / folder_name)}')
            os.mkdir(folder)
            for data in self.device.screenshot_deque:
                image_time = datetime.strftime(data['time'], '%Y-%m-%d_%H-%M-%S-%f')
                image = handle_sensitive_image(data['image'])
                save_image(image, f'{folder}/{image_time}.png')
            with open(logger.log_file, 'r', encoding='utf-8') as f:
                lines = f.readlines()
                start = 0
                for index, line in enumerate(lines):
                    line = line.strip(' \r\t\n')
                    if re.match('^═{15,}$', line):
                        start = index
                lines = lines[start - 2:]
                lines = handle_sensitive_logs(lines)
            with open(f'{folder}/log.txt', 'w', encoding='utf-8') as f:
                f.writelines(lines)

    def run(self, command: str) -> bool:
        """Run one task in this process."""
        task = None
        try:
            device = self.device
            device.stuck_record_clear()
            device.click_record_clear()
            if not device.app_is_running():
                raise GameNotRunningError('请先登录游戏，再手动执行任务')
            device.screenshot()
            module_name = 'script_task'
            module_path = Path.cwd() / 'tasks' / command / (module_name + '.py')
            logger.info(f'module_path: {module_path}, module_name: {module_name}')
            task_module = load_module(module_name, str(module_path))
            task = task_module.ScriptTask(config=self.config, device=device)
            task.run()
        except TaskEnd:
            if task is not None and self._limit_reached(task):
                from tasks.Script.config_optimization import LimitReachedAction
                if self.config.script.optimization.limit_reached_action == LimitReachedAction.GOTO_MAIN:
                    from tasks.GameUi.page import page_main
                    task.goto_page(page_main)
            return True
        except GameNotRunningError as error:
            logger.error(error)
            return False
        except Exception as error:
            logger.exception(error)
            if 'device' in vars(self):
                self.save_error_log()
                from tasks.Utils.post_diagnotor import PostDiagnotor, AnalyzeType
                image = getattr(self.device, 'image', None)
                if image is not None and PostDiagnotor().handle(error, command, image) == AnalyzeType.SoulOverflow:
                    logger.warning('御魂已满，请清理背包')
            return False
        return True

    @staticmethod
    def _limit_reached(task) -> bool:
        """Return whether a task ended after reaching its configured time or count limit."""
        start_time = getattr(task, 'start_time', None)
        limit_time = getattr(task, 'limit_time', None)
        if start_time is not None and limit_time is not None:
            if datetime.now() - start_time >= limit_time:
                return True

        current_count = getattr(task, 'current_count', None)
        limit_count = getattr(task, 'limit_count', None)
        return current_count is not None and limit_count is not None and current_count >= limit_count
