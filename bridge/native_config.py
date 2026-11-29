"""Keep the model and its interprocess lock while Rust reads and replaces profile files."""
import json
import os
from pathlib import Path
import re


def install_native_config(client=None):
    if os.environ.get('GANGAN_NATIVE_MODE', 'rust') != 'rust':
        return None
    owned = client is None
    if owned:
        executable = os.environ.get('GANGAN_NATIVE_EXE')
        if not executable:
            return None
        from native_backend import NativeClient
        client = NativeClient(executable)
    if 'config_file' not in client.features:
        if owned:
            client.close()
        return None

    from filelock import FileLock
    from module.config.config_model import ConfigModel

    original_read = ConfigModel.read_json
    original_write = ConfigModel.write_json

    def read(name):
        if not isinstance(name, str) or not re.fullmatch(r'[A-Za-z0-9_-]{1,64}', name):
            return original_read(name)
        directory = Path.cwd() / 'config'
        directory.mkdir(exist_ok=True)
        with FileLock(directory / f'{name}.json.lock'):
            _, content = client.request('config_read', directory=str(directory), name=name)
        return json.loads(content.decode('utf-8'))

    def write(name, data):
        if not isinstance(name, str) or not re.fullmatch(r'[A-Za-z0-9_-]{1,64}', name):
            return original_write(name, data)
        directory = Path.cwd() / 'config'
        directory.mkdir(exist_ok=True)
        content = json.dumps(data, indent=2, ensure_ascii=False, default=str).encode('utf-8')
        with FileLock(directory / f'{name}.json.lock'):
            client.request('config_write', payload=content, directory=str(directory), name=name)

    ConfigModel.read_json = staticmethod(read)
    ConfigModel.write_json = staticmethod(write)
    return client if owned else None
