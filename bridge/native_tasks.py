"""Expose existing device and configuration operations to Rust task workflows."""
import json
import math
import subprocess
from datetime import datetime, timedelta
from time import sleep
from types import SimpleNamespace

from module.exception import GamePageUnknownError, RequestHumanTakeover, TaskEnd
from module.logger import logger


def run_task_worker(executable, command, handle):
    with subprocess.Popen(
        [executable, '--task-worker', command],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding='utf-8',
        creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0),
    ) as worker:
        try:
            completed = False
            for line in worker.stdout:
                action = json.loads(line)
                completed = action['op'] == 'done'
                result = None if completed else handle(action)
                worker.stdin.write(json.dumps(result, ensure_ascii=False) + '\n')
                worker.stdin.flush()
                if completed:
                    break
            if worker.wait(timeout=2) != 0 or not completed:
                raise RuntimeError(f'Rust task exited before completion: {command}')
        finally:
            if worker.poll() is None:
                worker.kill()


class NativeTask:
    def get_task_name(self):
        return self.native_command

    def _infer_task_category(self):
        from tasks.GameUi.common import camel_to_snake
        return camel_to_snake(self.native_command)

    def run(self):
        logger.info(f'Rust task execution: {self.native_command}')
        run_task_worker(self.native_executable, self.native_command, self._native_action)
        raise TaskEnd(self.native_command)

    def _native_action(self, action):
        op = action['op']
        if op == 'settings':
            return self._native_settings()
        if op in ('goto', 'goto_fresh'):
            from tasks.GameUi import page
            destination = getattr(page, 'page_' + action['page'])
            if op == 'goto_fresh':
                return self.goto_page(destination, skip_first_screenshot=False) is not False
            self.goto_page(destination)
        elif op == 'screenshot':
            self.screenshot()
        elif op in ('appear', 'match', 'appear_click', 'click', 'click_checked', 'ui_click', 'ui_clicks',
                    'ui_click_checked', 'click_until_disappears', 'click_until_disappears_checked'):
            rule = self._native_rule(action['rule'])
            kwargs = {}
            if action.get('interval') is not None:
                kwargs['interval'] = action['interval']
            if op == 'appear':
                return bool(self.appear(rule, **kwargs))
            if op == 'match':
                return bool(self.appear(rule, threshold=action['threshold']))
            if op == 'appear_click':
                return bool(self.appear_then_click(rule, **kwargs))
            if op in ('click', 'click_checked'):
                clicked = self.click(rule, **kwargs)
                if op == 'click_checked':
                    return bool(clicked)
            elif op == 'ui_click':
                self.ui_click(rule, stop=getattr(self, action['stop']), **kwargs)
            elif op == 'ui_clicks':
                self.ui_clicks([rule], stop=getattr(self, action['stop']), **kwargs)
            elif op == 'ui_click_checked':
                return self.ui_click(rule, getattr(self, action['stop'])) is not False
            else:
                clicked = self.ui_click_until_disappear(rule)
                if op == 'click_until_disappears_checked':
                    return bool(clicked)
        elif op == 'switch_soul':
            self.run_switch_soul(action['preset'])
        elif op == 'switch_soul_by_name':
            self.run_switch_soul_by_name(action['group'], action['team'])
        elif op == 'open_buff':
            self.open_buff()
        elif op == 'set_buff':
            getattr(self, action['buff'])(action['enabled'])
        elif op == 'close_buff':
            self.close_buff()
        elif op == 'battle_limits':
            seconds = action['seconds']
            self.limit_time = timedelta(seconds=seconds) if seconds is not None else None
        elif op == 'battle_progress':
            return dict(count=self.current_count, elapsed_seconds=(datetime.now() - self.start_time).total_seconds())
        elif op == 'check_lock':
            self.check_lock(action['locked'], getattr(self, action['lock']), getattr(self, action['unlock']))
        elif op == 'general_battle':
            won = self.run_general_battle(config=self._native_battle_config)
            if won and self.native_command == 'HeroTest':
                logger.info('General battle success')
        elif op == 'read_ticket':
            return int(getattr(self, action['rule']).ocr(self.device.image))
        elif op == 'read_raw_ticket':
            rule = getattr(self, action['rule'])
            image = rule.pre_process(rule.crop(self.device.image, rule.roi))
            text, score = rule.model.ocr_single_line(image)
            text, score = text.strip(), float(score)
            logger.info(f'GoryouRealm ticket sample: text={text!r}, score={score:.2f}')
            return text, score if math.isfinite(score) else None, rule.score
        elif op == 'ticket_confirmed':
            logger.info(f"GoryouRealm confirmed tickets: {action['count']}")
        elif op == 'choose_goryou':
            from random import randrange
            return randrange(4)
        elif op == 'retry_goryou':
            try:
                self._retry_later(action['reason'])
            except TaskEnd:
                return None
        elif op == 'sleep':
            sleep(action['seconds'])
        elif op == 'set_stuck':
            if action['clear']:
                self.device.stuck_record_clear()
            if action['marker'] is not None:
                self.device.stuck_record_add(action['marker'])
        elif op == 'log':
            level, message = action['level'], action['text']
            if level == 'section':
                logger.hr(message, level=1)
            elif level in ('error', 'warning'):
                getattr(logger, level)(message)
            else:
                logger.info(message)
        elif op == 'schedule':
            self.set_next_run(task=self.native_command, success=True, finish=action['finish'])
        elif op == 'set_schedule':
            options = {'success': action['success']}
            if action['finish'] is not None:
                options['finish'] = action['finish']
            self.set_next_run(task=self.native_command, **options)
        else:
            raise ValueError(f'Unknown Rust task operation: {op}')
        return None

    def _native_rule(self, name):
        return getattr(self, name)


