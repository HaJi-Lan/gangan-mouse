# This Python file uses the following encoding: utf-8
# @brief    Configurations for Ryou Dokan Toppa (阴阳竂道馆突破配置)
# @author   jackyhwei
# @note     draft version without full test
# github    https://github.com/roarhill/oas

from enum import Enum
from random import choice, sample

from pydantic import BaseModel, ConfigDict, Field
# from pygments.lexer import default
# from scripts.regsetup import description

from tasks.Component.GeneralBattle.config_general_battle import GeneralBattleConfig
from tasks.Component.SwitchSoul.switch_soul_config import SwitchSoulConfig
from tasks.Component.config_base import ConfigBase, Time
from tasks.Component.config_scheduler import Scheduler


class AbyssEntryArea(str, Enum):
    LEOPARD = 'leopard'
    FOX = 'fox'
    PEACOCK = 'peacock'
    DRAGON = 'dragon'
    RANDOM = 'random'


class AbyssChallengeOrder(str, Enum):
    ELITE_GENERAL_BOSS = 'elite_general_boss'
    ELITE_BOSS_GENERAL = 'elite_boss_general'
    GENERAL_ELITE_BOSS = 'general_elite_boss'
    GENERAL_BOSS_ELITE = 'general_boss_elite'
    BOSS_ELITE_GENERAL = 'boss_elite_general'
    BOSS_GENERAL_ELITE = 'boss_general_elite'
    RANDOM = 'random'


class AbyssShadowsRoute(BaseModel):
    model_config = ConfigDict(validate_assignment=True)

    entry_area: AbyssEntryArea = AbyssEntryArea.LEOPARD
    challenge_order: AbyssChallengeOrder = AbyssChallengeOrder.ELITE_GENERAL_BOSS

    def resolve(self) -> tuple[tuple[str, ...], list[str]]:
        areas = ('leopard', 'fox', 'peacock', 'dragon')
        first_area = choice(areas) if self.entry_area == AbyssEntryArea.RANDOM else self.entry_area.value
        start = areas.index(first_area)
        enemies = (sample(('elite', 'general', 'boss'), 3)
                   if self.challenge_order == AbyssChallengeOrder.RANDOM
                   else self.challenge_order.value.split('_'))
        return areas[start:] + areas[:start], enemies


class AbyssShadowsTime(ConfigBase):
    # 自定义运行时间
    custom_run_time_friday: Time = Field(default=Time(hour=19, minute=0, second=0))
    custom_run_time_saturday: Time = Field(default=Time(hour=19, minute=0, second=0))
    custom_run_time_sunday: Time = Field(default=Time(hour=19, minute=0, second=0))

class AbyssShadowsCombatTime(BaseModel):
    # 设置战斗时间
    CombatTime_enable: bool = Field(default=False, description="开启后按敌人类型设置的时长等待战斗")
    boss_combat_time: int = Field(default=60, description="以秒为单位设置首领战斗时间，请合理设置")
    general_combat_time: int = Field(default=60, description="以秒为单位设置副将战斗时间，请合理设置")
    elite_combat_time: int = Field(default=60, description="以秒为单位设置精英战斗时间，请合理设置")

class AbyssShadows(ConfigBase):
    scheduler: Scheduler = Field(default_factory=Scheduler)
    abyss_shadows_route: AbyssShadowsRoute = Field(default_factory=AbyssShadowsRoute)
    abyss_shadows_time: AbyssShadowsTime = Field(default_factory=AbyssShadowsTime)
    abyss_shadows_combat_time: AbyssShadowsCombatTime = Field(default_factory=AbyssShadowsCombatTime)
    general_battle_config: GeneralBattleConfig = Field(default_factory=GeneralBattleConfig)
    switch_soul_config: SwitchSoulConfig = Field(default_factory=SwitchSoulConfig)
