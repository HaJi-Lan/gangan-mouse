"""Compare task workflows through the desktop loader using simulated game screens."""
import os
from pathlib import Path
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]

PRIORITY_WORKFLOWS = r'''
from collections import deque
from datetime import datetime, time, timedelta
from types import SimpleNamespace
from unittest.mock import Mock, patch

import script
from module.config.config_model import ConfigModel
from module.exception import GamePageUnknownError, TaskEnd
from native_backend import NativeClient
from scrolls_cycle import ScrollsCycle
from task_policy import install_runtime_policy

model = ConfigModel()
config = SimpleNamespace(model=model, **{key: getattr(model, key) for key in type(model).model_fields})
client = NativeClient(sys.argv[1])
install_runtime_policy(client)


def task_for(command):
    path = str(Path.cwd() / 'tasks' / command / 'script_task.py')
    cls = script.load_module('script_task', path).ScriptTask
    assert cls.native_command == command, command
    task = object.__new__(cls)
    task.config = config
    task.device = SimpleNamespace(image=None, stuck_record_add=Mock(), click_record_remove=Mock())
    task.start_time = datetime.now()
    task.current_count = 0
    frames = iter(range(100))
    task.screenshot = lambda: next(frames)
    task.appear = Mock(return_value=False)
    task.appear_then_click = Mock(return_value=False)
    task.goto_page = Mock()
    task.ui_click = Mock()
    task.check_lock = Mock()
    task.set_next_run = Mock()
    return task


def execute(task, **schedule):
    try:
        task.run()
    except TaskEnd:
        pass
    else:
        raise AssertionError(f'Expected TaskEnd for {task.native_command}')
    task.set_next_run.assert_called_once_with(task=task.native_command, **schedule)


try:
    mode = model.sougenbi.sougenbi_config
    mode.limit_time = time(minute=1)
    mode.limit_count = 2
    for time_enabled, count_enabled, expired, count_reached, ticket_reads in (
        (True, False, False, True, 1),
        (True, False, True, False, 0),
        (False, True, True, False, 1),
        (False, True, False, True, 0),
        (True, True, False, True, 0),
        (True, True, True, False, 0),
        (False, False, True, True, 1),
    ):
        mode.limit_time_enable = time_enabled
        mode.limit_count_enable = count_enabled
        task = task_for('Sougenbi')
        if expired:
            task.start_time -= timedelta(minutes=2)
        if count_reached:
            task.current_count = mode.limit_count
        task.appear = lambda rule, **_: rule in (task.I_S_CHECK_SOUGENBI, task.I_S_FIRE_FOOLERY, task.I_CHECK_EXPLORATION)
        task.O_S_FOOLERY = SimpleNamespace(ocr=Mock(return_value=0))
        execute(task, success=True, finish=True)
        assert task.O_S_FOOLERY.ocr.call_count == ticket_reads

    from tasks.GoryouRealm.config import GoryouClass
    model.goryou_realm.goryou_config.goryou_class = GoryouClass.Dark_Hakuzousu
    task = task_for('GoryouRealm')
    fire = deque([False, True, True, True, True, True])
    task.appear = lambda rule, **_: fire.popleft() if rule is task.I_GR_FIRE else False
    task.click = Mock(return_value=True)
    read = Mock(side_effect=[('0', .99), ('0', .99), ('0', .99)])
    task.O_GR_TICKET = SimpleNamespace(
        crop=lambda *_: None, pre_process=lambda _: None, roi=None,
        model=SimpleNamespace(ocr_single_line=read), score=.6)
    execute(task, success=True, finish=True)
    task.click.assert_called_once_with(task.C_GR_C_2, interval=1.0)
    assert read.call_count == 3

    mode = model.goryou_realm.goryou_config
    mode.limit_count_enable = True
    mode.limit_count = 3
    import cv2
    import numpy as np
    from module.ocr.ppocr import TextSystem

    task = task_for('GoryouRealm')
    task.in_battle = False
    task.appear = lambda rule, **_: rule is task.I_GR_FIRE and not task.in_battle
    fixture = Path.cwd().parents[1] / 'tests/fixtures/goryou/ticket-1437.png'
    ticket = cv2.cvtColor(cv2.imdecode(np.fromfile(fixture, dtype=np.uint8), cv2.IMREAD_COLOR), cv2.COLOR_BGR2RGB)
    task.device.image = np.zeros((720, 1280, 3), dtype=np.uint8)
    task.device.image[4:45, 938:1038] = ticket
    ocr = TextSystem()

    def read_goryou(image):
        if task.current_count == 1:
            return ocr.ocr_single_line(image)
        return str(1438 - task.current_count), .99

    def start_goryou(*args, **kwargs):
        task.in_battle = True
        return True

    def finish_goryou(**kwargs):
        task.current_count += 1
        task.in_battle = False
        return True

    from module.atom.ocr import RuleOcr

    roi = task.O_GR_TICKET.roi
    task.O_GR_TICKET = RuleOcr(name='GR_TICKET', mode='Digit', method='Default', roi=roi, area=roi, keyword='')
    read = Mock(side_effect=read_goryou)
    task.O_GR_TICKET.model = SimpleNamespace(ocr_single_line=read)
    task.appear_then_click = start_goryou
    task.run_general_battle = finish_goryou
    execute(task, success=True, finish=True)
    assert task.current_count == 3
    assert read.call_count == 6

    task = task_for('GoryouRealm')
    task.goto_page.side_effect = GamePageUnknownError('missing page')
    try:
        task.run()
    except TaskEnd:
        pass
    task.set_next_run.assert_not_called()

    from tasks.Orochi.config import UserStatus
    model.orochi.orochi_config.user_status = UserStatus.ALONE
    task = task_for('Orochi')
    task.orochi_switch_soul = Mock()
    task.is_in_battle = Mock(return_value=False)
    task.check_layer = Mock()
    task.appear = lambda rule, **_: rule is task.I_OROCHI_FIRE

    def settle():
        task.current_count = model.orochi.orochi_config.limit_count
        return True

    task.resume_pending_battle = Mock(side_effect=lambda: settle() if task.resume_pending_battle.call_count == 1 else False)
    task.appear_then_click = Mock(return_value=False)
    try:
        task.run()
    except TaskEnd:
        pass
    assert task.resume_pending_battle.call_count == 2
    task.set_next_run.assert_called_once_with('Orochi', finish=True, success=True)

    model.orochi.orochi_config.user_status = UserStatus.LEADER
    model.orochi.orochi_config.limit_count = 2
    model.orochi.general_battle_config.lock_team_enable = False
    task = task_for('Orochi')
    task.orochi_switch_soul = Mock()
    task.is_in_battle = Mock(return_value=False)
    task.check_layer = Mock()
    task.appear = lambda rule, **_: rule is task.I_CHECK_TEAM
    task.create_room = Mock()
    task.ensure_private = Mock()
    task.create_ensure = Mock()
    task.check_and_invite = Mock(return_value=False)
    task.is_in_room = Mock(return_value=True)
    task.run_invite = Mock(return_value=False)
    task.exit_room = Mock()
    task.exit_team = Mock()
    try:
        task.run()
    except TaskEnd:
        pass
    task.check_lock.assert_called_once_with(True)
    task.run_invite.assert_called_once_with(config=model.orochi.invite_config, is_first=True)
    task.set_next_run.assert_called_once_with('Orochi', finish=False, success=False)

    for command, enter in [('FallenSun', 'fallen_sun_enter'), ('EternitySea', '_enter_eternity_sea'),
                           ('OtherWorldTwilight', None), ('EvoZone', 'evozone_enter')]:
        task = task_for(command)
        task.create_room = Mock(return_value=False)
        task.ensure_private = Mock()
        task.create_ensure = Mock()
        task.check_and_invite = Mock(return_value=False)
        task.is_in_room = Mock(return_value=True)
        task.run_invite = Mock(return_value=False)
        task.exit_room = Mock()
        task.exit_team = Mock()
        task.appear = lambda rule, **_: rule is task.I_CHECK_TEAM
        task.check_layer = Mock()
        task._wait_room_stable = Mock()
        task._back_to_soul_zones = Mock()
        if enter:
            setattr(task, enter, Mock())
        name = task._infer_task_category()
        mode = getattr(getattr(config, name), name + '_config')
        mode.user_status = 'leader'
        execute(task, success=False, finish=command == 'OtherWorldTwilight')
        if enter:
            task.run_invite.assert_called_once()
        else:
            task.run_invite.assert_not_called()

    from tasks.SixRealms.common import MoonSeaType
    task = task_for('SixRealms')
    model.six_realms.six_realms_gate.limit_count = 1
    task._start = Mock()
    task.wait_animate_stable = Mock()
    task.in_main = Mock(return_value=True)
    task.decide = Mock(side_effect=[(MoonSeaType.island102, 1, (0, 0, 1, 1)),
                                    (MoonSeaType.island101, 1, (1, 1, 2, 2)),
                                    (MoonSeaType.island106, 0, (0, 0, 0, 0))])
    task.activate_store = Mock()
    task.enter_island = Mock()
    task.island_name = Mock(return_value=MoonSeaType.island101)
    task.run_l101 = Mock()
    task.boss_team_lock = Mock()
    task.boss_battle = Mock(return_value=True)
    task.appear = lambda rule, **_: rule is task.I_CHECK_EXPLORATION
    execute(task, success=True, finish=True)
    task.enter_island.assert_called_once_with(isl_type=MoonSeaType.island101, isl_roi=(1, 1, 2, 2))
    task.run_l101.assert_called_once()
    task.boss_battle.assert_called_once()

    task = task_for('HeroTest')
    task.switch_hero = Mock()
    task.init_pages = lambda: setattr(task, 'page_hero_mode', object())
    task.check_and_lock_team = Mock()
    task.can_run = Mock(return_value=True)
    task.enter_battle = Mock(return_value=False)
    task.success = False
    execute(task, success=False)

    task = task_for('Hyakkiyakou')
    model.hyakkiyakou.hyakkiyakou_config.hya_limit_count = 1
    task.switch_onmyoji = Mock()
    task.one = Mock()
    task.appear = lambda rule, **_: rule in (task.I_HACCESS, task.I_HCLOSE_RED)
    task.ui_click_until_disappear = Mock()
    execute(task, success=True, finish=False)
    task.one.assert_called_once()

    task = task_for('BondlingFairyland')
    task.O_BL_CHECK_MONEY = SimpleNamespace(ocr=Mock(return_value=(0, 0, 0)))
    task.switch_soul = Mock()
    task.goto_ball_area = Mock()
    task.run_search = Mock()
    execute(task, success=True, finish=True)
    task.run_search.assert_called_once()

    from tasks.Exploration.base import Scene
    task = task_for('Exploration')
    task.get_current_scene = Mock(side_effect=[Scene.ENTRANCE, Scene.ENTRANCE, Scene.MAIN, Scene.REWARD, Scene.WORLD])
    task.enter_exploration_chapter = Mock()
    task.collect_exploration_reward = Mock()
    task.wait_world_stable = Mock(return_value=True)
    task.check_exit = Mock(side_effect=[False, True])
    task.post_process = lambda: task.set_next_run(task='Exploration', success=True, finish=False)
    execute(task, success=True, finish=False)
    task.enter_exploration_chapter.assert_called_once()
    task.collect_exploration_reward.assert_called_once()

    task = task_for('RealmRaid')
    task.resume_raid_result = Mock()
    task.ensure_lock = Mock()
    task.is_frog = Mock(return_value=False)
    task.check_ticket = Mock(side_effect=[True, False])
    task.find_one = Mock(return_value=(object(), 1))
    task.retreat_four = Mock(return_value=False)
    model.realm_raid.raid_config.exit_four = True
    execute(task, success=True, finish=True)
    task.retreat_four.assert_called_once()

    def cycle_trace(executable):
        clock = [100]
        phases, delays, timeouts = [], [], []
        cfg = SimpleNamespace(exploration=SimpleNamespace(scrolls=SimpleNamespace(
            scrolls_enable=True, scrolls_limit_minutes=1, scrolls_transition_delay_enable=True)),
            memory_scrolls=SimpleNamespace(scheduler=SimpleNamespace(enable=True)))

        def sleep(seconds):
            delays.append(seconds)
            clock[0] += seconds

        cycle = ScrollsCycle(lambda: cfg, lambda _: None, sleep=sleep, randint=lambda *_: 5,
                             clock=lambda: clock[0], on_timeout=timeouts.append,
                             native_executable=executable)
        outcomes = iter(['request', 'restart', 'retry', 'depleted', 'time'])

        def run_leg(phase):
            phases.append(phase)
            result = next(outcomes)
            if result == 'request':
                cycle.requested = 'RealmRaid'
            elif result == 'restart':
                cycle.interrupted = True
            elif result == 'depleted':
                cycle.depleted = True
            elif result == 'time':
                clock[0] += 60
            return True

        assert cycle.run('memory_scrolls', run_leg) and cycle.resume_phase == 'RealmRaid'
        assert cycle.run('memory_scrolls', run_leg) and cycle.resume_owner is None
        return phases, delays, timeouts

    native = cycle_trace(client.executable)
    assert native == cycle_trace(None)
    assert native == (['Exploration', 'RealmRaid', 'RealmRaid', 'RealmRaid', 'Exploration'],
                      [1] * 40, ['memory_scrolls']), native

    def manual_cycle(executable):
        clock = [100]
        settings = SimpleNamespace(scrolls_enable=True, scrolls_threshold=25,
                                   scrolls_limit_minutes=1, scrolls_transition_delay_enable=False)
        profile = SimpleNamespace(exploration=SimpleNamespace(scrolls=settings),
                                  memory_scrolls=SimpleNamespace(scheduler=SimpleNamespace(enable=False)))
        messages, phases = [], []
        cycle = ScrollsCycle(lambda: profile, messages.append, clock=lambda: clock[0],
                             native_executable=executable, manual=True)

        def run_leg(phase):
            phases.append(phase)
            if phases == ['Exploration']:
                task = task_for('Exploration')
                task.appear = lambda rule: rule in (task.I_E_EXPLORATION_CLICK, task.I_EXP_CREATE_TEAM)
                task.O_REALM_RAID_NUMBER1 = Mock()
                with (patch('scrolls_cycle.read_exploration_counter', return_value=25),
                      patch('diagnostics.save_counter_frame')):
                    try:
                        con = model.exploration.exploration_config
                        cycle.exploration_check(task, settings, con)
                    except TaskEnd:
                        pass
            elif phase == 'RealmRaid':
                assert cycle.raid_check(SimpleNamespace(read_ticket_count=lambda: 0)) is False
            else:
                clock[0] += 60
            return True

        assert cycle.run('memory_scrolls', run_leg)
        assert phases == ['Exploration', 'RealmRaid', 'Exploration']
        assert cycle.timed_out and cycle.started_at is None
        started_at = []
        assert cycle.run('memory_scrolls', lambda phase: started_at.append((phase, cycle.started_at)) or True)
        assert started_at == [('Exploration', clock[0])] and not cycle.timed_out
        return messages

    assert manual_cycle(client.executable) == manual_cycle(None)
finally:
    client.close()
'''