def battle_settings(task, config, stage, mode):
    task._native_battle_config = config.general_battle_config
    return dict(
        stage=stage,
        limit_seconds=enabled_limit_seconds(mode, mode.limit_time),
        limit_count=mode.limit_count if mode.limit_count_enable else None,
        lock_team=config.general_battle_config.lock_team_enable,
        soul=config.switch_soul_config.model_dump(),
    )


def duration_seconds(duration):
    if isinstance(duration, timedelta):
        return duration.total_seconds()
    return duration.hour * 3600 + duration.minute * 60 + duration.second


def enabled_limit_seconds(mode, duration):
    return duration_seconds(duration) if mode.limit_time_enable and duration is not None else None


class DungeonTask(NativeTask):
    def _native_settings(self):
        names = {
            'FallenSun': ('fallen_sun', ('switch_soul',)),
            'EternitySea': ('eternity_sea', ('switch_soul_config_1', 'switch_soul_config_2')),
            'OtherWorldTwilight': ('other_world_twilight', ('switch_soul',)),
            'EvoZone': ('evo_zone', ('switch_soul_config',)),
        }
        name, presets = names[self.native_command]
        config = self._dungeon_config = getattr(self.config, name)
        mode = self._dungeon_mode = getattr(config, name + '_config')
        self._native_battle_config = config.general_battle_config
        if self.native_command == 'OtherWorldTwilight':
            self.conf = config
        return dict(role=mode.user_status, souls=[getattr(config, key).model_dump() for key in presets],
                    lock=config.general_battle_config.lock_team_enable,
                    buff=self.native_command == 'EvoZone' and mode.soul_buff_enable,
                    count=mode.limit_count if mode.limit_count_enable else None,
                    seconds=enabled_limit_seconds(mode, mode.limit_time))

    def _native_action(self, action):
        if action['op'] != 'dungeon':
            return super()._native_action(action)
        step = action['step']
        op = step['op']
        mode = self._dungeon_mode
        invite = self._dungeon_config.invite_config
        if op == 'set_limits':
            self.current_count = 0
            self.limit_count = mode.limit_count if mode.limit_count_enable else None
            seconds = enabled_limit_seconds(mode, mode.limit_time)
            self.limit_time = timedelta(seconds=seconds) if seconds is not None else None
        elif op == 'enter':
            method = {
                'FallenSun': 'fallen_sun_enter',
                'EternitySea': '_enter_eternity_sea',
                'EvoZone': 'evozone_enter',
            }[self.native_command]
            getattr(self, method)()
        elif op == 'select_layer':
            self.check_layer(mode.layer)
        elif op == 'lock':
            if self.native_command == 'OtherWorldTwilight':
                self.check_lock(step['locked'], self.I_OWT_LOCK, self.I_OWT_UNLOCK)
            else:
                self.check_lock(step['locked'])
        elif op == 'require_lock':
            logger.critical('Only supports lock team mode')
            raise RequestHumanTakeover
        elif op in ('goto_twilight', 'current_page'):
            from tasks.OtherWorldTwilight.page import page_owt
            from tasks.GameUi.page import page_battle, page_battle_prepare, page_reward
            if op == 'goto_twilight':
                self.goto_page(page_owt)
            else:
                current = self.get_current_page(False)
                if current is None:
                    return None
                if current == page_owt:
                    return 'dungeon'
                if current in (page_battle, page_battle_prepare, page_reward):
                    return 'battle'
                return current.name
        elif op == 'create_room':
            return bool(self.create_room())
        elif op == 'make_private':
            self.ensure_private()
        elif op == 'confirm_room':
            return bool(self.create_ensure())
        elif op == 'repeat_invite':
            return bool(self.check_and_invite(invite.default_invite))
        elif op == 'pet_reward':
            return bool(self.appear_then_click(self.I_PET_PRESENT, action=self.C_WIN_3, interval=1))
        elif op == 'in_room':
            return bool(self.is_in_room(step['screenshot']))
        elif op == 'room_dead':
            if self.native_command in ('EternitySea', 'OtherWorldTwilight'):
                return bool(self.is_room_dead())
            sleep(0.5)
            if self.appear(self.I_MATCHING) or self.appear(self.I_CHECK_EXPLORATION):
                sleep(0.5)
                return bool(self.appear(self.I_MATCHING) or self.appear(self.I_CHECK_EXPLORATION))
            return False
        elif op == 'invite':
            return bool(self.run_invite(config=invite, **({'is_first': True} if step['first'] else {})))
        elif op == 'exit_room':
            self.exit_room()
        elif op == 'exit_team':
            self.exit_team()
        elif op == 'exit_battle':
            self.exit_battle()
        elif op == 'wait_room_stable':
            self._wait_room_stable()
        elif op == 'back_to_soul_zones':
            self._back_to_soul_zones()
        elif op == 'watch_battle':
            self.device.stuck_record_add('BATTLE_STATUS_S')
        elif op == 'clear_stuck':
            self.device.stuck_record_clear()
        elif op == 'accept_invite':
            return bool(self.check_then_accept())
        elif op == 'wait_battle':
            return bool(self.wait_battle(wait_time=invite.wait_time))
        elif op == 'take_over':
            return bool(self.check_take_over_battle(False, config=self._native_battle_config))
        elif op == 'in_battle':
            return bool(self.is_in_battle(False))
        elif op == 'sleep':
            sleep(step['seconds'])
        else:
            raise ValueError(f'Unknown dungeon operation: {op}')
        return None


