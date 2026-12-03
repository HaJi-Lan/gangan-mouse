# Deployment configuration used by the desktop OCR integration.
from deploy.utils import DEPLOY_CONFIG, DEPLOY_TEMPLATE, poor_yaml_read, poor_yaml_write


class DeployConfig:
    UseOcrServer = False
    StartOcrServer = False
    OcrServerPort = 22268
    OcrClientAddress = "127.0.0.1:22268"

    keys = ("UseOcrServer", "StartOcrServer", "OcrServerPort", "OcrClientAddress")

    def __init__(self, file=DEPLOY_CONFIG):
        self.file = file
        self.config = {}
        self.read()
        self.write()

    def read(self):
        self.load(poor_yaml_read(DEPLOY_TEMPLATE), poor_yaml_read(self.file))

    def load(self, defaults, saved):
        self.config = {key: saved.get(key, defaults.get(key, getattr(type(self), key))) for key in self.keys}
        for key, value in self.config.items():
            object.__setattr__(self, key, value)

    def write(self):
        poor_yaml_write(self.config, self.file)

