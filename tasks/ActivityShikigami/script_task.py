# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
import random
from cached_property import cached_property

from module.atom.click import RuleClick
from module.base.protect import random_sleep
from module.base.timer import Timer
from module.exception import TaskEnd
from module.logger import logger

from tasks.base_task import BaseTask
from tasks.Component.GeneralBattle.battle_wait import battle_wait_strategy, battle_wait_options
from tasks.Component.GeneralBattle.battle import Battle
from tasks.ActivityShikigami.assets import ActivityShikigamiAssets
from tasks.Component.BaseActivity.base_activity import BaseActivity
from tasks.Component.BaseActivity.config_activity import GeneralClimb
from tasks.Component.GeneralBattle.config_general_battle import GeneralBattleConfig as BattleConfig
from tasks.Component.SwitchSoul.switch_soul import SwitchSoul
from tasks.GameUi.game_ui import GameUi
import tasks.ActivityShikigami.page as game


class LimitCountOut(Exception):
    pass


class StateMachine(BaseTask):
    run_idx: int = 0  # 当前爬塔类型
    _count_map = None

    @cached_property
    def conf(self) -> GeneralClimb:
        return self.config.model.activity_shikigami

    @property
    def climb_type(self) -> str:
        sequence = self.conf.general_climb.run_sequence_v
        if not sequence or not 0 <= self.run_idx < len(sequence):
            raise RuntimeError('No active climb type')
        return sequence[self.run_idx]

    @property
    def count_map(self) -> dict[str, int]:
        """
        :return: key: climb type, value: run count
        """
        if self._count_map is None:
            self._count_map = {climb_type: 0 for climb_type in self.conf.general_climb.run_sequence_v}
        return self._count_map

    # ----------------------------------------------------
    def put_status(self):
        """
        Climb task status.
        """

        def get_count(self) -> int:
            return self.count_map[self.climb_type]

        def get_limit(self) -> int:
            limit = getattr(self.conf.general_climb, f'{self.climb_type}_limit', 0)
            return 0 if not limit else limit

        if getattr(self.conf.general_climb, f'{self.climb_type}_limit', None) is None:
            logger.info(f'Climb type {self.climb_type} has no configured count, skipping')
            raise LimitCountOut

        # 次数达到限制
        if get_count(self) >= get_limit(self):
            logger.info(f"Climb type {self.climb_type} count limit reached")
            raise LimitCountOut

    def switch_next(self):
        """
        Switch to the next climb mode.
        :return: True if switched, otherwise False
        """
        self.run_idx += 1
        if self.run_idx >= len(self.conf.general_climb.run_sequence_v):
            logger.info('All climbing activities have been completed')
            return False
        # Reset battle state left over from the previous mode.
        self.battle_state_reset()
        logger.hr(f'Climb switch to {self.climb_type}', 2)
        return True