class MoonSeaTask(NativeTask):
    def _native_settings(self):
        mode = self._conf
        return dict(soul=self._config.switch_soul_config.model_dump(),
                    count=mode.limit_count if mode.limit_count_enable else None,
                    seconds=enabled_limit_seconds(mode, mode.limit_time))

    def _native_action(self, action):
        if action['op'] != 'moon_sea':
            return super()._native_action(action)
        step = action['step']
        op = step['op']
        if op == 'start':
            self.cnt_skill101 = 1
            self._start()
        elif op == 'wait_animate_stable':
            self.wait_animate_stable(self.C_MAIN_ANIMATE_KEEP, timeout=3)
        elif op == 'in_main':
            return bool(self.in_main())
        elif op == 'decide':
            args = {'prefer_store': True} if step['prefer_store'] else {}
            island, distance, roi = self.decide(**args)
            self._native_island = (island, roi)
            return [island.value, int(distance)]
        elif op == 'skill_level':
            return self.cnt_skill101
        elif op == 'activate_store':
            self.activate_store()
        elif op == 'boss_lock':
            self.boss_team_lock()
        elif op == 'boss_battle':
            return bool(self.boss_battle())
        elif op == 'enter_island':
            island, roi = self._native_island
            self.enter_island(isl_type=island, isl_roi=roi)
        elif op == 'island_name':
            return self.island_name().value
        elif op == 'visit':
            method = {
                101: 'run_l101', 102: 'run_l102', 103: 'run_103',
                104: 'run_l104', 105: 'run_l105',
            }[step['island']]
            getattr(self, method)()
        else:
            raise ValueError(f'Unknown Moon Sea operation: {op}')
        return None


