"""Game operations for the Rust activities and restart workflows."""
from datetime import datetime

from module.exception import (
    GameNotRunningError, GameStuckError, GameTooManyClickError, RequestHumanTakeover,
)
from module.logger import logger
from native_tasks import NativeTask


class ActivityTask(NativeTask):
    def run(self):
        try:
            super().run()
        finally:
            if getattr(self, '_native_climb_active', False):
                self._native_climb_active = False
                self.switch_next()

    def _native_settings(self):
        command = self.native_command
        if command == 'ActivityShikigami':
            climb = self.conf.general_climb
            self.run_idx = 0
            return dict(
                modes=[dict(mode=mode, limit=max(0, getattr(climb, f'{mode}_limit', 0) or 0),
                            preset=getattr(self.conf.general_battle, f'enable_{mode}_preset', False))
                       for mode in climb.run_sequence_v],
                remaining_seconds=climb.limit_time_v.total_seconds() -
                (datetime.now() - self.start_time).total_seconds(),
                random_sleep=climb.random_sleep,
            )
        if command == 'MetaDemon':
            config = self.config.meta_demon
            options = config.meta_demon_config
            return dict(soul=config.switch_soul.model_dump(), craft=options.meta_crafting_card,
                        summon_first=options.md_fatigue_summon_first, shared=options.auto_shared_boss,
                        tea=options.auto_tea, strategy=options.md_use_strategy,
                        defaults=self.cached_default_group_team if options.md_use_strategy else [],
                        strategies=list(self.cached_strategies.items()) if options.md_use_strategy else [])
        if command == 'FrogBoss':
            return self.config.model.frog_boss.frog_boss_config.strategy_frog == self._native_module.Strategy.Oas
        if command == 'Restart':
            return dict(force_restart=self.config.script.desktop.restart_when_window_exists
                        and not self.device.desktop_window_target())
        raise ValueError(f'Unknown activity settings: {command}')

    def _native_rule(self, name):
        if name == 'native_pass_center':
            from module.atom.click import RuleClick
            area = (630, 360, 10, 10)
            return RuleClick(roi_front=area, roi_back=area, name='random_all')
        return super()._native_rule(name)

    def _native_action(self, action):
        if action['op'] != 'activity':
            return super()._native_action(action)
        step = action['step']
        op = step['op']
        module = self._native_module
        if op == 'climb_page':
            self.goto_page(module.game.page_climb_act)
        elif op == 'begin_climb':
            self.run_idx = step['index']
            self._native_climb_active = True
        elif op == 'end_climb':
            self._native_climb_active = False
            self.switch_next()
        elif op == 'climb_records':
            self.switch_soul(self.I_BATTLE_MAIN_TO_RECORDS, self.I_CHECK_BATTLE_MAIN)
        elif op == 'reward':
            return bool(self.ui_reward_appear_click())
        elif op == 'climb_tickets':
            return bool(self.check_tickets_enough())
        elif op == 'climb_pause':
            module.random_sleep(probability=0.2)
        elif op == 'climb_battle':
            return bool(self.start_battle())
        elif op == 'enter_meta':
            self.enter(self.I_RIGHT_ENTER)
        elif op == 'craft_meta':
            self.crafting()
        elif op == 'fatigue':
            return self.current_exhaustion()
        elif op == 'summon':
            return bool(self.find_demon())
        elif op == 'tea':
            self.buy_tea()
        elif op == 'shared_boss':
            if not self.appear(self.I_BOSS_EMPTY_1) and self.ocr_appear(self.O_BOSS_EMPTY_1):
                self.click(self.I_BOSS_EMPTY_1, interval=1.5)
            elif not self.appear(self.I_BOSS_EMPTY_2):
                self.click(self.I_BOSS_EMPTY_2, interval=1.5)
            else:
                return False
            self.ui_click(self.I_BOSS_EMPTY_1, stop=self.I_BATTLE_DEMON, interval=1.5)
            return True
        elif op == 'boss_name':
            return self.O_MD_FULL_NAME.ocr_single(self.device.image) or ''
        elif op == 'battle_boss':
            self.battle_boss(*(step['preset'] or (None, None)))
        elif op == 'enter_frog':
            self.enter_frog_boss()
        elif op == 'frog_history':
            self.record_oas_history_page()
        elif op == 'frog_result':
            self.detect()
        elif op == 'frog_bet':
            self.do_bet()
        elif op == 'app_running':
            return not self.device.desktop_window_target() and bool(self.device.app_is_running())
        elif op == 'desktop_window':
            return bool(self.device.desktop_window_exists())
        elif op == 'own_window':
            return bool(self.device.desktop_window_is_own_launch())
        elif op == 'stop_app':
            self.device.app_stop()
        elif op == 'stop_desktop':
            return bool(self.device.desktop_stop_client())
        elif op == 'start_and_login':
            try:
                self.device.app_start()
                self.app_handle_login()
            except (GameNotRunningError, GameStuckError, GameTooManyClickError) as error:
                logger.warning(f'桌面客户端启动后仍未就绪: {error}')
                return False
            return True
        elif op == 'restart_failed':
            raise RequestHumanTakeover('桌面客户端无法启动或关闭，请检查客户端进程')
        else:
            raise ValueError(f'Unknown activity operation: {op}')
        return None
