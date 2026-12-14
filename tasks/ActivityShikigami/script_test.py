from abc import ABC

from module.config.config import Config
from module.device.device import Device

from tasks.ActivityShikigami.page import page_climb_act, page_climb_pass
from tasks.ActivityShikigami.script_task import ScriptTask


class ImplScriptTask(ScriptTask, ABC):
    def test_current_climb_routes(self) -> bool:
        self.goto_page(page_climb_act)
        self.ui_click(self.I_UI_BACK_YELLOW, stop=self.I_PASS_MAP, interval=1.5)
        self.goto_page(page_climb_pass)
        self.goto_page(page_climb_act)
        return True


class ScriptTest:
    def __init__(self, config: str = 'oas1'):
        self.config = Config(config)
        self.device = Device(self.config)
        self.task = ImplScriptTask(self.config, self.device)


if __name__ == '__main__':
    test = ScriptTest(config='oas1')
    assert test.task.test_current_climb_routes()