class FarmingTask(NativeTask):
    def _native_settings(self):
        if self.native_command == 'HeroTest':
            self.conf = self.config.hero_test
            mode = self.conf.herotest
            seconds = enabled_limit_seconds(mode, mode.limit_time)
            self.limit_time = timedelta(seconds=seconds) if seconds is not None else None
            self.limit_count = mode.limit_count if mode.limit_count_enable else None
            self._native_battle_config = self.conf.general_battle
            return dict(count=self.limit_count, seconds=seconds)
        if self.native_command == 'Hyakkiyakou':
            mode = self._config.hyakkiyakou_config
            seconds = enabled_limit_seconds(mode, mode.hya_limit_time)
            self.limit_count = mode.hya_limit_count if mode.limit_count_enable else None
            self.limit_time = timedelta(seconds=seconds) if seconds is not None else None
            return dict(count=self.limit_count, seconds=seconds)
        from tasks.BondlingFairyland.config import BondlingClass, BondlingMode
        self._native_bondling = self.config.bondling_fairyland
        mode = self._native_bondling.bondling_config
        return dict(role=mode.user_status, search_only=mode.bondling_mode == BondlingMode.MODE1,
                    use_stone=mode.bondling_stone_enable, allow_search=mode.bondling_search_enable,
                    money_limit=mode.limit_num if mode.check_enable else None,
                    limit=mode.limit_count if mode.limit_count_enable else None,
                    stone_index=BondlingClass.get_index(mode.bondling_stone_class))

    def _native_action(self, action):
        if action['op'] != 'farming':
            return super()._native_action(action)
        step = action['step']
        op = step['op']
        if op.startswith('bondling_'):
            return self._bondling_action(step)
        if op == 'hero_prepare':
            self.switch_hero(self.conf.herotest.layer)
            self.init_pages()
        elif op == 'hero_goto':
            self.goto_page(self.page_hero_mode)
        elif op == 'hero_lock':
            self.check_and_lock_team()
        elif op == 'hero_can_run':
            return bool(self.can_run(self.conf.herotest.layer))
        elif op == 'hero_enter':
            return bool(self.enter_battle())
        elif op == 'hero_success':
            return self.success
        elif op == 'hyakki_switch_onmyoji':
            self.switch_onmyoji(self._config.hyakkiyakou_config.hya_onmyoji)
        elif op == 'hyakki_one':
            self.one()
        elif op == 'hyakki_progress':
            self.log_round_progress(step['count'])
        else:
            raise ValueError(f'Unknown farming operation: {op}')
        return None

    def _bondling_action(self, step):
        from tasks.BondlingFairyland.config import BondlingClass
        op = step['op']
        config = self._native_bondling
        mode = config.bondling_config
        if op == 'bondling_money':
            from tasks.GameUi.page import page_mall
            self.goto_page(page_mall, confirm_wait=2.5)
            self.ui_click(self.I_MALL_SCCALES, self.I_MALL_SCCALES_CHECK)
            self.ui_click(self.I_MALL_BONDLINGS_SURE, self.I_MALL_BONDLINGS_ON)
            current, _, _ = self.O_BL_CHECK_MONEY.ocr(self.device.image)
            logger.info(f'契忆数量: {current}，上限: {mode.limit_num}')
            return int(current)
        if op == 'bondling_switch_soul':
            self.switch_soul()
        elif op == 'bondling_select_area':
            self.goto_ball_area(BondlingClass.get_index(mode.bondling_stone_class))
        elif op == 'bondling_set_count':
            self.current_count = 0
            self.limit_count = step['limit']
        elif op == 'bondling_require_solo':
            raise ValueError(f'Now is model1, but user status is not alone, current: {mode.user_status.value}')
        elif op == 'bondling_search':
            self.run_search(mode)
        elif op == 'bondling_member':
            self.run_member()
        elif op == 'bondling_in_search':
            return bool(self.in_search_ui(screenshot=step['screenshot']))
        elif op == 'bondling_in_catch':
            return bool(self.in_catch_ui())
        elif op == 'bondling_select_stone':
            return bool(self.ball_click(step['index']))
        elif op == 'bondling_use_stone':
            return bool(self.run_stone(step['enabled']))
        elif op == 'bondling_search_batch':
            from random import randint
            return bool(self.run_search(mode, limit_cnt=randint(5, 20)))
        elif op == 'bondling_switch_capture_soul':
            self._switch_soul_capture()
        elif op == 'bondling_capture_settings':
            self.capture_setting(mode.bondling_mode)
        elif op == 'bondling_catch':
            try:
                return bool(self.run_catch(mode, config.battle_config))
            except self._native_bondling_number_max:
                logger.error('Bondling number max, exit')
                return False
        else:
            raise ValueError(f'Unknown Bondling operation: {op}')
        return None


