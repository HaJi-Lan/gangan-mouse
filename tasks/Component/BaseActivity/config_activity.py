# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
from pydantic import BaseModel, Field, model_validator
from enum import Enum

from tasks.Component.config_base import ConfigBase
from typing import Optional


class ApMode(str, Enum):
    AP_ACTIVITY = 'ap_activity'
    AP_GAME = 'ap_game'


class ClimbRunOrder(str, Enum):
    PASS_FIRST = 'pass_first'
    AP_FIRST = 'ap_first'


class GeneralClimb(ConfigBase):
    boss_limit: Optional[int] = Field(default=50, description='boss_limit_help')
    pass_limit: Optional[int] = Field(default=50, description='门票爬塔的最大次数')
    ap_limit: Optional[int] = Field(default=300, description='体力爬塔的最大次数')
    enable_pass: bool = Field(default=True, description='enable_pass_climb_help')
    enable_ap: bool = Field(default=True, description='enable_ap_climb_help')
    enable_boss: bool = Field(default=False, description='enable_boss_climb_help')
    run_order: ClimbRunOrder = Field(default=ClimbRunOrder.PASS_FIRST, description='climb_run_order_help')
    enable_anti_detect: bool = Field(default=False, description='enable_climb_anti_detect_help')
    # # 门票爬塔buff
    # pass_buff: str = Field(default='buff_4,buff_5', description='门票爬塔加成,buff1-5,加成页从左往右顺序,清空则不切换加成')
    # # 体力爬塔buff
    # ap_buff: str = Field(default='buff_4,buff_5', description='体力爬塔加成,buff1-5,加成页从左往右顺序,清空则不切换加成')
    # 点击战斗随机休息
    random_sleep: bool = Field(default=False, description='是否启用在点击战斗前随机休息')

    @property
    def run_sequence_v(self) -> list[str]:
        pass_ap_order = ('ap', 'pass') if self.run_order == 'ap_first' else ('pass', 'ap')
        return [mode for mode in pass_ap_order
                if getattr(self, f'enable_{mode}')] + (['boss'] if self.enable_boss else [])

    @model_validator(mode='before')
    @classmethod
    def migrate_run_sequence(cls, data):
        """Map legacy profiles to the new independent climb switches."""
        if not isinstance(data, dict) or 'run_sequence' not in data:
            return data
        switch_names = {
            'pass': 'enable_pass',
            'ap': 'enable_ap',
            'boss': 'enable_boss',
        }
        sequence = [mode.strip() for mode in str(data['run_sequence']).split(',')]
        selected = set(sequence)
        data = dict(data)
        for mode, name in switch_names.items():
            data.setdefault(name, mode in selected)
        if 'run_order' not in data:
            pass_index = sequence.index('pass') if 'pass' in sequence else len(sequence)
            ap_index = sequence.index('ap') if 'ap' in sequence else len(sequence)
            data = dict(data)
            data['run_order'] = 'ap_first' if ap_index < pass_index else 'pass_first'
        data = dict(data)
        data.pop('run_sequence', None)
        return data
