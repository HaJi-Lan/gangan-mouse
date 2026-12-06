"""Exercise the desktop task policy with a temporary profile and no game input."""
from pathlib import Path
import os
import subprocess
import sys
import unittest


ROOT = Path(__file__).resolve().parents[1]


class TaskRecoveryTests(unittest.TestCase):
    def test_soul_overflow_cleanup_requires_manual_start(self):
        code = r'''
import json
import os
import sys
from contextlib import ExitStack
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest.mock import Mock, patch

root = Path.cwd()
upstream = root / 'runtime/upstream'
if not (upstream / 'script.py').is_file():
    upstream = root
os.chdir(upstream)
sys.path[:0] = [str(root / 'bridge'), str(upstream)]
from native_backend import NativeClient
from scrolls_cycle import install_config_models
from task_policy import install_runtime_policy, task_selection

install_config_models()
from module.config.config import ConfigModel
from tasks.GameUi.page import page_shikigami_records
from tasks.GotoMain import script_task as goto_main
from tasks.SoulsTidy import script_task as souls_tidy
import script

with ExitStack() as stack:
    native = None
    if sys.argv[1]:
        native = NativeClient(sys.argv[1])
        stack.callback(native.close)
    original_load = script.load_module
    loaded = []

    def load(name, path):
        task = Path(path).parent.name
        loaded.append(task)
        return {'GotoMain': goto_main, 'SoulsTidy': souls_tidy}.get(task) or original_load(name, path)

    stack.enter_context(patch.object(script, 'load_module', load))
    runtime_script = install_runtime_policy(native)
    from module.config.config import Config
    assert 'SoulsTidy' in task_selection()['Soul Zones']

    temp = stack.enter_context(TemporaryDirectory())
    profile = Path(temp) / 'fixture.json'
    data = ConfigModel().model_dump(mode='json')
    data['restart']['scheduler']['enable'] = False
    data['orochi']['scheduler']['enable'] = True
    data['souls_tidy'] = {'scheduler': {'enable': True},
                          'simple_tidy': {'enable_greed': True, 'enable_maneki': False}}
    profile.write_text(json.dumps(data), encoding='utf-8')
    stack.enter_context(patch.object(ConfigModel, 'read_json', side_effect=lambda _: json.loads(profile.read_text('utf-8'))))
    stack.enter_context(patch.object(ConfigModel, 'write_json', side_effect=lambda _, data: profile.write_text(
        json.dumps(data, default=str), encoding='utf-8')))

    runner = runtime_script('fixture')
    runner.device = SimpleNamespace(screenshot=Mock(), image=object(),
                                    stuck_record_clear=Mock(), click_record_clear=Mock(),
                                    app_is_running=Mock(return_value=True))
    assert runner.config.task_call('SoulsTidy') is False
    assert Config('fixture').souls_tidy.overflow_requested_at is None
    assert not runner.config.souls_tidy.simple_tidy.enable_maneki
    stack.enter_context(patch.object(souls_tidy.ScriptTask, 'check_costume'))
    stack.enter_context(patch.object(souls_tidy.ScriptTask, 'appear', return_value=True))
    dismiss = stack.enter_context(patch.object(souls_tidy.ScriptTask, 'appear_then_click', return_value=True))
    visit = stack.enter_context(patch.object(souls_tidy.ScriptTask, 'goto_page'))
    stack.enter_context(patch.object(souls_tidy.ScriptTask, 'goto_souls'))
    tidy = stack.enter_context(patch.object(souls_tidy.ScriptTask, 'greed_maneki'))
    stack.enter_context(patch.object(souls_tidy.ScriptTask, 'back_records'))
    assert runner.run('SoulsTidy')
    dismiss.assert_called_once_with(souls_tidy.ScriptTask.I_UI_CONFIRM_SAMLL)
    visit.assert_called_once_with(page_shikigami_records, skip_first_screenshot=False)
    tidy.assert_called_once_with()
    assert Config('fixture').souls_tidy.overflow_requested_at is None
    assert loaded == ['SoulsTidy']
'''
        executables = ['']
        if os.environ.get('GANGAN_TEST_NATIVE'):
            executables.append(os.environ['GANGAN_TEST_NATIVE'])
        for executable in executables:
            with self.subTest(backend='Rust' if executable else 'Python'):
                env = dict(os.environ, GANGAN_NATIVE_MODE='rust', PYTHONUTF8='1')
                result = subprocess.run([sys.executable, '-c', code, executable], cwd=ROOT, env=env,
                                        capture_output=True, text=True, encoding='utf-8', timeout=45)
                self.assertEqual(result.returncode, 0, result.stdout[-4000:] + result.stderr[-4000:])