class ExplorationTask(NativeTask):
    def _native_settings(self):
        return self._config.exploration_config.user_status

    def _native_action(self, action):
        if action['op'] != 'exploration':
            return super()._native_action(action)
        from module.base.timer import Timer
        step = action['step']
        op = step['op']
        if op == 'scene':
            return self.get_current_scene().name.lower()
        if op == 'safe_click':
            return bool(self.click(self.C_SAFE_RANDOM, interval=1.5))
        if op == 'prepare':
            self.pre_process()
        elif op == 'init_timers':
            if not step['member']:
                self.search_fail_timer = Timer(self.SEARCH_SWIPE_INTERVAL)
            self._native_friend_leave_timer = Timer(self.FRIEND_LEAVE_TIMEOUT)
        elif op == 'reset_search':
            self._reset_search_state(reset_swipe_cnt=step['reset_swipe'])
            if step['clear_click']:
                self.device.click_record_remove(self.S_SWIPE_BACKGROUND_RIGHT.name)
        elif op == 'world_stable':
            return bool(self.wait_world_stable())
        elif op == 'check_exit':
            return bool(self.check_exit())
        elif op == 'round_limit':
            return bool(self.round_limit_reached())
        elif op == 'dismiss_exit_prompt':
            self.wait_until_stable(self.I_UI_CANCEL, timer=Timer(0.6, 2))
            if self.appear(self.I_UI_CANCEL):
                self.ui_click_until_disappear(self.I_UI_CANCEL)
        elif op == 'open_level':
            self.open_expect_level()
        elif op == 'in_room':
            return bool(self.is_in_room())
        elif op == 'wait_team':
            self.wait_until_stable(self.I_ADD_2, timer=Timer(0.8, 1))
        elif op == 'fire_ready':
            return bool(self.appear(self.I_FIRE, threshold=0.8))
        elif op == 'start_team':
            self.ui_click_until_disappear(self.I_FIRE, interval=1)
        elif op == 'invite':
            return bool(self.run_invite(config=self._invite_config, is_first=True))
        elif op == 'accept_invite':
            return bool(self.check_then_accept())
        elif op == 'initialize_map':
            from tasks.Exploration.config import AutoRotate
            if self._config.exploration_config.auto_rotate == AutoRotate.yes:
                self.enter_settings_and_do_operations()
            args = {'timeout': 5} if step['solo'] else {}
            self.ui_click(self.I_E_AUTO_ROTATE_OFF, stop=self.I_E_AUTO_ROTATE_ON, **args)
        elif op == 'treasure':
            return bool(self._handle_treasure_box())
        elif op == 'paper_doll':
            return bool(self.ui_get_reward(self.I_BATTLE_REWARD))
        elif op == 'mate_left':
            return bool(self._check_mate_leave(self._native_friend_leave_timer))
        elif op == 'find_fight':
            self._native_fight_button = self.search_up_fight()
            return self._native_fight_button is not None
        elif op == 'fight':
            boss = step['boss']
            if self.fire(self.I_BOSS_BATTLE_BUTTON if boss else self._native_fight_button):
                logger.info(f'{"Boss battle" if boss else "Fight"}, minions cnt {self.minions_cnt}')
        elif op == 'search_next_area':
            self._search_next_area()
        elif op == 'collect_reward':
            self.collect_exploration_reward()
        elif op == 'take_over_battle':
            self.take_over_exploration_battle()
        elif op == 'recover_page':
            self.recover_exploration_page()
        elif op == 'finish':
            self.post_process()
        else:
            raise ValueError(f'Unknown Exploration operation: {op}')
        return None


