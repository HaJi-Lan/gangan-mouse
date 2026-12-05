"""Run with GANGAN_TEST_NATIVE pointing to a freshly built executable."""
import os
from pathlib import Path
import sys
import json
import tempfile
import subprocess
import threading
import queue
import unittest

import cv2
import numpy as np

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'bridge'))
from native_backend import NativeClient


@unittest.skipUnless(os.environ.get('GANGAN_TEST_NATIVE'), 'requires a freshly built native worker')
class NativeBackendTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.client = NativeClient(os.environ['GANGAN_TEST_NATIVE'])

    @classmethod
    def tearDownClass(cls):
        cls.client.close()

    def compare(self, source, template):
        score, location = self.client.match(source, template)
        _, reference, _, expected = cv2.minMaxLoc(cv2.matchTemplate(source, template, cv2.TM_CCOEFF_NORMED))
        self.assertAlmostEqual(score, reference, delta=0.0001)
        self.assertEqual(location, expected)

    def test_random_frames_match_opencv_with_and_without_exact_target(self):
        rng = np.random.default_rng(32)
        for _ in range(12):
            source = rng.integers(0, 256, (23, 31, 3), dtype=np.uint8)
            self.compare(source, source[7:15, 11:20])
            self.compare(source, rng.integers(0, 256, (8, 9, 3), dtype=np.uint8))

    def test_existing_game_frames_match_at_the_same_coordinates(self):
        frames = list((ROOT / 'tests/fixtures').rglob('*.png'))
        self.assertGreater(len(frames), 3)
        for path in frames:
            with self.subTest(frame=path.name):
                frame = cv2.imread(str(path))
                h, w = frame.shape[:2]
                source = frame[max(0,h//2-16):h//2+16, max(0,w//2-22):w//2+22]
                template = source[3:-3, 4:-4]
                if np.std(template, axis=(0,1)).max() > 0:
                    self.compare(source, template)

    def test_protocol_recovers_after_invalid_handle_and_invalid_frame(self):
        with self.assertRaisesRegex(RuntimeError, 'invalid window handle'):
            self.client.request('capture', hwnd=0, width=20, height=10, client=True)
        with self.assertRaises(RuntimeError):
            self.client.request('match', width=20, height=10, template_width=2, template_height=2)
        self.assertEqual(self.client.request('ping')[0]['protocol'], 1)

    def test_profile_replacement_preserves_previous_data_on_invalid_write(self):
        if 'config_file' not in self.client.features:
            self.skipTest('requires the native profile file backend')
        with tempfile.TemporaryDirectory(prefix='gangan profile ') as directory:
            profile = dict(directory=directory, name='oas1')
            self.assertEqual(self.client.request('config_read', **profile)[1], b'{}')
            original = '{"中文": "初始值"}'.encode()
            self.client.request('config_write', payload=original, **profile)
            with self.assertRaises(RuntimeError):
                self.client.request('config_write', payload=b'{', **profile)
            self.assertEqual(self.client.request('config_read', **profile)[1], original)
            replacement = '{"中文": "新值"}'.encode()
            self.client.request('config_write', payload=replacement, **profile)
            self.assertEqual((Path(directory) / 'oas1.json').read_bytes(), replacement)
            self.assertEqual([path.name for path in Path(directory).iterdir()], ['oas1.json'])
            with self.assertRaisesRegex(RuntimeError, 'invalid profile name'):
                self.client.request('config_read', directory=directory, name='../oas1')

    def test_window_capture_matches_python_gdi(self):
        import win32gui
        from win32con import WS_POPUP
        from types import SimpleNamespace
        sys.path.insert(0, str(ROOT / 'runtime/upstream'))
        from module.device.method.windows_impl import Window
        # A hidden test-owned window; never capture or click the user's game.
        hwnd = win32gui.CreateWindow('STATIC', 'GanganMouse capture test', WS_POPUP,
                                    -10000, -10000, 23, 17, 0, 0, 0, None)
        try:
            window = SimpleNamespace(root_handle_num=hwnd, screenshot_size=(23,17), screenshot_handle_num=hwnd,
                                     desktop_window_restore_if_minimized=lambda: None,
                                     _desktop_assert_window_pos=lambda _: None)
            expected = Window.screenshot_desktop_bitblt(window)
            reply, data = self.client.request('capture', hwnd=hwnd, width=23, height=17, client=True)
            self.assertEqual(reply['backend'], 'gdi')
            actual = np.frombuffer(data, np.uint8).reshape(17,23,3)
            np.testing.assert_array_equal(actual, expected)
            if 'shared_frame' in self.client.features:
                reply, shared = self.client.capture(hwnd, 23, 17)
                self.assertEqual(reply['backend'], 'gdi')
                self.assertEqual(reply.get('shared_bytes'), 23 * 17 * 3)
                np.testing.assert_array_equal(np.frombuffer(shared, np.uint8).reshape(17,23,3), expected)
                snapshot = bytes(shared)
                self.client.capture(hwnd, 23, 17)
                self.assertEqual(bytes(shared), snapshot)
                self.assertIsNot(shared, data)
                self.client.capture(hwnd, 19, 13)
                self.assertEqual(bytes(shared), snapshot)
        finally:
            win32gui.DestroyWindow(hwnd)

    def test_native_input_coordinate_conversion(self):
        if 'desktop_input' not in self.client.features:
            self.skipTest('requires unified desktop input')
        import win32gui
        import win32con
        messages = []
        def wndproc(hwnd, msg, wp, lp):
            if msg in (win32con.WM_MOUSEMOVE, win32con.WM_LBUTTONDOWN, win32con.WM_LBUTTONUP):
                messages.append((msg, lp & 0xffff, (lp >> 16) & 0xffff))
            return win32gui.DefWindowProc(hwnd, msg, wp, lp)
        wc = win32gui.WNDCLASS()
        wc.lpszClassName = 'GanganMouseNativeInputTest'
        wc.lpfnWndProc = wndproc
        atom = win32gui.RegisterClass(wc)
        hwnd = win32gui.CreateWindow(atom, '', win32con.WS_POPUP, -10000, -10000, 80, 60, 0, 0, 0, None)
        try:
            self.client.request('desktop_input', hwnd=hwnd, operation='drag', moves=[[20, 20]],
                                end=[40, 30], hold=0, drag=[{'point': [30, 25], 'delay': 0}],
                                width=160, height=120, virtual_width=80, virtual_height=60)
            win32gui.PumpWaitingMessages()
            self.assertEqual(messages, [(win32con.WM_MOUSEMOVE, 10, 10),
                                        (win32con.WM_LBUTTONDOWN, 10, 10),
                                        (win32con.WM_MOUSEMOVE, 15, 12),
                                        (win32con.WM_LBUTTONUP, 20, 15)])
        finally:
            win32gui.DestroyWindow(hwnd)
            win32gui.UnregisterClass(atom, None)

    def test_native_scheduler_matches_python_config_with_each_rule(self):
        code = '''
import os, sys
from types import SimpleNamespace
sys.path.insert(0, sys.argv[1])
sys.path.insert(0, os.getcwd())
from native_backend import NativeClient
from scrolls_cycle import install_config_models
from task_policy import install_runtime_policy
import module.config.config as config_module

install_config_models()
base = config_module.Config
client = NativeClient(sys.argv[2])
requests = []

def request(command, **fields):
    requests.append(command)
    return client.request(command, **fields)

def queues(config):
    return [[(task.command, task.next_run) for task in queue]
            for queue in (config.pending_task, config.waiting_task)]

try:
    install_runtime_policy()
    python_config = config_module.Config
    config_module.Config = base
    install_runtime_policy(SimpleNamespace(features=client.features, request=request))
    rust_config = config_module.Config
    model = config_module.ConfigModel()
    removed_activities = {'Quiz', 'KittyShop', 'DyeTrials', 'BudokaiTournament', 'FloatParade'}
    from module.config.utils import convert_to_underscore
    for name in removed_activities:
        assert not hasattr(model, convert_to_underscore(name))
    for task in ('exploration', 'realm_raid', 'memory_scrolls', 'orochi', 'restart', 'sougenbi', 'fallen_sun'):
        scheduler = getattr(model, task).scheduler
        scheduler.enable = True
        scheduler.next_run = '2001-01-01 02:00:00'
    model.sougenbi.scheduler.next_run = '2099-01-01 02:00:00'
    model.fallen_sun.scheduler.next_run = '2099-01-01 01:00:00'
    # Set a different priority so FIFO's Restart promotion is limited to its group.
    model.restart.scheduler.priority = 10
    configs = [object.__new__(kind) for kind in (python_config, rust_config)]
    for config in configs:
        config.model = model
    for rule in ('Filter', 'FIFO', 'Priority'):
        model.script.optimization.schedule_rule = rule
        for scrolls_enabled, scrolls_scheduled in ((False, True), (True, False), (True, True)):
            model.exploration.scrolls.scrolls_enable = scrolls_enabled
            model.memory_scrolls.scheduler.enable = scrolls_scheduled
            for running in ('', 'Orochi', 'RealmRaid'):
                object.__setattr__(model, 'running_task', running)
                for config in configs:
                    config.update_scheduler()
                expected, actual = map(queues, configs)
                assert expected == actual, (rule, expected, actual)
                assert not removed_activities.intersection(task for queue in actual for task, _ in queue)
    assert requests == ['schedule'] * 27, requests
finally:
    client.close()
'''
        env = dict(os.environ, GANGAN_NATIVE_MODE='rust')
        result = subprocess.run([sys.executable, '-c', code, str(ROOT / 'bridge'), os.environ['GANGAN_TEST_NATIVE']],
            cwd=ROOT / 'runtime/upstream', env=env, capture_output=True, text=True, encoding='utf-8', timeout=45)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        reply, _ = self.client.request(
            'schedule', rule='Priority', now='2026-11-29T12:00:00.000000',
            running='Orochi', filter='', allowed=['restart', 'orochi', 'realm_raid'],
            scrolls_enabled=False, scrolls_scheduled=False, recovering=True,
            tasks=[
                dict(command='RealmRaid', priority=1, next_run=None),
                dict(command='Orochi', priority=1, next_run='2026-11-29T11:00:00.000000'),
                dict(command='Restart', priority=10, next_run='2026-11-29T11:00:00.000000'),
                dict(command='Orochi', priority=1, next_run='2026-11-29T12:00:00.000000'),
            ])
        self.assertEqual(reply['pending'], [2, 0, 1])
        self.assertEqual(reply['waiting'], [3])
        self.assertTrue(reply['running'])

    def test_python_adapter_uses_native_match_and_preserves_coordinates(self):
        code = '''
import sys
sys.path.insert(0, sys.argv[1])
import numpy as np
from native_backend import NativeClient, install_native_backend
from module.atom.image import RuleImage
calls = []
original_client = NativeClient.match_map
def observed(self, source, template, mask=None):
    calls.append(True)
    return original_client(self, source, template, mask)
NativeClient.match_map = observed
original = RuleImage.match
source = np.random.default_rng(71).integers(0, 256, (23,31,3), dtype=np.uint8)
rule = RuleImage((0,0,9,8), (0,0,31,23), 'Template matching', 0.8, 'native-test.png')
rule.roi_back = [0,0,31,23]
rule._image = source[7:15,11:20].copy()
assert original(rule, source)
reference = rule.last_score
install_native_backend()
assert rule.match(source)
assert calls == [True]
assert rule.roi_front[:2] == [11,7]
assert abs(reference-rule.last_score) < 0.0001
from native_ocr import NativeTextSystem
from module.ocr.models import get_ocr_model
assert isinstance(get_ocr_model(), NativeTextSystem)
'''
        env = dict(os.environ, GANGAN_NATIVE_EXE=os.environ['GANGAN_TEST_NATIVE'], GANGAN_NATIVE_MODE='rust')
        result = subprocess.run([sys.executable, '-c', code, str(ROOT/'bridge')],
            cwd=ROOT/'runtime/upstream', env=env, capture_output=True, text=True, encoding='utf-8', timeout=30)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_desktop_press_messages_only_reach_test_owned_window(self):
        import win32gui
        import win32con
        handles = queue.Queue()
        messages = []
        complete = threading.Event()
        def window_thread():
            def callback(hwnd,msg,wparam,lparam):
                if msg in (win32con.WM_LBUTTONDOWN,win32con.WM_LBUTTONUP,win32con.WM_CAPTURECHANGED,win32con.WM_MOUSEMOVE):
                    messages.append((msg,wparam,lparam))
                    if msg == win32con.WM_MOUSEMOVE:
                        complete.set()
                    return 0
                if msg == win32con.WM_CLOSE:
                    win32gui.DestroyWindow(hwnd)
                    return 0
                if msg == win32con.WM_DESTROY:
                    win32gui.PostQuitMessage(0)
                    return 0
                return win32gui.DefWindowProc(hwnd,msg,wparam,lparam)
            wc = win32gui.WNDCLASS()
            wc.lpszClassName = f'GanganNativePress{os.getpid()}'
            wc.lpfnWndProc = callback
            atom = win32gui.RegisterClass(wc)
            hwnd = win32gui.CreateWindow(atom,'Native press test',0,-10000,-10000,30,20,0,0,0,None)
            handles.put(hwnd)
            try:
                win32gui.PumpMessages()
            finally:
                win32gui.UnregisterClass(atom,0)
        thread = threading.Thread(target=window_thread,daemon=True)
        thread.start()
        hwnd = handles.get(timeout=5)
        try:
            self.client.request('desktop_press',hwnd=hwnd,x=12,y=9,seconds=0.01)
            self.assertTrue(complete.wait(2))
            self.assertEqual([m[0] for m in messages],
                [win32con.WM_LBUTTONDOWN,win32con.WM_LBUTTONUP,win32con.WM_CAPTURECHANGED,win32con.WM_MOUSEMOVE])
            self.assertEqual(messages[0][1:],(1,(9<<16)|12))
            self.assertEqual(messages[1][1:],(0,(9<<16)|12))
        finally:
            win32gui.PostMessage(hwnd,win32con.WM_CLOSE,0,0)
            thread.join(timeout=3)