class ScriptTask(StateMachine, GameUi, Battle, BaseActivity, SwitchSoul, ActivityShikigamiAssets):
    """
    更新前请先看 ./README.md
    """

    def run(self) -> None:
        sequence = self.conf.general_climb.run_sequence_v
        self.run_idx = 0
        self._count_map = {climb_type: 0 for climb_type in sequence}
        for index, climb_type in enumerate(sequence):
            self.run_idx = index
            self.screenshot()
            if climb_type != 'boss' or not self.appear(self.I_BOSS_CLIMB_TITLE):
                self.goto_page(game.page_climb_act)
            try:
                getattr(self, f'_run_{climb_type}')()
            except LimitCountOut:
                logger.info(f'Skip {climb_type}: configured run limit reached')
            finally:
                self.battle_state_reset()

        # 返回庭院
        logger.hr("Exit Shikigami", 2)
        self.goto_page(game.page_main)
        self.set_next_run(task="ActivityShikigami", success=True)
        raise TaskEnd

    def _run_pass(self):
        logger.hr('Start current pass climb')
        self.ui_click(self.I_UI_BACK_YELLOW, stop=self.I_PASS_MAP, interval=1.5)
        self._run_challenge_loop()
        self._return_to_climb_main()

    def _run_ap(self):
        logger.hr('Start current stamina climb')
        self.ui_click(self.I_TO_BATTLE_MAIN, stop=self.O_FIRE, interval=1.0)
        self._run_challenge_loop()
        self._return_to_climb_main()

    def _run_boss(self):
        logger.hr('Start current boss climb')
        if not self.appear(self.I_BOSS_CLIMB_TITLE):
            self.ui_click(self.I_BOSS_CLIMB_ENTRY, stop=self.I_BOSS_CLIMB_TITLE, interval=1.0)
        self._run_challenge_loop()
        self._return_to_climb_main()

    def _run_challenge_loop(self):
        timer = Timer(1).start()
        while True:
            self.screenshot()
            self.put_status()
            if self.appear_then_click(self.I_UI_CONFIRM, interval=0.5):
                continue
            if self.appear_then_click(self.I_UI_CONFIRM_SAMLL, interval=0.5):
                continue
            if self.appear_then_click(self.I_G_IGNORE, interval=0.5):
                continue
            if self.ui_reward_appear_click():
                continue
            if self.climb_type == 'pass' and not self.appear(self.O_FIRE):
                if not self.appear(self.I_PASS_MAP):
                    self.ui_click(self.I_UI_BACK_YELLOW, stop=self.I_PASS_MAP, interval=1.5)
                    continue
                self.click(self.C_PASS_MAP_NODE, interval=1.0)
                continue
            if not timer.reached():
                continue
            timer.reset()
            if self.climb_type == 'boss':
                if not self.appear(self.I_BOSS_CLIMB_CHALLENGE):
                    continue
            elif not self.ocr_appear(self.O_FIRE):
                continue
            if self.climb_type == 'pass' and not self.appear(self.I_SCORE_TICKET):
                logger.warning('Score climb ticket marker not detected')
                break
            if self.climb_type == 'ap' and not self.appear(self.I_STAMINA_TICKET):
                logger.warning('Stamina ticket marker not detected')
                break
            if self.climb_type == 'boss' and not self.appear(self.I_BOSS_CLIMB_CHALLENGE):
                continue
            if not self.check_tickets_enough():
                logger.info(f'No resources remain for {self.climb_type} climb')
                break
            self.lock_team()
            if self.conf.general_climb.random_sleep:
                random_sleep(probability=0.2)
            self.start_battle()

    def _return_to_climb_main(self):
        while True:
            self.screenshot()
            if ((self.climb_type == 'boss' and self.appear(self.I_BOSS_CLIMB_ENTRY))
                    or (self.climb_type != 'boss' and self.appear(self.I_TO_BATTLE_MAIN))):
                return
            if self.appear_then_click(self.I_UI_BACK_CIRCLE, interval=1.5):
                continue
            if self.appear_then_click(self.I_UI_BACK_YELLOW, interval=2.5):
                continue
            self.appear_then_click(self.I_UI_BACK_RED, interval=1.5)
    def start_battle(self):
        click_times, max_times = 0, random.randint(4, 8)
        while 1:
            self.screenshot()
            if self.is_in_battle(False):
                break
            if click_times >= max_times:
                logger.warning(f'Climb {self.climb_type} cannot enter, maybe already end, try next')
                return False
            if (self.appear_then_click(self.I_UI_CONFIRM_SAMLL, interval=1) or
                    self.appear_then_click(self.I_UI_CONFIRM, interval=1) ):
                continue
            challenge_button = (self.I_BOSS_CLIMB_CHALLENGE
                                if self.climb_type == 'boss' else self.O_FIRE)
            if self.climb_challenge_visible() and self.click(challenge_button, interval=1):
                click_times += 1
                logger.info(f'Try click fire, remain times[{max_times - click_times}]')
                continue
        # 运行战斗
        strategies, options = self.loadout_from_config(self.get_general_battle_conf())
        # strategies['success'] = 'activity'
        options['completion'].check_imgs = (
            [self.I_BOSS_CLIMB_CHALLENGE, self.I_BOSS_CLIMB_RESULT]
            if self.climb_type == 'boss' else [self.O_FIRE]
        )
        self.loadout_show((strategies, options))
        self.state_show()
        boss_battle = self.climb_type == 'boss'
        if boss_battle:
            self.device.start_boss_battle_timer()
        try:
            with battle_wait_strategy(**strategies), battle_wait_options(**options):
                win = self.battle_wait()
        finally:
            if boss_battle:
                self.device.stop_boss_battle_timer()
        # Preserve the existing count semantics after a successful battle.
        if win:
            self.count_map[self.climb_type] += 1
            limit = getattr(self.conf, f'{self.climb_type}_limit', None)
            if limit is None:
                logger.info(f'Count {self.climb_type}: {self.count_map[self.climb_type]}')
            else:
                logger.info(f'Count {self.climb_type}: {self.count_map[self.climb_type]}/{limit}')
        return win


    def lock_team(self):
        """
        根据配置判断当前爬塔类型是否锁定阵容, 并执行锁定或解锁
        """
        logger.info(f'Lock {self.climb_type} team')
        if self.appear(self.I_UNLOCK) or self.appear(self.I_LOCK):
            self.ui_click(self.I_UNLOCK, stop=self.I_LOCK, interval=1.5)

    def check_tickets_enough(self) -> bool:
        """
        判断当前爬塔门票是否足够
        :return: True 可以运行 or False
        """
        logger.hr(f'Check {self.climb_type} tickets')
        self.screenshot()
        remain_times = 0
        if self.climb_type == 'pass':
            if not self.appear(self.I_SCORE_TICKET):
                logger.warning('Score climb ticket marker not detected')
                return False
            remain_times = self.O_REMAIN_SCORE_TICKET.ocr_digit(self.device.image)
        if self.climb_type == 'ap':
            if not self.appear(self.I_STAMINA_TICKET):
                logger.warning('Stamina climb ticket marker not detected, falling back to ticket-count OCR')
            remain_times = self.O_REMAIN_STAMINA_TICKET.ocr_digit(self.device.image)
        if self.climb_type == 'boss':
            completed, remaining, total = self.O_BOSS_DAILY_PROGRESS.ocr_digit_counter(self.device.image)
            if total == 200 and remaining == 0:
                logger.info('Boss climb daily challenge limit reached (200/200)')
                return False
            remain_times = self.O_REMAIN_BOSS_STAMINA.ocr_digit(self.device.image)
            logger.info(f'Remaining account stamina for boss climb: {remain_times}')
            return remain_times >= 12
        logger.info(f'Remaining {self.climb_type} climb tickets: {remain_times}')
        return remain_times > 0

    def climb_challenge_visible(self) -> bool:
        """Read the horizontal challenge label and tolerate surrounding OCR text."""
        if self.climb_type == 'boss':
            return self.appear(self.I_BOSS_CLIMB_CHALLENGE)
        text = self.O_FIRE.ocr_single_line(self.device.image)
        return self.O_FIRE.keyword in text

    def get_general_battle_conf(self) -> BattleConfig:
        return BattleConfig(
            lock_team_enable=True,
            random_click_swipt_enable=self.conf.general_climb.enable_anti_detect,
        )

    def random_reward_click(self, exclude_click: list = None, click_now: bool = True) -> RuleClick:
        """
        Choose a random click area.
        :param exclude_click: click areas to exclude
        :param click_now: whether to click immediately
        :return: the selected click area
        """
        options = [self.C_RANDOM_LEFT, self.C_RANDOM_RIGHT, self.C_RANDOM_TOP, self.C_RANDOM_BOTTOM]
        if exclude_click:
            options = [option for option in options if option not in exclude_click]
        target = random.choice(options)
        if click_now:
            self.click(target, interval=1.8)
        return target


if __name__ == '__main__':
    from module.config.config import Config
    from module.device.device import Device

    c = Config('oas1')
    d = Device(c)
    t = ScriptTask(c, d)

    t.run()