class RealmRaidTask(NativeTask):
    def _native_settings(self):
        config = self._native_raid = self.config.realm_raid
        mode = config.raid_config
        return dict(soul=config.switch_soul_config.model_dump(), lock=config.general_battle_config.lock_team_enable,
                    minimum_tickets=mode.number_base, count=mode.number_attack, exit_four=mode.exit_four,
                    three_refresh=mode.three_refresh, on_failure=mode.when_attack_fail)

    def _native_action(self, action):
        if action['op'] != 'realm_raid':
            return super()._native_action(action)
        step = action['step']
        op = step['op']
        if op == 'resume_result':
            self.resume_raid_result()
        elif op == 'lock':
            self.ensure_lock(step['locked'])
        elif op == 'is_frog':
            return bool(self.is_frog(True))
        elif op == 'check_ticket':
            return bool(self.check_ticket(step['minimum']))
        elif op == 'find_target':
            medal, index = self._native_raid_target = self.find_one(False)
            return int(index) if medal or index else None
        elif op == 'retreat_four':
            return bool(self.retreat_four(self._native_raid_target[1], self._native_raid))
        elif op == 'fight':
            medal, index = self._native_raid_target
            config = self._native_raid.general_battle_config
            lock_before = config.lock_team_enable
            if index != 1 and self.check_medal_is_frog(step['frog_event'], medal, index):
                config.lock_team_enable = False
            try:
                self.fire(index)
                return bool(self.run_general_battle(config))
            finally:
                if lock_before:
                    config.lock_team_enable = lock_before
        elif op == 'wait_for_return':
            self.wait_until_appear(self.I_BACK_RED, skip_first_screenshot=True, wait_time=3)
        elif op == 'claim_reward':
            return bool(self.reward_detect_click(False))
        elif op == 'has_three_wins':
            return bool(self.appear(self.I_RR_THREE, threshold=0.8))
        elif op == 'refresh':
            return bool(self.check_refresh())
        else:
            raise ValueError(f'Unknown RealmRaid operation: {op}')
        return None


