"""
Copy from https://github.com/LmeSzinc/AzurLaneAutoScript
"""
import os
from filelock import FileLock

from deploy.config import DeployConfig as _DeployConfig
from deploy.utils import DEPLOY_TEMPLATE, poor_yaml_read, poor_yaml_write


def poor_yaml_read_with_lock(file):
    if not os.path.exists(file):
        return {}

    with FileLock(f"{file}.lock"):
        return poor_yaml_read(file)


def poor_yaml_write_with_lock(data, file):
    folder = os.path.dirname(file)
    if not os.path.exists(folder):
        os.mkdir(folder)

    with FileLock(f"{file}.lock"):
        return poor_yaml_write(data, file)


class DeployConfig(_DeployConfig):
    def read(self):
        self.load(poor_yaml_read(DEPLOY_TEMPLATE), poor_yaml_read_with_lock(self.file))

    def write(self):
        """
        Write `self.config` into deploy config.
        """
        poor_yaml_write_with_lock(self.config, self.file)

    def __setattr__(self, key: str, value):
        """
        Catch __setattr__, copy to `self.config`, write deploy config.
        """
        super().__setattr__(key, value)
        if key[0].isupper() and key in self.config:
            self.config[key] = value
            self.write()
