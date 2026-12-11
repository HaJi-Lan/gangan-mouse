"""Verify removed tasks stay out of the desktop catalog and configuration."""
from pathlib import Path
import os
import subprocess
import sys
import unittest


ROOT = Path(__file__).resolve().parents[1]


class TaskRecoveryTests(unittest.TestCase):
    def test_souls_tidy_is_not_selectable_or_configurable(self):
        code = r'''
import ast
import json
import os
import sys
from pathlib import Path

root = Path.cwd()
upstream = root / 'runtime/upstream'
if not (upstream / 'script.py').is_file():
    upstream = root
os.chdir(upstream)
sys.path[:0] = [str(root / 'bridge'), str(upstream)]

catalog = json.loads((root / 'assets/task-catalog.json').read_text('utf-8'))
assert all('SoulsTidy' not in tasks for tasks in catalog.values())
model = ast.parse((root / 'module/config/config_model.py').read_text('utf-8'))
config_model = next(node for node in model.body
                    if isinstance(node, ast.ClassDef) and node.name == 'ConfigModel')
assert all(not (isinstance(node, ast.AnnAssign)
                and isinstance(node.target, ast.Name)
                and node.target.id == 'souls_tidy') for node in config_model.body)
'''
        result = subprocess.run([sys.executable, '-c', code], cwd=ROOT,
                                env=dict(os.environ, PYTHONUTF8='1'),
                                capture_output=True, text=True, encoding='utf-8', timeout=45)
        self.assertEqual(result.returncode, 0, result.stdout[-4000:] + result.stderr[-4000:])