def load_native_task(command, executable, features, original_load, name, path):
    if command == 'Sougenbi' and 'sougenbi' in features:
        original = original_load(name, path).ScriptTask

        class ScriptTask(NativeTask, original):
            def _native_settings(self):
                config = self.config.sougenbi
                mode = config.sougenbi_config
                return dict(
                    battle_settings(self, config, mode.sougenbi_class, mode),
                    buff_enable=mode.buff_enable,
                    buffs=[mode.buff_gold_50_click, mode.buff_gold_100_click,
                           mode.buff_exp_50_click, mode.buff_exp_100_click],
                )
    elif command == 'GoryouRealm' and 'goryou_realm' in features:
        from tasks.GoryouRealm.config import GoryouClass
        original = original_load(name, path).ScriptTask

        class ScriptTask(NativeTask, original):
            def run(self):
                try:
                    return super().run()
                except GamePageUnknownError as error:
                    self._retry_later(str(error))

            def _native_settings(self):
                config = self.config.goryou_realm
                mode = config.goryou_config
                stages = (GoryouClass.Dark_Divine_Dragon, GoryouClass.Dark_Hakuzousu,
                          GoryouClass.Dark_Black_Panther, GoryouClass.Dark_Peacock)
                stage = None if mode.goryou_class == GoryouClass.RANDOM else stages.index(mode.goryou_class)
                return battle_settings(self, config, stage, mode)
    elif command == 'SixRealms' and 'moon_sea' in features:
        original = original_load(name, path).ScriptTask

        class ScriptTask(MoonSeaTask, original):
            pass
    elif command == 'Orochi' and 'orochi' in features:
        from tasks.Orochi.page import page_orochi
        original = original_load(name, path).ScriptTask

        class ScriptTask(NativeTask, original):
            def _native_settings(self):
                config = self.config.orochi
                mode = config.orochi_config
                return dict(soul=config.switch_soul.model_dump(), role=mode.user_status,
                            soul_buff=mode.soul_buff_enable)

            def _native_action(self, action):
                if action['op'] == 'goto' and action['page'] == 'orochi':
                    self.goto_page(page_orochi)
                    return None
                if action['op'] == 'battle_progress':
                    progress = super()._native_action(action)
                    seconds = self.limit_time.total_seconds() if self.limit_time is not None else None
                    progress.update(limit_count=self.limit_count, limit_seconds=seconds)
                    return progress
                if action['op'] != 'orochi':
                    return super()._native_action(action)
                return self._orochi_action(action['step'])

            @property
            def _native_battle_config(self):
                return self.config.orochi.general_battle_config

            def _orochi_action(self, step):
                op = step['op']
                config = self.config.orochi
                invite = config.invite_config
                if op == 'prepare':
                    self.orochi_switch_soul()
                    mode = self.config.orochi.orochi_config
                    self.current_count = 0
                    self.limit_count = mode.limit_count if mode.limit_count_enable else None
                    seconds = enabled_limit_seconds(mode, mode.limit_time)
                    self.limit_time = timedelta(seconds=seconds) if seconds is not None else None
                elif op == 'in_battle':
                    return bool(self.is_in_battle(step['screenshot']))
                elif op == 'set_soul_buff':
                    self.soul(is_open=step['enabled'])
                elif op == 'select_layer':
                    self.check_layer(config.orochi_config.layer)
                    if step['force_lock']:
                        config.general_battle_config.lock_team_enable = True
                    self.check_lock(config.general_battle_config.lock_team_enable)
                elif op == 'create_team':
                    self.create_room()
                elif op == 'set_team_private':
                    if step['private']:
                        self.ensure_private()
                    else:
                        self.ensure_public()
                elif op == 'confirm_team':
                    self.create_ensure()
                elif op == 'repeat_invite':
                    return bool(self.check_and_invite(invite.default_invite))
                elif op == 'pet_reward':
                    return bool(self.appear_then_click(self.I_PET_PRESENT, action=self.C_WIN_3, interval=1))
                elif op == 'in_room':
                    return bool(self.is_in_room())
                elif op == 'room_dead':
                    return bool(self.is_room_dead())
                elif op == 'invite':
                    if step['first']:
                        return bool(self.run_invite(config=invite, is_first=True))
                    return bool(self.run_invite(config=invite))
                elif op == 'exit_room':
                    self.exit_room()
                elif op == 'exit_team':
                    self.exit_team()
                elif op == 'exit_battle':
                    self.exit_battle()
                elif op == 'record_wait':
                    self.device.stuck_record_add('BATTLE_STATUS_S')
                elif op == 'clear_stuck':
                    self.device.stuck_record_clear()
                elif op == 'accept_invite':
                    return bool(self.check_then_accept())
                elif op == 'wait_battle':
                    return bool(self.wait_battle(wait_time=invite.wait_time))
                elif op == 'take_over_battle':
                    return bool(self.check_take_over_battle(False, config=self._native_battle_config))
                elif op == 'resume_pending_battle':
                    return bool(self.resume_pending_battle())
                elif op == 'wild_fire':
                    if step['click']:
                        return bool(self.appear_then_click(self.I_OROCHI_WILD_FIRE, interval=1, threshold=0.8))
                    return bool(self.appear(self.I_OROCHI_WILD_FIRE, threshold=0.8))
                elif op == 'schedule':
                    self.set_next_run('Orochi', finish=step['success'], success=step['success'])
                else:
                    raise ValueError(f'Unknown Orochi operation: {op}')
                return None
    elif command in ('FallenSun', 'EternitySea', 'OtherWorldTwilight', 'EvoZone') and 'dungeons' in features:
        original = original_load(name, path).ScriptTask

        class ScriptTask(DungeonTask, original):
            pass
    elif command in ('HeroTest', 'Hyakkiyakou', 'BondlingFairyland') and 'farming' in features:
        module = original_load(name, path)

        class ScriptTask(FarmingTask, module.ScriptTask):
            _native_bondling_number_max = getattr(module, 'BondlingNumberMax', None)
    elif command == 'Exploration' and 'exploration' in features:
        original = original_load(name, path).ScriptTask

        class ScriptTask(ExplorationTask, original):
            pass
    elif command == 'RealmRaid' and 'realm_raid' in features:
        original = original_load(name, path).ScriptTask

        class ScriptTask(RealmRaidTask, original):
            pass
    elif 'guild' in features and command in (
        'KekkaiUtilize', 'KekkaiActivation', 'RyouToppa', 'AbyssShadows',
        'DemonRetreat', 'Dokan',
    ):
        from native_guild import GuildTask

        module = original_load(name, path)

        class ScriptTask(GuildTask, module.ScriptTask):
            _native_module = module
    elif 'activities' in features and command in ('ActivityShikigami', 'MetaDemon', 'FrogBoss'):
        from native_activities import ActivityTask

        module = original_load(name, path)

        class ScriptTask(ActivityTask, module.ScriptTask):
            _native_module = module
    else:
        return None
    ScriptTask.native_command = command
    ScriptTask.native_executable = executable
    return SimpleNamespace(ScriptTask=ScriptTask)
