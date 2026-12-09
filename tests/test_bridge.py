"""Real upstream configuration/protocol tests with an isolated runtime fixture."""
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import psutil

ROOT = Path(__file__).resolve().parents[1]
UPSTREAM = next(path for path in (ROOT, ROOT / 'runtime/upstream', ROOT / 'OAS')
                if (path / 'tasks/Exploration').is_dir())


class BridgeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix='oas-bridge-')
        cls.fixture = Path(cls.temp.name)
        # Copy only source and configuration, never account files or image archives.
        for folder in ['module', 'tasks', 'assets', 'deploy']:
            for path in (UPSTREAM / folder).rglob('*'):
                if path.is_file() and path.suffix in ('.py', '.json', '.yaml', '.txt'):
                    target = cls.fixture / path.relative_to(UPSTREAM)
                    target.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(path, target)
        (cls.fixture / 'config').mkdir()
        shutil.copy2(UPSTREAM / 'deploy/template', cls.fixture / 'deploy/template')
        template = UPSTREAM / 'config/template.json'
        if not template.is_file():
            template = ROOT / 'config/template.json'
        shutil.copy2(template, cls.fixture / 'config/template.json')
        shutil.copy2(template, cls.fixture / 'config/oas1.json')
        legacy_path = cls.fixture / 'config/legacy.json'
        legacy = json.loads(template.read_text('utf-8'))
        legacy['orochi']['scheduler'].update(enable=True, next_run='2099-01-01 00:00:00')
        for flag in ('limit_time_enable', 'limit_count_enable'):
            legacy['orochi']['orochi_config'].pop(flag, None)
        legacy['exploration']['scrolls']['scrolls_enable'] = True
        legacy_path.write_text(json.dumps(legacy), encoding='utf-8')
        (cls.fixture / 'script.py').write_text('''
import time
from module.logger import logger
def load_module(name, path):
    raise AssertionError('Fixture must not load actual game tasks')
class Script:
    def __init__(self, config_name):
        self.config_name = config_name
    @property
    def config(self):
        from module.config.config import Config
        return Config(self.config_name)
    @config.setter
    def config(self, config):
        self._config = config
    def run(self, command):
        assert self._config.task.command == command
        assert self._config.script.desktop.enable
        self._config.task_delay(command, success=True)
        logger.info('Fixture task started without any device access')
        if self.config_name == 'manual_once':
            return True
        while True:
            time.sleep(0.05)
''', encoding='utf-8')
        env = dict(os.environ, PYTHONIOENCODING='utf-8', PYTHONUTF8='1')
        cls.process = subprocess.Popen([sys.executable, '-u', str(ROOT / 'bridge/worker.py'), '--root', str(cls.fixture)],
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                      text=True, encoding='utf-8', env=env)
        cls.output = queue.Queue()
        cls.errors = []

        def stdout():
            for line in cls.process.stdout:
                cls.output.put(json.loads(line))

        def stderr():
            cls.errors.extend(cls.process.stderr)

        cls.readers = [threading.Thread(target=stdout, daemon=True), threading.Thread(target=stderr, daemon=True)]
        for reader in cls.readers:
            reader.start()
        first = cls.output.get(timeout=30)
        if first.get('event') != 'ready':
            cls.process.wait(timeout=15)
            raise AssertionError(first)

    @classmethod
    def tearDownClass(cls):
        try:
            if cls.process.poll() is None:
                cls.process.stdin.write('{"command":"shutdown"}\n')
                cls.process.stdin.flush()
                cls.process.wait(timeout=15)
        finally:
            if cls.process.poll() is None:
                cls.process.kill()
                cls.process.wait(timeout=5)
        cls.process.stdin.close()
        for reader in cls.readers:
            reader.join(timeout=5)
        cls.process.stdout.close()
        cls.process.stderr.close()
        cls.temp.cleanup()

    def request(self, command, **fields):
        self.process.stdin.write(json.dumps(dict(command=command, **fields)) + '\n')
        self.process.stdin.flush()
        while True:
            result = self.output.get(timeout=30)
            if result.get('event') == 'response':
                return result

    def test_hello_lists_upstream_tasks_and_combines_translations(self):
        result = self.request('hello')
        self.assertTrue(result['ok'])
        self.assertIn('oas1', result['data']['configs'])
        self.assertEqual(result['data']['menu']['Activity Task'], ['ActivityShikigami', 'MetaDemon', 'FrogBoss'])
        self.assertNotIn('Daily Task', result['data']['menu'])
        self.assertNotIn('Weekly Task', result['data']['menu'])
        self.assertEqual(set(result['data']['menu']['Guild']),
                         {'KekkaiUtilize', 'KekkaiActivation', 'RyouToppa', 'Dokan',
                          'AbyssShadows', 'DemonRetreat'})
        tasks = [task for category in result['data']['menu'].values() for task in category]
        for task in ('FindJade', 'FloatParade'):
            self.assertNotIn(task, tasks)
        self.assertIn('Exploration', tasks)
        self.assertIn('MemoryScrolls', tasks)
        self.assertIn('RealmRaid', result['data']['menu']['Liver Emperor Exclusive'])
        self.assertIn('HeroTest', result['data']['menu']['Liver Emperor Exclusive'])
        self.assertEqual(tasks.count('RealmRaid'), 1)
        self.assertNotEqual(result['data']['translations'].get('Script'), None)
        self.assertIn('desktop_enable_help', result['data']['translations'])
        self.assertEqual(result['data']['translations']['scrolls_threshold'], '突破卷数量大于等于 X 时才会挑战')
        self.assertIn('数量小于 X 时继续探索', result['data']['translations']['scrolls_threshold_help'])

    def test_all_menu_tasks_have_editable_schema(self):
        menu = self.request('hello')['data']['menu']
        for task in (task for tasks in menu.values() for task in tasks):
            with self.subTest(task=task):
                result = self.request('schema', config='oas1', task=task)
                self.assertTrue(result['ok'], result)
                self.assertTrue(result['data']['groups'])
                for removed in ('switch_soul', 'switch_soul_config', 'cycle_exploration_soul', 'cycle_raid_soul'):
                    self.assertNotIn(removed, result['data']['groups'])
                for group, fields in result['data']['groups'].items():
                    self.assertFalse({'buff_gold_50_click', 'buff_gold_100_click',
                                      'buff_exp_50_click', 'buff_exp_100_click'}
                                     & {field['name'] for field in fields})
                    if group == 'scheduler':
                        self.assertEqual({field['name'] for field in fields}, {'enable'})
                    if group in ('general_battle_config', 'cycle_exploration_battle', 'cycle_raid_battle'):
                        self.assertEqual([field['name'] for field in fields],
                                         ['lock_team_enable', 'random_click_swipt_enable'])
                if task == 'HeroTest':
                    self.assertEqual({field['name'] for field in result['data']['groups']['herotest']},
                                     {'layer', 'skill_mode', 'limit_time', 'limit_count',
                                      'limit_time_enable', 'limit_count_enable'})
                    self.assertEqual([field['name'] for field in result['data']['groups']['general_battle']],
                                     ['lock_team_enable', 'random_click_swipt_enable'])

    def test_standalone_exploration_and_scrolls_use_their_own_limits(self):
        exploration_limits = {'limit_time', 'minions_cnt', 'limit_time_enable', 'limit_count_enable'}
        for task in ('Exploration', 'MemoryScrolls'):
            data = self.request('schema', config='oas1', task=task)['data']['groups']
            limits = exploration_limits & {f['name'] for f in data['exploration_config']}
            if task == 'MemoryScrolls':
                self.assertFalse(limits)
                self.assertIn('scrolls_limit_minutes', {f['name'] for f in data['scrolls']})
            else:
                self.assertEqual(limits, exploration_limits)
                self.assertNotIn('scrolls', data)
        result = self.request('set', config='oas1', task='MemoryScrolls', group='scrolls',
                              argument='scrolls_limit_minutes', value=120)
        self.assertTrue(result['ok'], result)
        data = self.request('schema', config='oas1', task='MemoryScrolls')['data']['groups']
        self.assertEqual(next(f['value'] for f in data['scrolls'] if f['name']=='scrolls_limit_minutes'), 120)
        self.assertFalse(self.request('set', config='oas1', task='Exploration', group='scrolls',
                                     argument='scrolls_limit_minutes', value=0)['ok'])
        groups = self.request('schema', config='oas1', task='MemoryScrolls')['data']['groups']
        self.assertNotIn('invite_config', groups)
        self.assertIn('invite_config', self.request('schema', config='oas1', task='Exploration')['data']['groups'])

    def test_limits_save_independently_and_preserve_existing_values(self):
        def settings():
            result = self.request('schema', config='legacy', task='Orochi')
            self.assertTrue(result['ok'], result)
            return {field['name']: field['value'] for field in result['data']['groups']['orochi_config']}

        before = settings()
        self.assertIs(before['limit_time_enable'], True)
        self.assertIs(before['limit_count_enable'], True)
        for flag in ('limit_time_enable', 'limit_count_enable'):
            with self.subTest(flag=flag):
                result = self.request('set', config='legacy', task='Orochi', group='orochi_config',
                                      argument=flag, value=False)
                self.assertTrue(result['ok'], result)
                expected = dict(before)
                expected[flag] = False
                self.assertEqual(settings(), expected)
                result = self.request('set', config='legacy', task='Orochi', group='orochi_config',
                                      argument=flag, value=True)
                self.assertTrue(result['ok'], result)

    def test_enabled_task_list_reads_saved_switches_including_stopped_tasks(self):
        before = self.request('schema', config='oas1', task='Orochi')['data']['task_switches']['Orochi']
        try:
            result = self.request('set', config='oas1', task='Orochi', group='scheduler', argument='enable', value=True)
            self.assertTrue(result['ok'], result)
            self.assertTrue(result['data']['task_switches']['Orochi'])
            switches = self.request('schema', config='oas1', task='MemoryScrolls')['data']['task_switches']
            self.assertTrue(switches['Orochi'])
            self.assertIn('RealmRaid', switches)
            self.assertNotIn('FloatParade', switches)
            result = self.request('set', config='oas1', task='Orochi', group='scheduler', argument='enable', value=False)
            self.assertFalse(result['data']['task_switches']['Orochi'])
        finally:
            self.request('set', config='oas1', task='Orochi', group='scheduler', argument='enable', value=before)

    def test_fresh_clone_has_chinese_notes_without_generated_upstream_json(self):
        generated = self.fixture / 'module/config/i18n/zh-CN.json'
        content = generated.read_bytes() if generated.exists() else None
        if generated.exists():
            generated.unlink()
        try:
            result = self.request('hello')
            self.assertEqual(result['data']['translations']['Exploration'], '探索')
            self.assertTrue(result['data']['translations']['screenshot_interval_help'])
        finally:
            if content is not None:
                generated.write_bytes(content)

    def test_removed_tasks_cannot_be_loaded_or_reenabled(self):
        removed = ['DailyTrifles', 'AutoCheckinBigGod', 'WeeklyTrifles', 'FindJade', 'FloatParade',
                   'Quiz', 'KittyShop', 'DyeTrials', 'BudokaiTournament', 'CollectiveMissions',
                   'Hunt', 'GuildBanquet', 'OrochiMoans', 'GuildActivityMonitor']
        for task in removed:
            with self.subTest(task=task):
                self.assertFalse(self.request('schema', config='oas1', task=task)['ok'])
                self.assertFalse(self.request('set', config='oas1', task=task, group='scheduler', argument='enable', value=True)['ok'])

    def test_guild_task_switches_can_be_saved_and_reloaded(self):
        name = self.request('create', config='guild-config')['data']['selected']
        guild = self.request('hello')['data']['menu']['Guild']
        for task in guild:
            with self.subTest(task=task):
                result = self.request('set', config=name, task=task, group='scheduler',
                                      argument='enable', value=True)
                self.assertTrue(result['ok'], result)
                switches = self.request('schema', config=name, task=task)['data']['task_switches']
                self.assertTrue(switches[task])

    def test_abyss_route_settings_appear_and_persist(self):
        name = self.request('create', config='abyss-route')['data']['selected']
        path = self.fixture / 'config' / f'{name}.json'
        saved = json.loads(path.read_text(encoding='utf-8'))
        group = 'abyss_shadows_route'
        saved['abyss_shadows'].pop(group, None)
        path.write_text(json.dumps(saved), encoding='utf-8')

        def fields():
            groups = self.request('schema', config=name, task='AbyssShadows')['data']['groups']
            return {field['name']: field for field in groups[group]}

        current = fields()
        self.assertEqual(current['entry_area']['value'], 'leopard')
        self.assertEqual(current['entry_area']['enumEnum'], ['leopard', 'fox', 'peacock', 'dragon', 'random'])
        self.assertEqual(current['challenge_order']['value'], 'elite_general_boss')
        self.assertEqual(len(current['challenge_order']['enumEnum']), 7)
        self.assertIn('random', current['challenge_order']['enumEnum'])
        for argument, value in [('entry_area', 'random'), ('challenge_order', 'boss_general_elite')]:
            result = self.request('set', config=name, task='AbyssShadows', group=group,
                                  argument=argument, value=value)
            self.assertTrue(result['ok'], result)
            self.assertEqual(fields()[argument]['value'], value)
        result = self.request('set', config=name, task='AbyssShadows', group=group,
                              argument='challenge_order', value='invalid')
        self.assertFalse(result['ok'], result)
        saved = json.loads(path.read_text(encoding='utf-8'))
        self.assertEqual(saved['abyss_shadows'][group],
                         {'entry_area': 'random', 'challenge_order': 'boss_general_elite'})

    def test_unported_upstream_tasks_cannot_be_loaded_or_enabled(self):
        for task in ('FutureUpstreamTask', 'future_upstream_task'):
            self.assertFalse(self.request('schema', config='oas1', task=task)['ok'])
            self.assertFalse(self.request('set', config='oas1', task=task,
                                         group='scheduler', argument='enable', value=True)['ok'])

    def test_create_and_save_are_isolated_and_persisted(self):
        template_path = self.fixture / 'config/template.json'
        template_content = template_path.read_bytes()
        template = json.loads(template_content)
        template['restart']['scheduler'] = {'enable': True}
        template['exploration']['scheduler']['enable'] = True
        template['daily_trifles'] = {'scheduler': {'enable': True}}
        template_content_for_create = json.dumps(template).encode('utf-8')
        template_path.write_bytes(template_content_for_create)
        self.addCleanup(template_path.write_bytes, template_content)

        name = self.request('create', config='御魂-1')['data']['selected']
        self.assertEqual(name, '御魂-1')
        schema = self.request('schema', config=name, task='Script')
        self.assertTrue(schema['ok'], schema)
        self.assertTrue(schema['data']['desktop_enabled'])
        self.assertNotIn('Restart', schema['data']['task_switches'])
        self.assertFalse(any(schema['data']['task_switches'].values()))
        self.assertEqual(template_path.read_bytes(), template_content_for_create)
        saved = json.loads((self.fixture / f'config/{name}.json').read_text('utf-8'))
        self.assertNotIn('scheduler', saved['restart'])
        self.assertIs(saved['exploration']['scheduler']['enable'], False)
        self.assertEqual(saved['config_name'], name)
        self.assertNotIn('daily_trifles', saved)

        result = self.request('set', config=name, task='Script', group='desktop',
                              argument='game_path', value='C:/Games/Onmyoji')
        self.assertTrue(result['ok'], result)
        saved = json.loads((self.fixture / f'config/{name}.json').read_text('utf-8'))
        self.assertEqual(saved['script']['desktop']['game_path'], 'C:/Games/Onmyoji')

    def test_legacy_configuration_preserves_emulator_settings_and_task_state(self):
        name = 'legacy_desktop_test'
        path = self.fixture / f'config/{name}.json'
        path.write_text(json.dumps({
            'script': {
                'desktop': {'enable': False, 'window_target': 'previous target'},
                'device': {'screenshot_method': 'nemu_ipc', 'control_method': 'minitouch'},
                'optimization': {'close_emulator_wait_duration': '00:15:00', 'emulator_startup_lead_time': '00:03:00'},
                'error': {'notify_enable': True, 'notify_config': 'provider: null', 'screenshot_length': 2},
            },
            'guild_activity_monitor': {
                'scheduler': {'enable': True, 'next_run': '2023-01-01 00:00:00'},
            },
            'global_game': {
                'team_flow': {'enable': True, 'broker': 'example.invalid'},
                'emergency': {'home_client_clear': False},
            },
            'memory_scrolls': {'memory_scrolls_config': {'notification_95': True}},
            'restart': {
                'scheduler': {'enable': True},
                'harvest_config': {'enable': False, 'enable_mail': False, 'enable_sign': False},
                'login_character_config': {'character': '原角色'},
            },
            'hyakkiyakou': {
                'scheduler': {'enable': True, 'priority': 3},
                'debug_config': {'hya_screenshot_method': 'nemu_ipc', 'hya_control_method': 'minitouch'},
            },
        }), encoding='utf-8')
        self.addCleanup(path.unlink)

        schema = self.request('schema', config=name, task='Script')['data']
        self.assertFalse(schema['desktop_enabled'])
        self.assertEqual(schema['window_target'], 'previous target')
        self.assertTrue(schema['task_switches']['Hyakkiyakou'])
        self.assertNotIn('GuildActivityMonitor', schema['task_switches'])
        device = {field['name']: field['value'] for field in schema['groups']['device']}
        self.assertEqual(device['screenshot_method'], 'nemu_ipc')
        self.assertEqual(device['control_method'], 'minitouch')
        error_fields = {field['name'] for field in schema['groups']['error']}
        self.assertIn('screenshot_length', error_fields)
        self.assertTrue(error_fields.isdisjoint({'notify_enable', 'notify_config'}))
        schema = self.request('schema', config=name, task='GlobalGame')['data']
        self.assertNotIn('team_flow', schema['groups'])
        self.assertEqual({field['name']: field['value'] for field in schema['groups']['harvest_config']},
                         {'enable': False, 'enable_courtyard_affairs': True, 'enable_mail': False})
        self.assertEqual(schema['groups']['login_character_config'][0]['value'], '原角色')
        self.assertNotIn('Restart', schema['task_switches'])
        self.assertFalse(self.request('start', config=name, task='Restart')['ok'])
        copied = self.request('copy', config=name, new_name='legacy_desktop_copy')
        self.assertTrue(copied['ok'], copied)
        copied_path = self.fixture / 'config/legacy_desktop_copy.json'
        self.addCleanup(copied_path.unlink)
        copied_data = json.loads(copied_path.read_text('utf-8'))
        self.assertEqual(copied_data['global_game'], {'emergency': {'home_client_clear': False}})
        self.assertEqual(copied_data['script']['error'], {'screenshot_length': 2})
        self.assertEqual(copied_data['memory_scrolls']['memory_scrolls_config'], {})
        self.assertNotIn('scheduler', copied_data['restart'])
        self.assertEqual(copied_data['restart']['harvest_config'], {'enable': False, 'enable_mail': False})
        result = self.request('set', config=name, task='GlobalGame',
                              group='harvest_config', argument='enable_mail', value=True)
        self.assertTrue(result['ok'], result)
        for task, group, field, value in (
            ('Hyakkiyakou', 'debug_config', 'hya_control_method', 'minitouch'),
        ):
            schema = self.request('schema', config=name, task=task)['data']
            fields = schema['groups'][group]
            self.assertNotIn(field, [entry['name'] for entry in fields])
            self.assertFalse(self.request('set', config=name, task=task, group=group, argument=field, value=value)['ok'])

        result = self.request('set', config=name, task='Script', group='desktop',
                              argument='game_path', value='C:/Games/Onmyoji')
        self.assertTrue(result['ok'], result)
        saved = json.loads(path.read_text('utf-8'))
        self.assertFalse(saved['script']['desktop']['enable'])
        self.assertEqual(saved['script']['desktop']['window_target'], 'previous target')
        self.assertEqual(saved['script']['device']['screenshot_method'], 'nemu_ipc')
        self.assertEqual(saved['script']['device']['control_method'], 'minitouch')
        switched = self.request('set', config=name, task='Script', group='desktop', argument='enable', value=True)
        self.assertTrue(switched['ok'], switched)
        self.assertTrue(switched['data']['desktop_enabled'])
        self.assertNotIn('device', switched['data']['groups'])
        optimization = saved['script']['optimization']
        self.assertEqual(optimization['close_client_wait_duration'], '00:15:00')
        self.assertEqual(optimization['client_startup_lead_time'], '00:03:00')
        self.assertNotIn('guild_activity_monitor', saved)
        self.assertNotIn('team_flow', saved['global_game'])
        self.assertFalse(saved['global_game']['emergency']['home_client_clear'])
        self.assertEqual(saved['script']['error']['screenshot_length'], 2)
        self.assertNotIn('notify_enable', saved['script']['error'])
        self.assertNotIn('notify_config', saved['script']['error'])
        self.assertNotIn('notification_95', saved['memory_scrolls']['memory_scrolls_config'])
        self.assertTrue(saved['restart']['harvest_config']['enable_mail'])
        self.assertEqual(saved['restart']['login_character_config']['character'], '原角色')
        hya = saved['hyakkiyakou']
        self.assertEqual(hya['scheduler'], {'enable': True})
        self.assertNotIn('hya_screenshot_method', hya['debug_config'])
        self.assertNotIn('hya_control_method', hya['debug_config'])

    def test_collection_shares_exploration_and_raid_settings(self):
        name = self.request('create', config='validation-config')['data']['selected']
        groups = self.request('schema', config=name, task='MemoryScrolls')['data']['groups']
        self.assertNotIn('memory_scrolls_config', groups)
        self.assertNotIn('memory_scrolls_finish', groups)
        self.assertIn('raid_config', groups)
        self.assertIn('exploration_config', groups)
        self.assertNotIn('scrolls_cd', [f['name'] for f in groups['scrolls']])
        self.assertIn('scrolls_transition_delay_enable', [f['name'] for f in groups['scrolls']])
        for group, argument, value in [('scrolls', 'scrolls_threshold', 15),
                                       ('scrolls', 'scrolls_transition_delay_enable', True),
                                       ('raid_config', 'number_attack', 9)]:
            result = self.request('set', config=name, task='MemoryScrolls', group=group, argument=argument, value=value)
            self.assertTrue(result['ok'], result)
        for task, group, argument, expected in [('MemoryScrolls', 'scrolls', 'scrolls_threshold', 15),
                                                ('RealmRaid', 'raid_config', 'number_attack', 9)]:
            fields = self.request('schema', config=name, task=task)['data']['groups'][group]
            self.assertEqual(next(f['value'] for f in fields if f['name'] == argument), expected)
        saved = json.loads((self.fixture / f'config/{name}.json').read_text('utf-8'))
        self.assertEqual(saved['realm_raid']['raid_config']['number_attack'], 9)
        result = self.request('set', config=name, task='RealmRaid', group='raid_config', argument='number_attack', value=7)
        self.assertTrue(result['ok'], result)
        fields = self.request('schema', config=name, task='MemoryScrolls')['data']['groups']['raid_config']
        self.assertEqual(next(f['value'] for f in fields if f['name'] == 'number_attack'), 7)
        self.assertTrue(saved['exploration']['scrolls']['scrolls_transition_delay_enable'])
        self.assertFalse(self.request('set', config=name, task='MemoryScrolls', group='scrolls', argument='scrolls_threshold', value=31)['ok'])
        self.assertFalse(self.request('set', config=name, task='Exploration', group='scrolls', argument='scrolls_cd', value='00 00:30:00')['ok'])

    def test_path_traversal_is_rejected(self):
        result = self.request('schema', config='../outside', task='Script')
        self.assertFalse(result['ok'])

    def test_failed_save_preserves_request_id(self):
        result = self.request('set', id='save-test', config='oas1', task='Exploration',
                              group='scrolls', argument='scrolls_threshold', value=31)
        self.assertFalse(result['ok'])
        self.assertEqual(result['id'], 'save-test')

    def test_delete_without_backup_stops_its_task(self):
        name = self.request('create', config='delete-config')['data']['selected']
        source = self.fixture / f'config/{name}.json'
        started = self.request('start', config=name, task='Orochi')
        self.assertTrue(started['ok'], started)
        pid = started['data']['pid']
        self.assertFalse(self.request('rename', config=name, new_name='running-rename')['ok'])
        result = self.request('delete', config=name)
        self.assertTrue(result['ok'], result)
        self.assertFalse(source.exists())
        self.assertFalse(psutil.pid_exists(pid))
        self.assertNotIn(name, result['data']['configs'])
        self.assertNotIn('backup', result['data'])
        self.assertFalse((self.fixture / 'config/backup/deleted').exists())
        self.assertTrue((self.fixture / 'config/oas1.json').exists())

    def test_delete_rejects_missing_and_traversal(self):
        for name in ['does_not_exist', '../outside', 'template', 'TEMPLATE']:
            with self.subTest(name=name):
                self.assertFalse(self.request('delete', config=name)['ok'])
        self.assertTrue((self.fixture / 'config/template.json').exists())

    def test_copy_uses_saved_settings_and_starts_idle(self):
        source = 'source-config'
        duplicate = '源配置-副本'
        self.assertTrue(self.request('create', config=source)['ok'])
        path = self.fixture / f'config/{source}.json'
        settings = json.loads(path.read_text('utf-8'))
        settings['realm_raid']['scheduler']['enable'] = True
        settings['script']['desktop']['window_target'] = '123:456:789'
        settings['running_task'] = 'RealmRaid'
        path.write_text(json.dumps(settings), encoding='utf-8')
        original = path.read_bytes()
        for invalid in ('oas1', 'SOURCE-CONFIG', 'template', '../escape'):
            self.assertFalse(self.request('copy', config=source, new_name=invalid)['ok'])
        self.assertFalse(self.request('copy', config='template', new_name=duplicate)['ok'])
        self.assertFalse(self.request('copy', config='missing', new_name=duplicate)['ok'])

        copied = self.request('copy', config=source, new_name=duplicate)
        self.assertTrue(copied['ok'], copied)
        self.assertEqual(copied['data']['selected'], duplicate)
        self.assertIn(source, copied['data']['configs'])
        self.assertIn(duplicate, copied['data']['configs'])
        self.assertEqual(path.read_bytes(), original)
        saved = json.loads((self.fixture / f'config/{duplicate}.json').read_text('utf-8'))
        settings['script']['desktop']['window_target'] = ''
        self.assertEqual(saved, dict(settings, config_name=duplicate, running_task=''))
        self.assertFalse(self.request('copy', config=source, new_name=duplicate)['ok'])

    def test_rename_keeps_saved_settings_and_rejects_collisions(self):
        name = self.request('create', config='账号一')['data']['selected']
        self.assertTrue(self.request('set', config=name, task='RealmRaid', group='scheduler',
                                     argument='enable', value=True)['ok'])
        source = self.fixture / f'config/{name}.json'
        saved = source.read_bytes()
        for invalid in ('oas1', 'OAS1', 'template', '../escape', 'CON'):
            self.assertFalse(self.request('rename', config=name, new_name=invalid)['ok'])
            self.assertFalse(self.request('create', config=invalid)['ok'])
        renamed = self.request('rename', config=name, new_name='账号二')
        self.assertTrue(renamed['ok'], renamed)
        self.assertEqual(renamed['data']['selected'], '账号二')
        self.assertFalse(source.exists())
        self.assertNotIn(name, renamed['data']['configs'])
        self.assertEqual((self.fixture / 'config/账号二.json').read_bytes(), saved)
        schema = self.request('schema', config='账号二', task='Script')
        self.assertTrue(schema['data']['task_switches']['RealmRaid'])

    @unittest.skipUnless(sys.platform == 'win32', 'requires Win32 windows')
    def test_desktop_window_switch_restarts_task_and_rejects_stale_target(self):
        names = [self.request('create', config=name)['data']['selected']
                 for name in ('window-1', 'window-2')]
        first_name, other_name = names
        for name in names:
            self.addCleanup(self.request, 'delete', config=name)
            enabled = self.request('schema', config=name, task='Script')
            self.assertTrue(enabled['ok'], enabled)
            self.assertTrue(enabled['data']['desktop_enabled'])

        # SetWindowPos sends messages to the owner thread, so give the test windows a message loop.
        code = '''
import ctypes
import json
from ctypes import wintypes
from win32con import WM_SIZE, WM_TIMER, WS_POPUP, WS_VISIBLE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER
from win32gui import CreateWindow, DefWindowProc, PumpMessages, RegisterClass, SetWindowPos, WNDCLASS

user32 = ctypes.windll.user32
user32.SetTimer.argtypes = (wintypes.HWND, ctypes.c_size_t, wintypes.UINT, ctypes.c_void_p)
user32.KillTimer.argtypes = (wintypes.HWND, ctypes.c_size_t)
first_resize = True

def window_proc(hwnd, message, wparam, lparam):
    global first_resize
    if first_resize and message == WM_SIZE and lparam == (1280 | (720 << 16)):
        first_resize = False
        user32.SetTimer(hwnd, 1, 50, None)
    if message == WM_TIMER and wparam == 1:
        user32.KillTimer(hwnd, 1)
        SetWindowPos(hwnd, 0, 0, 0, 1278, 720, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER)
        return 0
    return DefWindowProc(hwnd, message, wparam, lparam)

window_class = WNDCLASS()
window_class.lpszClassName = 'GanganMouseDelayedResizeTest'
window_class.lpfnWndProc = window_proc
RegisterClass(window_class)

def window(x, width, owner=0, class_name='Static'):
    return CreateWindow(class_name, '阴阳师-网易游戏', WS_POPUP | WS_VISIBLE,
                        x, -20000, width, width, owner, 0, 0, None)
first = window(-20000, 100, class_name=window_class.lpszClassName)
second = window(-19900, 100)
third = window(-19800, 100)
print(json.dumps([first, second, third, window(-20000, 30, first)]), flush=True)
PumpMessages()
'''
        with subprocess.Popen([sys.executable, '-c', code], stdout=subprocess.PIPE, text=True) as client:
            try:
                first_hwnd, second_hwnd, third_hwnd, popup = json.loads(client.stdout.readline())
                self.check_desktop_window_switch(first_name, other_name, first_hwnd, second_hwnd, third_hwnd, popup)
            finally:
                client.terminate()

    def check_desktop_window_switch(self, first_name, other_name, first_hwnd, second_hwnd, third_hwnd, popup):
        import ctypes
        from win32con import SW_MINIMIZE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER
        from win32gui import GetClientRect, IsWindow, SetWindowPos, ShowWindow

        def size(hwnd):
            user32 = ctypes.windll.user32
            user32.SetThreadDpiAwarenessContext.restype = ctypes.c_void_p
            previous = user32.SetThreadDpiAwarenessContext(ctypes.c_void_p(-4))
            try:
                left, top, right, bottom = GetClientRect(hwnd)
                return right - left, bottom - top
            finally:
                if previous:
                    user32.SetThreadDpiAwarenessContext(ctypes.c_void_p(previous))

        result = self.request('desktop_windows', config=first_name)
        self.assertTrue(result['ok'], result)
        windows = {row['hwnd']: row['target'] for row in result['data']['windows']}
        self.assertNotIn(popup, windows)
        self.assertIn(third_hwnd, windows)
        first, second = windows[first_hwnd], windows[second_hwnd]
        first_original = size(first_hwnd)
        second_original = size(second_hwnd)
        self.assertNotEqual(first_original, (1280, 720))
        selected = self.request('select_desktop_window', config=first_name, target=first)
        self.assertTrue(selected['ok'], selected)
        self.assertTrue(selected['data']['size_ready'])
        # The first window can settle at 1278x720 after SetWindowPos has returned.
        time.sleep(0.15)
        self.assertEqual(size(first_hwnd), (1280, 720))
        self.assertEqual(size(second_hwnd), second_original)
        candidates = self.request('desktop_windows', config=other_name)['data']['windows']
        self.assertEqual(next(window for window in candidates if window['target'] == first)['bound_to'], first_name)
        duplicate = self.request('select_desktop_window', config=other_name, target=first)
        self.assertFalse(duplicate['ok'], duplicate)
        self.assertIn(first_name, duplicate['error'])
        preview = self.request('preview', config=other_name, mode='candidate', target=second)
        self.assertTrue(preview['ok'], preview)
        self.assertEqual(preview['data']['hwnd'], second_hwnd)
        self.assertEqual(size(second_hwnd), second_original)
        self.assertEqual(self.request('schema', config=other_name, task='Script')['data']['window_target'], '')
        different = self.request('select_desktop_window', config=other_name, target=windows[third_hwnd])
        self.assertTrue(different['ok'], different)
        self.assertTrue(self.request('select_desktop_window', config=other_name, target='')['ok'])
        preview = self.request('preview', config=first_name, mode='idle')
        self.assertTrue(preview['ok'], preview)
        self.assertEqual(preview['data']['hwnd'], first_hwnd)
        self.assertTrue(self.request('preview', mode='off')['ok'])
        started = self.request('start', config=first_name, task='Orochi')
        self.assertTrue(started['ok'], started)
        self.assertFalse(self.request('mouse_sync_begin', config=first_name, targets=[first, second])['ok'])
        self.assertFalse(self.request('mouse_sync_begin', all_windows=True)['ok'])
        self.assertFalse(self.request('select_desktop_window', config=other_name, target=first)['ok'])
        reselected = self.request('select_desktop_window', config=first_name, target=first)
        self.assertTrue(reselected['ok'], reselected)
        self.assertTrue(reselected['data']['size_ready'])
        self.assertEqual(reselected['data']['window_target'], first)

        switched = self.request('select_desktop_window', config=first_name, target=second)
        self.assertTrue(switched['ok'], switched)
        self.assertNotIn('restarted', switched['data'])
        self.assertTrue(switched['data']['size_ready'])
        self.assertEqual(size(second_hwnd), (1280, 720))
        self.assertFalse(psutil.pid_exists(started['data']['pid']))
        task_processes = [child for child in psutil.Process(self.process.pid).children()
                          if f'--profile={first_name}' in child.cmdline()]
        self.assertEqual(len(task_processes), 0)
        self.assertTrue(IsWindow(first_hwnd) and IsWindow(second_hwnd))
        schema = self.request('schema', config=first_name, task='Script')['data']
        self.assertEqual(schema['window_target'], second)
        self.assertEqual(next(f['value'] for f in schema['groups']['desktop'] if f['name'] == 'profile_dir'), '')

        self.assertTrue(self.request('stop', config=first_name)['ok'])
        preview = self.request('preview', config=first_name, mode='idle')
        self.assertTrue(preview['ok'], preview)
        self.assertEqual(preview['data']['hwnd'], second_hwnd)
        self.assertTrue(self.request('preview', mode='off')['ok'])
        invalid = self.request('mouse_sync_begin', config=first_name, targets=[first, second],
                               primary=windows[third_hwnd])
        self.assertFalse(invalid['ok'], invalid)
        self.assertIn('主窗口', invalid['error'])
        SetWindowPos(first_hwnd, 0, 0, 0, 100, 100, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER)
        first_before_sync = size(first_hwnd)
        self.assertNotEqual(first_before_sync, (1280, 720))
        sync = self.request('mouse_sync_begin', targets=[first, second], primary=first)
        self.assertTrue(sync['ok'], sync)
        self.assertEqual(sync['data']['primary'], first)
        self.addCleanup(self.request, 'mouse_sync_end')
        self.assertFalse(self.request('start', config=first_name, task='Orochi')['ok'])
        self.assertFalse(self.request('start', config=other_name, task='Orochi')['ok'])
        self.assertFalse(self.request('select_desktop_window', config=first_name, target=first)['ok'])
        self.assertEqual(size(first_hwnd), first_before_sync)
        stopped = self.request('mouse_sync_end')
        self.assertTrue(stopped['ok'], stopped)
        self.assertEqual(size(first_hwnd), first_before_sync)
        self.assertEqual(size(second_hwnd), (1280, 720))

        third = windows[third_hwnd]
        sync_all = self.request('mouse_sync_begin', all_windows=True, primary=first)
        self.assertTrue(sync_all['ok'], sync_all)
        self.assertTrue(sync_all['data']['all_windows'])
        self.assertLessEqual({first, second, third}, set(sync_all['data']['targets']))
        self.assertEqual(sync_all['data']['primary'], first)
        self.assertTrue(self.request('mouse_sync_end')['ok'])
        ShowWindow(third_hwnd, SW_MINIMIZE)
        try:
            invalid = self.request('mouse_sync_begin', all_windows=True, primary=third)
            self.assertFalse(invalid['ok'], invalid)
            self.assertIn('主窗口', invalid['error'])
            sync_all = self.request('mouse_sync_begin', all_windows=True)
            self.assertTrue(sync_all['ok'], sync_all)
            self.assertLessEqual({first, second}, set(sync_all['data']['targets']))
            self.assertNotIn(third, sync_all['data']['targets'])
            self.assertIsNone(sync_all['data']['primary'])
            self.assertTrue(self.request('mouse_sync_end')['ok'])
        finally:
            ShowWindow(third_hwnd, SW_SHOWNOACTIVATE)

        arrangement = self.request('window_arrangement')
        self.assertTrue(arrangement['ok'], arrangement)
        rows = {window['target']: window for window in arrangement['data']['windows']}
        self.assertEqual(rows[second]['bound_to'], first_name)
        self.assertNotIn(popup, {window['hwnd'] for window in rows.values()})
        screen = arrangement['data']['monitors'][0]
        x, y, right, bottom = screen['work']
        cell_width = (right - x) // 3
        cell_height = min(bottom - y, (cell_width * 9 + 15) // 16)
        placement = dict(target=first, cell=[x, y, cell_width, cell_height])
        duplicate = self.request('arrange_windows', device=screen['device'], positions=[placement, placement])
        self.assertFalse(duplicate['ok'], duplicate)
        third = windows[third_hwnd]
        next_placement = dict(target=third, cell=[x + cell_width, y, cell_width, cell_height])
        applied = self.request('arrange_windows', device=screen['device'], positions=[placement, next_placement])
        self.assertTrue(applied['ok'], applied)
        self.assertEqual(applied['data']['errors'], [])
        self.assertEqual(applied['data']['moved'], 2)
        updated = {window['target']: window for window in applied['data']['windows']}
        self.assertEqual(updated[first]['rect'][:2], [x, y])
        self.assertEqual(updated[third]['rect'][:2], [x + cell_width, y])
        self.assertEqual(updated[second]['rect'], rows[second]['rect'])
        expected_width = min(cell_width, cell_height * 16 // 9)
        expected_size = (expected_width, (expected_width * 9 + 8) // 16)
        self.assertEqual(size(first_hwnd), expected_size)
        self.assertEqual(size(third_hwnd), expected_size)
        self.assertTrue(self.request('start', config=other_name, task='Orochi')['ok'])
        self.assertTrue(self.request('stop', config=other_name)['ok'])
        started = self.request('start', config=first_name, task='Orochi')
        self.assertTrue(started['ok'], started)
        duplicate = self.request('close_windows', targets=[second, second])
        self.assertFalse(duplicate['ok'], duplicate)
        self.assertTrue(psutil.pid_exists(started['data']['pid']))
        self.assertTrue(IsWindow(second_hwnd))
        ShowWindow(third_hwnd, SW_MINIMIZE)
        closed = self.request('close_windows', targets=[second, third, '0:0:0'])
        self.assertTrue(closed['ok'], closed)
        self.assertCountEqual(closed['data']['closed'], [second, third])
        self.assertEqual(len(closed['data']['errors']), 1)
        remaining = {window['target'] for window in closed['data']['windows']}
        self.assertIn(first, remaining)
        self.assertTrue(remaining.isdisjoint([second, third]))
        self.assertFalse(psutil.pid_exists(started['data']['pid']))
        self.assertFalse(IsWindow(second_hwnd))
        self.assertFalse(IsWindow(third_hwnd))
        self.assertFalse(self.request('preview', config=first_name, mode='candidate', target=second)['ok'])
        self.assertFalse(self.request('start', config=first_name, task='Orochi')['ok'])
        self.assertFalse(self.request('select_desktop_window', config=first_name, target=second)['ok'])
        self.assertTrue(IsWindow(first_hwnd))

    def test_y_delete_all_profiles_keeps_template_and_awaits_explicit_create(self):
        template = self.fixture / 'config/template.json'
        content = template.read_bytes()
        names = self.request('hello')['data']['configs']
        self.assertNotIn('template', names)
        for name in names:
            self.assertTrue(self.request('delete', config=name)['ok'])
        self.assertEqual(self.request('hello')['data']['configs'], [])
        self.assertEqual(list((self.fixture / 'config').glob('*.json')), [template])
        self.assertFalse(self.request('schema', config='oas1', task='Script')['ok'])
        self.assertEqual(self.request('hello')['data']['configs'], [])
        self.assertFalse(self.request('create')['ok'])
        self.assertTrue(self.request('create', config='my-script')['ok'])
        schema = self.request('schema', config='my-script', task='Script')
        self.assertTrue(schema['ok'], schema)
        self.assertNotIn('Restart', schema['data']['task_switches'])
        self.assertFalse(any(schema['data']['task_switches'].values()))
        saved = json.loads((self.fixture / 'config/my-script.json').read_text('utf-8'))
        self.assertNotIn('scheduler', saved['restart'])
        self.assertEqual(template.read_bytes(), content)

    def test_bad_request_does_not_crash_worker(self):
        self.assertFalse(self.request('unknown')['ok'])
        self.assertTrue(self.request('hello')['ok'])

    def test_stopping_idle_config_is_safe(self):
        self.assertTrue(self.request('stop', config='oas1')['ok'])

    def test_legacy_schedule_is_removed_on_startup_and_config_writes(self):
        path = self.fixture / 'config/legacy.json'

        def check_profile(name, favorite=True):
            data = json.loads((self.fixture / 'config' / f'{name}.json').read_text('utf-8'))
            self.assertEqual(data['orochi']['scheduler'], {'enable': favorite})
            self.assertNotIn('tasks_config_reset', data['restart'])
            for task in data.values():
                if isinstance(task, dict) and 'scheduler' in task:
                    self.assertEqual(set(task['scheduler']), {'enable'})
            return data

        data = check_profile('legacy')
        self.assertTrue(data['exploration']['scrolls']['scrolls_enable'])
        self.assertTrue(self.request('set', config='legacy', task='Orochi',
                                     group='scheduler', argument='enable', value=False)['ok'])
        data = check_profile('legacy', favorite=False)
        self.assertTrue(data['exploration']['scrolls']['scrolls_enable'])
        data['orochi']['scheduler']['next_run'] = '2099-01-01 00:00:00'
        path.write_text(json.dumps(data), encoding='utf-8')
        self.assertTrue(self.request('copy', config='legacy', new_name='legacy_copy')['ok'])
        self.assertTrue(check_profile('legacy_copy', favorite=False)['exploration']['scrolls']['scrolls_enable'])
        self.assertTrue(self.request('create', config='legacy_new')['ok'])
        check_profile('legacy_new', favorite=False)
        self.assertTrue(self.request('set', config='legacy', task='Orochi',
                                     group='scheduler', argument='enable', value=True)['ok'])
        check_profile('legacy')

    def test_manual_task_runs_twice_even_with_a_future_legacy_schedule(self):
        self.assertTrue(self.request('create', config='manual_once')['ok'])
        path = self.fixture / 'config/manual_once.json'
        profile = json.loads(path.read_text('utf-8'))
        profile['orochi']['scheduler']['next_run'] = '2099-01-01 00:00:00'
        path.write_text(json.dumps(profile), encoding='utf-8')
        before = path.read_bytes()
        for _ in range(2):
            started = self.request('start', config='manual_once', task='Orochi')
            self.assertTrue(started['ok'], started)
            while True:
                event = self.output.get(timeout=15)
                if event.get('event') == 'state' and event['config'] == 'manual_once' and event['state'] == 0:
                    break
            self.assertFalse(psutil.pid_exists(started['data']['pid']))
            self.assertEqual(path.read_bytes(), before)

    def test_task_start_duplicate_rejection_and_stop_cleanup(self):
        result = self.request('start', config='oas1', task='Orochi')
        self.assertTrue(result['ok'], result)
        pid = result['data']['pid']
        self.assertTrue(psutil.pid_exists(pid))
        deadline = time.monotonic() + 15
        logged = False
        seen = []
        while time.monotonic() < deadline:
            try:
                event = self.output.get(timeout=15)
            except queue.Empty:
                self.fail('Task log timeout. Events: ' + repr(seen) + '\nSTDERR:\n' + ''.join(self.errors[-80:]))
            seen.append(event)
            if event.get('event') == 'log' and 'Fixture task started' in event.get('text', ''):
                logged = True
                break
        self.assertTrue(logged, 'Task did not produce its expected log event')
        self.assertFalse(self.request('start', config='oas1', task='Orochi')['ok'])
        self.assertTrue(self.request('stop', config='oas1')['ok'])
        self.assertFalse(psutil.pid_exists(pid))

    def test_z_shutdown_reaps_active_task(self):
        name = self.request('create', config='shutdown-test')['data']['selected']
        result = self.request('start', config=name, task='Orochi')
        self.assertTrue(result['ok'], result)
        pid = result['data']['pid']
        self.assertTrue(self.request('shutdown')['ok'])
        self.process.wait(timeout=10)
        self.assertFalse(psutil.pid_exists(pid))


if __name__ == '__main__':
    unittest.main()
