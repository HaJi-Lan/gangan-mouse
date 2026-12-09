# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
import os
import json
import yaml

from filelock import FileLock
from datetime import datetime

from module.config.atomicwrites import atomic_write
from module.logger import logger

DEFAULT_TIME = datetime(2023, 1, 1, 0, 0)

LEGACY_SCHEDULE_FIELDS = (
    'next_run', 'priority', 'success_interval', 'failure_interval',
    'server_update', 'delay_date', 'float_time',
)


def remove_legacy_schedule(data: dict) -> bool:
    changed = False
    for task in data.values():
        if not isinstance(task, dict) or not isinstance(task.get('scheduler'), dict):
            continue
        scheduler = task['scheduler']
        for field in LEGACY_SCHEDULE_FIELDS:
            if field in scheduler:
                del scheduler[field]
                changed = True
    restart = data.get('restart')
    if isinstance(restart, dict) and 'tasks_config_reset' in restart:
        del restart['tasks_config_reset']
        changed = True
    return changed


def remove_legacy_restart_settings(data: dict) -> bool:
    restart = data.get('restart')
    script = data.get('script')
    harvest = restart.get('harvest_config') if isinstance(restart, dict) else None
    desktop = script.get('desktop') if isinstance(script, dict) else None
    changed = False
    for settings, fields in (
        (restart, ('scheduler',)),
        (harvest, ('enable_jade', 'enable_sign', 'enable_sign_999', 'enable_soul', 'enable_ap')),
        (desktop, ('restart_when_window_exists',)),
    ):
        if isinstance(settings, dict):
            for field in fields:
                if field in settings:
                    del settings[field]
                    changed = True
    return changed


def migrate_legacy_config(path) -> bool:
    if not path.is_file() or path.is_symlink():
        return False
    with FileLock(f'{path}.lock', timeout=5):
        try:
            data = json.loads(path.read_text(encoding='utf-8'))
        except FileNotFoundError:
            return False
        if not isinstance(data, dict):
            return False
        schedule_removed = remove_legacy_schedule(data)
        restart_removed = remove_legacy_restart_settings(data)
        if not (schedule_removed or restart_removed):
            return False
        with atomic_write(path, overwrite=True, encoding='utf-8', newline='') as file:
            json.dump(data, file, indent=2, ensure_ascii=False)
        return True


def filepath_config(filename, mod_name='script') -> str:
    """
    返回配置文件的路径
    """
    if mod_name == 'script':
        return os.path.join('./config', f'{filename}.json')
    else:
        return os.path.join('./config', f'{filename}.{mod_name}.json')


def read_file(file: str):
    """
    Read a file, support both .yaml and .json format.
    Return empty dict if file not exists.

    Args:
        file (str):

    Returns:
        dict, list:
    """
    folder = os.path.dirname(file)
    if not os.path.exists(folder):
        os.mkdir(folder)

    if not os.path.exists(file):
        return {}

    _, ext = os.path.splitext(file)
    lock = FileLock(f"{file}.lock")
    with lock:
        logger.debug(f'read: {file}')
        if ext == '.yaml':
            with open(file, mode='r', encoding='utf-8') as f:
                s = f.read()
                data = list(yaml.safe_load_all(s))
                if len(data) == 1:
                    data = data[0]
                if not data:
                    data = {}
                return data
        elif ext == '.json':
            with open(file, mode='r', encoding='utf-8') as f:
                s = f.read()
                return json.loads(s)
        else:
            logger.warning(f'Unsupported config file extension: {ext}')
            return {}


def write_file(file: str, data):
    """
    Write data into a file, supports both .yaml and .json format.

    Args:
        file (str):
        data (dict, list):
    """
    folder = os.path.dirname(file)
    if not os.path.exists(folder):
        os.mkdir(folder)

    _, ext = os.path.splitext(file)
    lock = FileLock(f"{file}.lock")
    with lock:
        logger.debug(f'write: {file}')
        if ext == '.yaml':
            with atomic_write(file, overwrite=True, encoding='utf-8', newline='') as f:
                if isinstance(data, list):
                    yaml.safe_dump_all(data, f, default_flow_style=False, encoding='utf-8', allow_unicode=True,
                                       sort_keys=False)
                else:
                    yaml.safe_dump(data, f, default_flow_style=False, encoding='utf-8', allow_unicode=True,
                                   sort_keys=False)
        elif ext == '.json':
            with atomic_write(file, overwrite=True, encoding='utf-8', newline='') as f:
                s = json.dumps(data, indent=2, ensure_ascii=False, sort_keys=False, default=str)
                f.write(s)
        else:
            logger.warning(f'Unsupported config file extension: {ext}')


def convert_to_underscore(text: str) -> str:
    """
    大驼峰形式的字符串转换为下划线形式的字符串，并在数字前插入下划线。如果字符串中已经包含下划线，则会直接返回原始字符串。
    :param text:
    :return:
    """
    if '_' in text:
        # If text already contains underscore, assume it's in the correct format
        return text
    text = text.replace(' ', '')

    result = ''
    for i, char in enumerate(text):
        if char.isupper():
            if i > 0 and (text[i-1].islower() or (i < len(text) - 1 and text[i+1].islower())):
                # Insert underscore before uppercase letter, except at the beginning
                result += '_'
            result += char.lower()
        elif char.isdigit():
            if i > 0 and (text[i-1].isalpha() or (i < len(text) - 1 and text[i+1].isalpha())):
                # Insert underscore before digit, except at the beginning
                result += '_'
            result += char
        else:
            result += char

    return result


def desktop_mode_enabled(config) -> bool:
    """是否启用桌面客户端模式（script.desktop.enable）。"""
    return bool(config.script.desktop.enable)