GUILD_AND_ACTIVITIES = r'''
from datetime import datetime
from types import SimpleNamespace
from unittest.mock import Mock, call, patch

import script
from module.atom.click import RuleClick
from module.config.config_model import ConfigModel
from module.exception import TaskEnd
from native_backend import NativeClient
from task_policy import install_runtime_policy

model = ConfigModel()
config = SimpleNamespace(model=model, **{key: getattr(model, key) for key in type(model).model_fields})
client = NativeClient(sys.argv[1])
assert {'guild', 'activities'} <= client.features
install_runtime_policy(client)


def task_for(command):
    path = str(Path.cwd() / 'tasks' / command / 'script_task.py')
    cls = script.load_module('script_task', path).ScriptTask
    assert cls.native_command == command, command
    task = object.__new__(cls)
    task.config = config
    task.device = Mock(image=None)
    task.start_time = datetime.now()
    task.current_count = 0
    frames = iter(range(80))
    task.screenshot = lambda: next(frames)
    task.appear = Mock(return_value=False)
    task.appear_then_click = Mock(return_value=False)
    task.goto_page = Mock()
    task.ui_click = Mock()
    task.set_next_run = Mock()
    return task


def run(task):
    try:
        task.run()
    except TaskEnd:
        return
    raise AssertionError(f'Expected TaskEnd for {task.native_command}')


try:
    model.kekkai_utilize.utilize_config.utilize_enable = False
    task = task_for('KekkaiUtilize')
    calls = Mock()
    for name in ('goto_realm', 'check_utilize_add', 'check_max_lv', 'check_utilize_harvest',
                 'check_box_ap_or_exp', 'recive_guild_ap_or_assets'):
        setattr(task, name, getattr(calls, name))
    run(task)
    assert [item[0] for item in calls.mock_calls] == [
        'goto_realm', 'check_max_lv', 'check_utilize_harvest', 'check_box_ap_or_exp',
        'recive_guild_ap_or_assets',
    ]
    task.set_next_run.assert_called_once_with(task='KekkaiUtilize', success=True, finish=True)

    model.kekkai_activation.activation_config.exchange_before = True
    model.kekkai_activation.activation_config.exchange_max = True
    task = task_for('KekkaiActivation')
    calls = Mock()
    for name in ('goto_realm', 'check_max_lv', 'harvest_card', 'run_activation'):
        setattr(task, name, getattr(calls, name))
    task.appear = lambda rule, **_: rule == task.I_REALM_SHIN
    run(task)
    assert [item[0] for item in calls.mock_calls] == [
        'goto_realm', 'check_max_lv', 'harvest_card', 'run_activation', 'check_max_lv',
    ]

    task = task_for('RyouToppa')
    task.appear = lambda rule, **options: rule is task.I_SUCCESS_PENETRATION and options['threshold'] == .8
    task.plan_tomorrow_ryoutoppa = Mock()
    run(task)
    assert task._native_rule('I_REALM_RAID') is task._native_module.RealmRaidAssets.I_REALM_RAID
    task.plan_tomorrow_ryoutoppa.assert_called_once()

    task = task_for('AbyssShadows')
    task.goto_abyss_shadows = Mock()
    task.select_boss = Mock(return_value=False)
    task.goto_main = Mock()
    with patch('native_guild.datetime') as clock:
        clock.now.return_value = datetime(2026, 12, 4)
        run(task)
    task.select_boss.assert_called_once_with(task._native_module.AreaType.LEOPARD)
    task.goto_main.assert_called_once()
    task.set_next_run.assert_called_once_with(task='AbyssShadows', success=False, finish=False)

    route = model.abyss_shadows.abyss_shadows_route
    for timed, entry, order, first_area, visited, enemy_order in (
        (False, 'leopard', 'elite_general_boss', 'LEOPARD', ('LEOPARD', 'FOX', 'PEACOCK', 'DRAGON'),
         ('ELITE', 'GENERAL', 'BOSS')),
        (True, 'leopard', 'elite_general_boss', 'LEOPARD', ('LEOPARD', 'FOX', 'PEACOCK', 'DRAGON'),
         ('ELITE', 'GENERAL', 'BOSS')),
        (False, 'fox', 'boss_elite_general', 'FOX', ('FOX', 'PEACOCK', 'DRAGON', 'LEOPARD'),
         ('BOSS', 'ELITE', 'GENERAL')),
        (True, 'random', 'random', 'DRAGON', ('PEACOCK', 'DRAGON', 'LEOPARD', 'FOX'),
         ('GENERAL', 'BOSS', 'ELITE')),
    ):
        model.abyss_shadows.abyss_shadows_combat_time.CombatTime_enable = timed
        route.entry_area = entry
        route.challenge_order = order
        task = task_for('AbyssShadows')
        areas = task._native_module.AreaType
        enemies = task._native_module.EmemyType
        visited = [getattr(areas, area) for area in visited]
        task.goto_abyss_shadows = Mock()
        task.select_boss = Mock(return_value=True)
        task.check_current_area = Mock(side_effect=visited[:-1])
        task.goto_main = Mock()
        task.custom_next_run = Mock()
        actions = Mock()
        task.find_enemy = actions.find_enemy
        task.find_enemy.return_value = False
        task.change_area = actions.change_area
        with (patch('native_guild.datetime') as clock,
              patch('tasks.AbyssShadows.config.choice', return_value='dragon') as choose,
              patch('tasks.AbyssShadows.config.sample', return_value=['general', 'boss', 'elite']) as shuffle):
            clock.now.return_value = datetime(2026, 12, 4)
            run(task)
        assert choose.call_count == int(entry == 'random')
        assert shuffle.call_count == int(order == 'random')
        task.select_boss.assert_called_once_with(getattr(areas, first_area))
        fights = [call.find_enemy(enemies[kind]) for kind in enemy_order]
        expected = fights.copy()
        for area in visited[1:]:
            expected.extend([call.change_area(area), *fights])
        assert actions.mock_calls == expected
        task.goto_main.assert_called_once()
        task.custom_next_run.assert_called_once_with(
            task='AbyssShadows', time_delta=1, custom_time=model.abyss_shadows.abyss_shadows_time.custom_run_time_saturday)

    task = task_for('DemonRetreat')
    task._native_settings = Mock(return_value=(model.demon_retreat.switch_soul_config.model_dump(), 6))
    task.custom_next_run = Mock()
    run(task)
    assert task.custom_next_run.call_args.kwargs['time_delta'] == 6

    task = task_for('Dokan')
    task._native_settings = Mock(return_value=dict(skip_today=False, allow_start=False, cheer=False))
    scenes = task._native_module.DokanScene
    task.get_current_scene = Mock(side_effect=[
        (False, scenes.RYOU_DOKAN_SCENE_UNKNOWN),
        (True, scenes.RYOU_DOKAN_SCENE_FINDING_DOKAN),
        (True, scenes.RYOU_DOKAN_SCENE_FINDING_DOKAN),
    ])
    task.goto_dokan_scene = Mock()
    task.goto_main = Mock()
    task.update_remain_attack_count = Mock(return_value=1)
    task.next_run = Mock()
    config.save = Mock()
    run(task)
    task.goto_dokan_scene.assert_called_once()
    task.next_run.assert_called_once_with(skip_today=False, is_dokan_activated=False)

    climb = model.activity_shikigami.general_climb
    climb.enable_pass = True
    climb.enable_ap = True
    climb.run_order = 'ap_first'
    climb.pass_limit = 0
    climb.ap_limit = 0
    task = task_for('ActivityShikigami')
    task.appear = lambda rule, **_: rule == task.I_TO_BATTLE_MAIN
    task.ui_clicks = Mock()
    task.switch_soul = Mock()
    task.battle_state_reset = Mock()
    run(task)
    assert task.ui_clicks.call_count == 2 and task.battle_state_reset.call_count == 2
    task.set_next_run.assert_called_once_with(task='ActivityShikigami', success=True)

    task = task_for('ActivityShikigami')
    task._native_settings = lambda: dict(modes=[dict(mode='pass', limit=0, preset=False)],
                                         remaining_seconds=30, random_sleep=False)
    task.switch_soul = Mock()
    task.switch_next = Mock()
    task.click = Mock(return_value=False)

    def pass_scene(rule, **_):
        if rule is task.I_CHECK_BATTLE_MAIN:
            return task.click.call_count == 4
        return rule is task.I_UI_BACK_RED or rule is task.I_PASS_4 or rule is task.I_TO_BATTLE_MAIN

    task.appear = pass_scene
    run(task)
    click_rule = task.click.call_args.args[0]
    assert isinstance(click_rule, RuleClick)
    assert click_rule.roi_front == (794, 333, 62, 63)

    task = task_for('MetaDemon')
    model.meta_demon.meta_demon_config.meta_crafting_card = False
    model.meta_demon.meta_demon_config.auto_shared_boss = False
    task.enter = Mock()
    task.current_exhaustion = Mock(side_effect=[61, 101, 101])
    task.appear = lambda rule, **_: rule in (task.I_FIND_DEMON, task.I_BOSS_EMPTY)
    task.find_demon = Mock(return_value=True)
    run(task)
    task.find_demon.assert_called_once()
    task.set_next_run.assert_called_once_with(task='MetaDemon', success=True)

    task = task_for('FrogBoss')
    model.frog_boss.frog_boss_config.strategy_frog = task._native_module.Strategy.Oas
    task.enter_frog_boss = Mock()
    task.record_oas_history_page = Mock()
    task.detect = Mock()
    screenshots = iter(['result', 'box', 'rest', 'rest', 'rest'])
    task.screenshot = lambda: setattr(task, 'frame', next(screenshots))
    task.appear = lambda rule, **_: rule == task.I_FROG_CHECK or (
        rule == task.I_FROG_BOSS_REST and task.frame == 'rest'
    ) or (rule == task.I_BET_SUCCESS and task.frame == 'result')
    task.appear_then_click = Mock(side_effect=lambda rule, **_: rule == task.I_BET_SUCCESS_BOX)
    run(task)
    task.detect.assert_called_once()
    task.record_oas_history_page.assert_called_once()
    task.appear_then_click.assert_called_once_with(task.I_BET_SUCCESS_BOX, interval=1.0)
    task.set_next_run.assert_not_called()

finally:
    client.close()
'''


@unittest.skipUnless(os.environ.get('GANGAN_TEST_NATIVE'), 'requires a freshly built task worker')
class NativeTaskTests(unittest.TestCase):
    def test_priority_workflows_and_scrolls_transitions(self):
        self.run_workflows(PRIORITY_WORKFLOWS)

    def test_guild_activities(self):
        self.run_workflows(GUILD_AND_ACTIVITIES)

    def run_workflows(self, workflows):
        code = '''
import sys
from pathlib import Path
sys.path.insert(0, str(Path.cwd()))
sys.path.insert(0, sys.argv.pop(1))
''' + workflows
        env = dict(os.environ, GANGAN_NATIVE_MODE='rust', PYTHONUTF8='1', PYTHONIOENCODING='utf-8')
        result = subprocess.run(
            [sys.executable, '-c', code, str(ROOT / 'bridge'), os.environ['GANGAN_TEST_NATIVE']],
            cwd=ROOT / 'runtime/upstream', env=env, capture_output=True, text=True, encoding='utf-8', timeout=45,
        )
        self.assertEqual(result.returncode, 0, result.stdout[-5000:] + result.stderr[-5000:])
