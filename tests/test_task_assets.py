"""Check the image dependencies of the desktop tasks and shared navigation."""
import os
from pathlib import Path
import subprocess
import sys
import unittest


ROOT = Path(__file__).resolve().parents[1]


class TaskAssetsTests(unittest.TestCase):
    def test_retained_tasks_and_pages_have_their_image_files(self):
        code = r'''
import json
from pathlib import Path
import sys

import cv2
import numpy as np

from module.atom.image import RuleImage
from module.atom.list import RuleList
from tasks.GameUi.registry import PageRegistry
import script

catalog = json.loads(Path('assets/task-catalog.json').read_text('utf-8'))
commands = {command for group in catalog.values() for command in group}
commands.difference_update(('Script', 'GlobalGame'))
commands.update(('GotoMain', 'SoulsTidy'))
for command in sorted(commands):
    script.load_module('script_task', str(Path('tasks') / command / 'script_task.py'))
PageRegistry.load_all_pages()

assets = set()
for name, module in list(sys.modules.items()):
    if not name.startswith('tasks.') or not name.endswith('.assets'):
        continue
    for asset_class in vars(module).values():
        if not isinstance(asset_class, type) or asset_class.__module__ != name:
            continue
        for rule in vars(asset_class).values():
            if isinstance(rule, RuleImage):
                path = Path(rule.file)
                paths = [path]
                if rule.is_masked_template_match:
                    paths.append(path.with_stem(path.stem + '_mask'))
            elif isinstance(rule, RuleList) and rule.is_image:
                paths = [Path(rule.folder) / f'{item}.png' for item in rule.array]
            else:
                continue
            assets.update(paths)

invalid = []
for path in sorted(assets):
    if not path.is_file():
        invalid.append(f'Missing: {path}')
        continue
    data = np.fromfile(path, dtype=np.uint8)
    if not data.size or cv2.imdecode(data, cv2.IMREAD_UNCHANGED) is None:
        invalid.append(f'Unreadable: {path}')
assert not invalid, 'Invalid image assets:\n' + '\n'.join(invalid)
'''
        folders = [ROOT]
        runtime = ROOT / 'runtime/upstream'
        if (runtime / 'script.py').is_file():
            folders.append(runtime)
        for folder in folders:
            with self.subTest(folder=folder):
                result = subprocess.run([sys.executable, '-c', code], cwd=folder,
                                        env=dict(os.environ, PYTHONUTF8='1'),
                                        capture_output=True, text=True, encoding='utf-8', timeout=30)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
