"""Game operations for the Rust guild workflows."""
import re
from datetime import datetime, timedelta

from module.exception import TaskEnd
from module.logger import logger
from native_tasks import NativeTask, duration_seconds


class GuildTask(NativeTask):
    def _native_settings(self):
        command = self.native_command
        if command == 'KekkaiUtilize':
            return self.config.kekkai_utilize.utilize_config.utilize_enable
        if command == 'KekkaiActivation':
            config = self.config.kekkai_activation.activation_config
            return config.exchange_before, config.exchange_max
        if command == 'Hunt':
            config = self.config.hunt.hunt_config
            return config.kirin_group_team, config.netherworld_group_team
        if command == 'RyouToppa':
            config = self.config.ryou_toppa
            raid = config.raid_config
            return dict(soul=config.switch_soul_config.model_dump(), access=raid.ryou_access,
                        locked=config.general_battle_config.lock_team_enable,
                        count=raid.limit_count, seconds=duration_seconds(raid.limit_time),
                        areas=len(self._native_module.area_map))
        if command == 'AbyssShadows':
            config = self.config.abyss_shadows
            return dict(soul=config.switch_soul_config.model_dump(),
                        smart=config.abyss_shadows_combat_time.CombatTime_enable,
                        weekday=datetime.now().weekday())
        if command == 'DemonRetreat':
            return self.config.demon_retreat.switch_soul_config.model_dump(), datetime.now().weekday()
        if command == 'GuildActivityMonitor':
            config = self.config.guild_activity_monitor.guild_activity_monitor_combat_time
            self._native_monitor_start = datetime.now()
            return dict(weekdays=sorted({int(day) for day in re.findall(r'\d+', config.run_days)
                                        if 1 <= int(day) <= 7}),
                        today=self._native_monitor_start.weekday() + 1, ocr=config.use_ocr,
                        duration=config.monitor_duration * 60, interval=config.detection_interval)
        if command == 'Dokan':
            config = self.config.dokan.dokan_config
            return dict(skip_today=config.monday_to_thursday and datetime.now().weekday() >= 4,
                        allow_start=config.try_start_dokan, cheer=config.dokan_auto_cheering_while_cd)
        raise ValueError(f'Unknown guild settings: {command}')

    def _native_rule(self, name):
        if name == 'I_REALM_RAID' and self.native_command == 'RyouToppa':
            return self._native_module.RealmRaidAssets.I_REALM_RAID
        return super()._native_rule(name)

    def _native_action(self, action):
        if action['op'] != 'guild':
            return super()._native_action(action)
        step = action['step']
        op = step['op']
        operations = {
            'enter_realm': 'goto_realm', 'utilize_card': 'check_utilize_add',
            'harvest_shared_card': 'check_utilize_harvest', 'harvest_card': 'harvest_card',
            'hunt_kirin': 'kirin', 'hunt_netherworld': 'netherworld',
            'plan_hunt': 'plan_tomorrow_hunt', 'open_toppa': 'start_ryou_toppa',
            'plan_toppa': 'plan_tomorrow_ryoutoppa', 'flush_areas': 'flush_area_cache',
            'enter_abyss': 'goto_abyss_shadows', 'return_home': 'goto_main',
            'finish_banquet': 'set_config', 'plan_banquet': 'plan_next_run',
        }
        if op in operations:
            getattr(self, operations[op])()
        elif op == 'replace_trainees':
            config = (self.config.kekkai_activation.activation_config
                      if self.native_command == 'KekkaiActivation'
                      else self.config.kekkai_utilize.utilize_config)
            self.check_max_lv(config.shikigami_class)
        elif op == 'harvest_box':
            config = self.config.kekkai_utilize.utilize_config
            self.check_box_ap_or_exp(config.box_ap_enable, config.box_exp_enable, config.box_exp_waste)
        elif op == 'harvest_guild':
            self.recive_guild_ap_or_assets(self.config.kekkai_utilize.utilize_config.harvest_guild_max_times)
        elif op == 'activate_card':
            self.run_activation(self.config.kekkai_activation.activation_config)
        elif op == 'mission_count':
            current, _, total = self.O_CM_NUMBER.ocr(self.device.image)
            return int(current), int(total)
        elif op == 'select_mission':
            self.select_mission(self.config.collective_missions.missions_config.missions_select)
        elif op == 'detect_mission':
            mission, self._native_mission_index = self.detect_best()
            return {
                'BL': 'bondling', 'FEED': 'feed', 'AW1': 'donate', 'AW2': 'donate',
                'AW3': 'donate', 'GR1': 'donate', 'GR2': 'donate', 'GR3': 'donate',
                'SO1': 'soul', 'SO2': 'soul',
            }.get(mission.name, 'unknown')
        elif op == 'complete_mission':
            method = {'bondling': self._bondling_fairyland, 'feed': self._feed,
                      'donate': self._donate, 'soul': self._soul}
            method[step['kind']](self._native_mission_index)
        elif op == 'hunt_time':
            self.con_time = self.config.hunt.hunt_time
            try:
                return self.kirin_day if self.check_datetime() else None
            except TaskEnd:
                return None
        elif op == 'prepare_toppa':
            module = self._native_module
            self.medal_grid = module.ImageGrid([
                getattr(module.RealmRaidAssets, f'I_MEDAL_{medals}') for medals in range(5, -1, -1)])
        elif op == 'has_toppa_ticket':
            return bool(self.has_ticket())
        elif op == 'attack_area':
            return bool(self.attack_area(step['index']))
        elif op in ('select_abyss', 'change_area', 'current_area', 'find_enemy', 'fight_and_switch',
                    'fight_counts', 'wait_abyss', 'plan_abyss'):
            return self._native_abyss(step)
        elif op == 'enter_retreat':
            return bool(self.goto_demon_retreat())
        elif op == 'fight_retreat':
            return bool(self.demon_retreat())
        elif op == 'retreat_reward':
            self.ui_reward_appear_click(True)
        elif op == 'plan_retreat':
            self.custom_next_run(task=self.native_command, time_delta=step['days'],
                                 custom_time=self.config.demon_retreat.demon_retreat_time.custom_run_time)
        elif op == 'init_banquet':
            self.run_time = self.config.guild_banquet.guild_banquet_time
            weekdays = self._native_module.WEEKDAYDICT
            self.banquet_day_1 = self.get_key_from_value(weekdays, self.run_time.day_1.value)
            self.banquet_day_2 = self.get_key_from_value(weekdays, self.run_time.day_2.value)
            self.banquet_day_1_start_time = self.run_time.run_time_1
            self.banquet_day_2_start_time = self.run_time.run_time_2
        elif op == 'retry_banquet':
            if self.check_runtime():
                self.set_next_run(task=self.native_command, finish=True,
                                  target=datetime.now() + timedelta(minutes=5))
        elif op in ('plan_monitor', 'read_notice', 'trigger_notice'):
            return self._native_monitor(step)
        elif op == 'dokan':
            return self._native_dokan(step['action'])
        else:
            raise ValueError(f'Unknown guild operation: {op}')
        return None

    def _native_abyss(self, step):
        op = step['op']
        module = self._native_module
        if op in ('select_abyss', 'change_area'):
            area = getattr(module.AreaType, step['area'].upper())
            if op == 'select_abyss':
                return bool(self.select_boss(area))
            self.change_area(area)
        elif op == 'current_area':
            current = self.check_current_area()
            return next((name.lower() for name in ('DRAGON', 'PEACOCK', 'FOX', 'LEOPARD')
                         if current is getattr(module.AreaType, name)), None)
        elif op in ('find_enemy', 'fight_and_switch'):
            kind = step['kind']
            enemy = getattr(module.EmemyType, kind.upper())
            if op == 'find_enemy':
                return bool(self.find_enemy(enemy))
            attr = f'{kind}_fight_count'
            count = self.fight_and_switch(enemy, step['limit'], getattr(self, attr), self.switch_area)
            setattr(self, attr, count)
        elif op == 'fight_counts':
            return self.boss_fight_count, self.general_fight_count, self.elite_fight_count
        elif op == 'wait_abyss':
            self.wait_until_disappear(self.I_WAIT_TO_START)
        elif op == 'plan_abyss':
            day = {4: 'friday', 5: 'saturday', 6: 'sunday'}[step['weekday']]
            config = self.config.abyss_shadows.abyss_shadows_time
            self.custom_next_run(task=self.native_command, time_delta=step['days'],
                                 custom_time=getattr(config, f'custom_run_time_{day}'))
        return None

    def _native_monitor(self, step):
        op = step['op']
        config = self.config.guild_activity_monitor
        if op == 'plan_monitor':
            target = self._native_monitor_start + timedelta(days=step['days'])
            server_time = config.scheduler.server_update
            if (server_time.hour, server_time.minute, server_time.second) != (9, 0, 0):
                target = datetime.combine(target.date(), server_time)
            self.set_next_run(task=self.native_command, success=None, finish=False, server=False, target=target)
            return None
        if not hasattr(self, '_native_keyword_map'):
            self._native_keyword_map = self.build_keyword_map()
        if op == 'read_notice':
            keywords = list(self._native_keyword_map)
            if config.guild_activity_monitor_combat_time.use_ocr:
                return 0, self.get_notification_info_ocr(keywords)
            return self.get_notification_info(keywords)
        keyword = step['keyword']
        try:
            self.trigger_activity_task(keyword, self._native_keyword_map[keyword])
        except TaskEnd:
            pass
        return None

    def _native_dokan(self, step):
        op = step['op']
        config = self.config.dokan
        dokan = config.dokan_config
        if op == 'init':
            config.attack_count_config.init_attack_count(callback=self.config.save)
        elif op == 'scene':
            in_dokan, scene = self.get_current_scene(True)
            if not in_dokan:
                return 'outside'
            return {
                1: 'gathering', 2: 'in_field', 3: 'start_challenge', 4: 'cooldown',
                6: 'first_master', 7: 'second_master', 9: 'abandon_vote',
                10: 'failed_vote', 12: 'battle_over', 13: 'boss_waiting', 14: 'master_battling',
                15: 'rank', 16: 'battle_over', 97: 'finding', 98: 'found', 99: 'finished',
            }.get(scene.value, 'other')
        elif op == 'navigate':
            self.goto_dokan_scene()
        elif op == 'count':
            return self.update_remain_attack_count()
        elif op == 'create':
            self.creat_dokan()
        elif op == 'find':
            return bool(self.find_dokan(dokan.find_dokan_score))
        elif op == 'wait_for_found':
            self.wait_until_appear(self.I_RYOU_DOKAN_CENTER_TOP, True, 5)
        elif op == 'enter':
            self.enter_dokan()
        elif op == 'choose_priority':
            self.dokan_choose_attack_priority(attack_priority=dokan.dokan_attack_priority)
            self.attack_priority_selected = True
        elif op == 'switch_soul':
            self.switch_soul_in_dokan()
        elif op == 'clear_checks':
            if step['clicks']:
                self.device.click_record_clear()
            self.device.stuck_record_clear()
        elif op == 'master_count':
            return config.attack_count_config.attack_dokan_master_count()
        elif op == 'daily_count':
            return config.attack_count_config.daily_attack_count
        elif op == 'abandon':
            self.abandoned_toppa()
        elif op == 'quit_battle':
            self.quit_battle()
        elif op == 'set_preset':
            preset = dokan.preset_group_2 if step['master'] else dokan.preset_group_1
            group, team = dokan.parse_preset_group(preset)
            if dokan.switch_preset_enable and group:
                self.switch_preset_team(dokan.switch_preset_enable, group, team)
                if step['wait']:
                    self.wait_until_appear(self.I_PRESET, False, 3)
        elif op == 'battle':
            return bool(self.dokan_battle(config, step['count']))
        elif op == 'reset_marks':
            self.green_mark_done = False
        elif op == 'cheer':
            self.start_cheering()
        elif op == 'vote_abandon':
            self.click(self.I_RYOU_DOKAN_ABANDONED_TOPPA_ABANDONED)
        elif op == 'schedule':
            if step['skip_today']:
                self.next_run(True)
            else:
                self.next_run(skip_today=False, is_dokan_activated=step['activated'])
        else:
            raise ValueError(f'Unknown Dokan operation: {op}')
        return None
