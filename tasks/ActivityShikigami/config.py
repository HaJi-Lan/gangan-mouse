# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
from pydantic import BaseModel, Field, model_validator

from tasks.Component.config_scheduler import Scheduler
from tasks.Component.config_base import ConfigBase
from tasks.Component.BaseActivity.config_activity import GeneralClimb


def check_soul_by_number(enable_switch: bool, group_team: str, label: str):
    if not enable_switch:
        return
    if not group_team or group_team == "-1,-1":
        raise ValueError(f"[{label}]Switch Soul configuration is enabled, but there is no setting")
    if ',' not in group_team:
        raise ValueError(f"[{label}]The switch soul configuration must be in English ','")
    parts = group_team.split(',')
    if len(parts) != 2:
        raise ValueError(f"[{label}]The length of the switch soul configuration must be equal to 2")
    if not all(p.strip().isdigit() for p in parts):
        raise ValueError(f"[{label}]Switching soul configurations must be numeric")


def check_soul_by_ocr(enable_switch: bool, group_team: str, label: str):
    if not enable_switch:
        return
    if not group_team:
        raise ValueError(f"[{label}]Switch Soul configuration is enabled, but there is no setting")
    if ',' not in group_team:
        raise ValueError(f"[{label}]The switch soul configuration must be in English ','")
    parts = group_team.split(',')
    if len(parts) != 2:
        raise ValueError(f"[{label}]The length of the switch soul configuration must be equal to 2")


class SwitchSoulConfig(BaseModel):
    enable_switch_pass: bool = Field(default=False, description='enable_switch_pass_help')
    pass_group_team: str = Field(default='-1,-1', description='pass_group_team_help')
    enable_switch_pass_by_name: bool = Field(default=False, description='enable_switch_pass_by_name_help')
    pass_group_team_name: str = Field(default='', description='pass_group_team_name_help')

    enable_switch_ap: bool = Field(default=False, description='enable_switch_ap_help')
    ap_group_team: str = Field(default='-1,-1', description='ap_group_team_help')
    enable_switch_ap_by_name: bool = Field(default=False, description='enable_switch_ap_by_name_help')
    ap_group_team_name: str = Field(default='', description='ap_group_team_name_help')

    # @model_validator(mode='after')
    def validate_switch_soul(self):
        label_set = self.get_label_set()
        for label in label_set:
            enable_num = getattr(self, f"enable_switch_{label}", False)
            team = getattr(self, f"{label}_group_team", None)
            check_soul_by_number(enable_num, team, label=label.upper())

            enable_ocr = getattr(self, f"enable_switch_{label}_by_name", False)
            team_name = getattr(self, f"{label}_group_team_name", None)
            check_soul_by_ocr(enable_ocr, team_name, label=label.upper())
        return self

    def get_label_set(self):
        return {field.replace("enable_switch_", "") for field in self.model_fields if
                     field.startswith("enable_switch_") and not field.endswith("by_name")}


class ActivityShikigami(ConfigBase):
    scheduler: Scheduler = Field(default_factory=Scheduler)
    general_climb: GeneralClimb = Field(default_factory=GeneralClimb)
    switch_soul_config: SwitchSoulConfig = Field(default_factory=SwitchSoulConfig)

    @model_validator(mode='before')
    @classmethod
    def migrate_anti_detect(cls, data):
        """Migrate the old per-mode anti-detect switches to one climb switch."""
        if not isinstance(data, dict):
            return data
        data = dict(data)
        climb = dict(data.get('general_climb') or {})
        old_battle = data.get('general_battle') or {}
        if not isinstance(old_battle, dict):
            old_battle = {}
        if 'enable_anti_detect' not in climb:
            old_switches = (
                'enable_pass_anti_detect',
                'enable_ap_anti_detect',
                'enable_boss_anti_detect',
                'enable_ap100_anti_detect',
            )
            if any(old_battle.get(name, False) for name in old_switches):
                climb['enable_anti_detect'] = True
        data['general_climb'] = climb
        data.pop('general_battle', None)
        return data
