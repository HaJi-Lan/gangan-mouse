"""Game operations for the Rust activity workflows."""

from time import monotonic, sleep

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
            modes = []
            for index, mode in enumerate(climb.run_sequence_v):
                configured_limit = getattr(climb, f'{mode}_limit', None)
                if configured_limit is None:
                    continue
                modes.append(dict(
                    index=index,
                    mode=mode,
                    limit=max(0, configured_limit),
                ))
            return dict(
                modes=modes,
                remaining_seconds=None,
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
        raise ValueError(f'Unknown activity settings: {command}')

    def _native_action(self, action):
        if action['op'] != 'activity':
            return super()._native_action(action)
        step = action['step']
        op = step['op']
        module = self._native_module
        if op == 'climb_page':
            mode = step['mode']
            challenge_page = {
                'ap': module.game.page_climb_ap_challenge,
                'pass': module.game.page_climb_pass_challenge,
                'boss': module.game.page_climb_boss_challenge,
            }[mode]
            ticket_marker = self.I_STAMINA_TICKET if mode == 'ap' else self.I_SCORE_TICKET
            self.screenshot()
            challenge_visible = (self.appear(self.I_BOSS_CLIMB_TITLE) if mode == 'boss'
                                 else self.climb_challenge_visible())
            ticket_marker_visible = self.appear(ticket_marker)
            stamina_count = 0
            if mode == 'boss':
                if challenge_visible:
                    self.navigator.current_page = challenge_page
                    logger.info('Already on the boss climb challenge page, skip entrance navigation')
                else:
                    self.goto_page(module.game.page_climb_act, accepted_pages=(challenge_page,))
            else:
                if mode == 'ap' and challenge_visible and not ticket_marker_visible:
                    stamina_count = self.O_REMAIN_STAMINA_TICKET.ocr_digit(self.device.image)
                if challenge_visible and (ticket_marker_visible or stamina_count > 0):
                    self.navigator.current_page = challenge_page
                    if ticket_marker_visible:
                        logger.info(f'Already on the {mode} climb challenge page, skip entrance navigation')
                    else:
                        logger.info('Stamina ticket icon missed, confirmed current challenge page by ticket-count OCR')
                else:
                    self.goto_page(module.game.page_climb_act, accepted_pages=(challenge_page,))
        elif op == 'begin_climb':
            self.run_idx = step['index']
            self._native_climb_active = True
        elif op == 'end_climb':
            self._native_climb_active = False
            self.switch_next()
        elif op == 'climb_enter':
            deadline = monotonic() + 60
            while monotonic() < deadline:
                self.screenshot()
                if self.climb_type == 'boss':
                    if self.appear(self.I_BOSS_CLIMB_TITLE):
                        logger.info('Boss climb challenge page detected')
                        return True
                    if self.appear_then_click(self.I_BOSS_CLIMB_ENTRY, interval=1.0):
                        continue
                    sleep(0.2)
                    continue
                if self.appear(self.I_STAMINA_TICKET) and (
                        self.appear(self.I_LOCK) or self.appear(self.I_UNLOCK)):
                    logger.info('Stamina climb page markers detected, skip repeated challenge OCR')
                    return True
                if self.climb_challenge_visible():
                    logger.info('Stamina climb challenge page detected')
                    return True
                self.appear_then_click(self.I_TO_BATTLE_MAIN, interval=1.0)
                sleep(0.2)
            return False
        elif op == 'climb_challenge':
            if self.climb_type == 'boss':
                return self.appear(self.I_BOSS_CLIMB_CHALLENGE)
            return self.climb_challenge_visible()
        elif op == 'climb_pass_available':
            if not self.appear(self.I_SCORE_TICKET):
                return False
            return self.O_REMAIN_SCORE_TICKET.ocr_digit(self.device.image) > 0
        elif op == 'climb_pass_advance':
            if self.appear(self.I_PASS_MAP):
                self.click(self.C_PASS_MAP_NODE, interval=1.0)
        elif op == 'reward':
            if self.climb_type == 'boss' and self.appear(self.I_BOSS_CLIMB_RESULT):
                logger.info('Boss climb victory result detected, continue without reading damage')
                self.click(self.C_RANDOM_ALL, interval=0.8)
                return True
            return bool(self.ui_reward_appear_click())
        elif op == 'climb_tickets':
            if self.climb_type == 'boss':
                completed, remaining, total = self.O_BOSS_DAILY_PROGRESS.ocr_digit_counter(self.device.image)
                if total == 200 and remaining == 0:
                    logger.info('Boss climb daily challenge limit reached (200/200)')
                    return False
                stamina = self.O_REMAIN_BOSS_STAMINA.ocr_digit(self.device.image)
                logger.info(f'Remaining account stamina for boss climb: {stamina}')
                return stamina >= 12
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
        else:
            raise ValueError(f'Unknown activity operation: {op}')
        return None
