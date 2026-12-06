"""Connect the Rust desktop to Python configuration and task processes."""
import argparse
import json
import multiprocessing as mp
import os
from pathlib import Path
import queue
import subprocess
import sys
import threading
import traceback

from config_names import list_configs, valid_config_name
from task_policy import install_runtime_policy, task_selection
from scrolls_cycle import (
    desktop_manages_setting, install_config_models, task_schema, set_task_arg)


def run_task(root, name, task, emit):
    os.chdir(root)
    sys.path.insert(0, root)
    # A spawned task must never write to the parent's JSON protocol pipe.
    sys.stdout = sys.stderr
    install_config_models()
    from module.logger import set_file_logger, set_func_logger
    set_file_logger(name=name, do_cleanup=True)
    set_func_logger(lambda text: emit(dict(event='log', config=name, text=str(text))))
    from native_backend import install_native_backend
    native = install_native_backend()
    if native is not None:
        from native_config import install_native_config
        install_native_config(native)
    Script = install_runtime_policy(native)
    from execution_preview import install_task_preview
    script = Script(config_name=name)
    install_task_preview(script, emit)
    class StateQueue:
        def put(self, value):
            emit(dict(event='task', config=name, data=value))
    script.state_queue = StateQueue()
    from module.logger import logger
    logger.info(f'启动任务：{task}')
    success = script.run(task)
    logger.info(f'本轮{"结束" if success else "运行失败"}：{task}')
    return success


class Runtime:
    def __init__(self, root, emit, serve_annotator=False):
        self.root = str(Path(root).resolve())
        os.chdir(self.root)
        sys.path.insert(0, self.root)
        install_config_models()
        from native_config import install_native_config
        self.native_config = install_native_config()
        from module.config.config import Config
        from module.config.utils import convert_to_underscore, migrate_legacy_config
        os.chdir(self.root)
        self.Config = Config
        self.menu = task_selection()
        self.allowed_tasks = {convert_to_underscore(task) for tasks in self.menu.values() for task in tasks}
        self.emit = emit
        self.processes = {}
        self.window_claims = {}
        self.mouse_sync_active = False
        self.preview_task = None
        self.annotator = None
        for name in ['template', *self.list_configs()]:
            try:
                migrate_legacy_config(Path(self.root) / 'config' / f'{name}.json')
            except (OSError, ValueError) as exc:
                self.emit(dict(event='log', config=name, text=f'清理旧配置失败：{exc}'))
        if serve_annotator:
            try:
                self.annotator = subprocess.Popen(
                    [sys.executable, '-u', str(Path(__file__).with_name('annotator_server.py'))],
                    stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                )
            except OSError as exc:
                self.emit(dict(event='log', text=f'OAS Web 标注工具启动失败：{exc}'))

    def config(self, name):
        self.check_name(name)
        if name not in self.list_configs():
            raise ValueError('配置不存在')
        # Reload before each edit to pick up task-written settings.
        return self.Config(name)

    def task_switches(self, config):
        from module.config.utils import convert_to_underscore
        result = {}
        for tasks in self.menu.values():
            for task in tasks:
                model = getattr(config.model, convert_to_underscore(task), None)
                scheduler = getattr(model, 'scheduler', None)
                if scheduler is not None:
                    result[task] = bool(scheduler.enable)
        return result

    def list_configs(self):
        # Upstream all_script_files() recreates oas1 when empty. Listing here
        # must be read-only, including after the last config is deleted.
        return list_configs(Path(self.root) / 'config')

    @staticmethod
    def check_name(name):
        if isinstance(name, str) and name.casefold() == 'template':
            raise ValueError('template 是默认模板，不能作为运行配置')
        if not valid_config_name(name):
            raise ValueError('请输入 1–64 个汉字、英文字母、数字、下划线或短横线，避开 Windows 保留名称')

    def check_new_name(self, name, current=None):
        self.check_name(name)
        if any(existing.casefold() == name.casefold() and existing != current
               for existing in self.list_configs()):
            raise ValueError('已有同名配置，请使用其他名称')

    def save_new_config(self, name, data):
        from module.config.atomicwrites import atomic_write
        from module.config.utils import remove_legacy_restart_settings, remove_legacy_schedule

        path = Path(self.root) / 'config' / f'{name}.json'
        remove_legacy_schedule(data)
        remove_legacy_restart_settings(data)
        global_game = data.get('global_game')
        if isinstance(global_game, dict):
            global_game.pop('team_flow', None)
        data['config_name'] = name
        data['running_task'] = ''
        script = data.setdefault('script', {})
        script.setdefault('desktop', {})['window_target'] = ''
        error = script.get('error')
        if isinstance(error, dict):
            error.pop('notify_enable', None)
            error.pop('notify_config', None)
        memory_scrolls = data.get('memory_scrolls')
        if isinstance(memory_scrolls, dict) and isinstance(memory_scrolls.get('memory_scrolls_config'), dict):
            memory_scrolls['memory_scrolls_config'].pop('notification_95', None)
        try:
            with atomic_write(str(path), overwrite=False, encoding='utf-8') as file:
                json.dump(data, file, ensure_ascii=False, indent=2)
        except FileExistsError:
            raise ValueError('已有同名配置，请使用其他名称') from None
        return dict(configs=self.list_configs(), selected=name)

    def dispatch(self, request):
        command = request.get('command')
        name = request.get('config', '')
        if self.mouse_sync_active and command in ('start', 'set', 'select_desktop_window', 'create', 'copy', 'rename', 'delete'):
            raise ValueError('请先关闭鼠标同步，再使用脚本任务或修改配置')
        if command == 'mouse_sync_begin':
            if self.processes:
                raise ValueError('请先停止所有正在运行的配置')
            if self.mouse_sync_active:
                raise ValueError('鼠标同步已开启')
            windows = self.arrangement_windows()
            targets = request.get('targets')
            primary = request.get('primary')
            select_all = request.get('all_windows') is True
            if select_all:
                from win32gui import IsIconic, IsWindowEnabled

                targets = [window['target'] for window in windows
                           if window['width'] > 0 and window['height'] > 0
                           and not IsIconic(window['hwnd']) and IsWindowEnabled(window['hwnd'])]
                if len(targets) < 2:
                    raise ValueError('至少需要两个已恢复显示的游戏窗口')
                if primary is not None and primary not in targets:
                    raise ValueError('主窗口当前无法参与同步，请恢复主窗口或改为任意窗口触发')
            available = {window['target'] for window in windows}
            if (not isinstance(targets, list) or len(targets) < 2
                    or not all(isinstance(target, str) and target in available for target in targets)
                    or len(set(targets)) != len(targets)):
                raise ValueError('请选择至少两个有效的同步窗口')
            if primary is not None and primary not in targets:
                raise ValueError('主窗口必须是已勾选的同步窗口')
            self.mouse_sync_active = True
            return dict(targets=targets, primary=primary, all_windows=select_all)
        if command == 'mouse_sync_end':
            self.mouse_sync_active = False
            return {}
        if command in ('window_arrangement', 'arrange_windows', 'close_windows'):
            if sys.platform != 'win32':
                raise ValueError('当前平台不支持窗口调整')
            from window_arrangement import arrange_windows, close_windows, inspect_windows, monitors
            windows = self.arrangement_windows()
            result = {}
            if command == 'arrange_windows':
                result = arrange_windows(request.get('device'), request.get('positions'), windows,
                                         quarters=request.get('quarters') is True)
            elif command == 'close_windows':
                close_all = request.get('all_windows') is True
                targets = [window['target'] for window in windows] if close_all else request.get('targets')
                if close_all and not targets:
                    result = dict(closed=[], errors=[])
                else:
                    result = close_windows(targets, windows, self.processes, self.stop)
                if close_all:
                    self.mouse_sync_active = False
                result['all_windows'] = close_all
                windows = self.arrangement_windows()
            return dict(result, monitors=monitors(), windows=inspect_windows(windows))
        if command == 'hello':
            # Upstream ignores its generated JSON translation file. Keep the
            # shared UI text available in a fresh source clone as well.
            translations = json.loads(Path(__file__).with_name('translations.upstream.zh-CN.json').read_text('utf-8'))
            for path in ['module/config/i18n/zh-CN.json', 'assets/i18n/zh-CN.json']:
                file = Path(self.root) / path
                if file.exists():
                    translations.update(json.loads(file.read_text('utf-8')))
            translations.update(json.loads(Path(__file__).with_name('translations.zh-CN.json').read_text('utf-8')))
            return dict(protocol=1, configs=self.list_configs(), menu=self.menu,
                        translations=translations)
        if command in ('schema', 'set'):
            from module.config.utils import convert_to_underscore
            task = request['task']
            self.check_task(task)
            config = self.config(name)
            if command == 'set':
                key = tuple(map(convert_to_underscore, (task, request['group'], request['argument'])))
                if key == ('script', 'desktop', 'window_target'):
                    raise ValueError('请在窗口绑定页选择桌面窗口')
                if desktop_manages_setting(*key):
                    raise ValueError('桌面版自动管理此设置')
                if not set_task_arg(config, task, request['group'], request['argument'], request['value']):
                    raise ValueError('上游配置模型拒绝了此修改')
            groups = task_schema(config, task)
            desktop = config.script.desktop
            return dict(config=name, task=task, groups=groups,
                        desktop_enabled=desktop.enable, window_target=desktop.window_target,
                        task_switches=self.task_switches(config))
        if command in ('desktop_windows', 'select_desktop_window'):
            config = self.config(name)
            if sys.platform != 'win32' or not config.script.desktop.enable:
                raise ValueError('请先启用并保存桌面版设置')
            if command == 'desktop_windows':
                return dict(config=name, windows=self.desktop_windows(config))
            return self.select_desktop_window(name, config, request.get('target'))
        if command == 'export_logs':
            self.check_name(name)
            from diagnostics import export_logs
            return export_logs(self.root, Path(__file__).resolve().parents[1], name)
        if command == 'preview':
            self.stop_preview()
            mode = request['mode']
            if mode == 'off':
                return True
            self.check_name(name)
            if name not in self.list_configs():
                raise ValueError('配置不存在')
            if mode == 'candidate':
                from module.device.method.desktop_impl import desktop_selected_window
                from win32gui import GetWindowText

                target = request.get('target')
                if not isinstance(target, str):
                    raise ValueError('请选择要预览的窗口')
                pid, hwnd = desktop_selected_window(target)
                return dict(hwnd=hwnd, pid=pid, title=GetWindowText(hwnd))
            if mode == 'live' and name in self.processes:
                process, _, _ = self.processes[name]
                process.stdin.write(f"{request['id']}\n")
                process.stdin.flush()
                self.preview_task = name
            elif mode == 'idle' and name not in self.processes:
                from execution_preview import configured_window_target
                try:
                    return configured_window_target(self.config(name))
                except Exception as exc:
                    return {'error': str(exc) or '无法读取目标窗口'}
            else:
                raise ValueError('配置运行状态已变化，请重新预览')
            return True
        if command == 'create':
            from module.config.config import ConfigModel

            self.check_new_name(name)
            config_dir = Path(self.root) / 'config'
            config_dir.mkdir(parents=True, exist_ok=True)
            template = config_dir / 'template.json'
            if not template.is_file():
                template = Path(__file__).resolve().parents[1] / 'config' / 'template.json'
            defaults = ConfigModel().model_dump(mode='json')
            if template.is_file():
                data = json.loads(template.read_text('utf-8'))
                data = {key: value for key, value in data.items() if key in defaults}
                script = data.setdefault('script', {})
                script.setdefault('desktop', {})['enable'] = True
                if 'device' in script:
                    script['device'] = {'handle': script['device'].get('handle', '')}
                debug = data.get('hyakkiyakou', {}).get('debug_config', {})
                debug.pop('hya_screenshot_method', None)
                debug.pop('hya_control_method', None)
            else:
                data = defaults
            for task_name, task_defaults in defaults.items():
                if isinstance(task_defaults, dict) and 'scheduler' in task_defaults:
                    task = data.setdefault(task_name, {})
                    task.setdefault('scheduler', {})['enable'] = False
            return self.save_new_config(name, data)
        if command == 'copy':
            from module.config.config import ConfigModel

            self.check_name(name)
            if name not in self.list_configs():
                raise ValueError('配置不存在')
            new_name = request.get('new_name')
            self.check_new_name(new_name)
            data = ConfigModel.read_json(name)
            return self.save_new_config(new_name, data)
        if command == 'rename':
            from filelock import FileLock
            from module.config.atomicwrites import move_atomic

            self.check_name(name)
            if name not in self.list_configs():
                raise ValueError('配置不存在')
            if name in self.processes:
                raise ValueError('请先停止该配置，再重命名')
            new_name = request.get('new_name')
            self.check_new_name(new_name, current=name)
            if new_name != name:
                config_dir = Path(self.root) / 'config'
                source = config_dir / f'{name}.json'
                target = config_dir / f'{new_name}.json'
                with FileLock(f'{source}.lock', timeout=5):
                    # ConfigModel reads the name from the filename, so keep the saved JSON intact.
                    try:
                        if (os.name == 'nt' and new_name.casefold() == name.casefold()
                                and not target.is_symlink() and target.exists() and source.samefile(target)):
                            source.rename(target)
                        else:
                            move_atomic(str(source), str(target))
                    except FileExistsError:
                        raise ValueError('已有同名配置，请使用其他名称') from None
            return dict(configs=self.list_configs(), selected=new_name, renamed=name)
        if command == 'delete':
            self.check_name(name)
            names = self.list_configs()
            if name not in names:
                raise ValueError('配置不存在')
            remaining = [item for item in names if item != name]
            config_dir = Path(self.root) / 'config'
            source = config_dir / f'{name}.json'
            if source.is_symlink() or source.resolve().parent != config_dir.resolve():
                raise ValueError('不能删除指向其他位置的配置')
            self.stop(name)
            source.unlink()
            return dict(configs=remaining, deleted=name)
        if command == 'start':
            return self.start(name, self.config(name), request.get('task'))
        if command == 'stop':
            self.stop(name)
            return True
        if command == 'shutdown':
            self.close()
            return True
        raise ValueError('未知命令: ' + str(command))

    def window_owner(self, pid, name):
        return next((owner for owner, claimed_pid in self.window_claims.items()
                     if claimed_pid == pid and owner != name), None)

    def saved_desktop_settings(self, exclude=None):
        from module.config.config import ConfigModel
        for name in self.list_configs():
            if name == exclude:
                continue
            try:
                settings = ConfigModel.read_json(name).get('script', {}).get('desktop', {})
            except (OSError, ValueError, AttributeError):
                continue
            if isinstance(settings, dict):
                yield name, settings

    def desktop_windows(self, config):
        from module.device.method.desktop_impl import (
            desktop_window_identity, desktop_window_titles, list_desktop_windows)
        bindings = {}
        for name, settings in self.saved_desktop_settings(exclude=config.config_name):
            target = settings.get('window_target')
            if isinstance(target, str) and target:
                bindings.setdefault(target, name)
        windows = []
        for window in list_desktop_windows(desktop_window_titles(config), selectable=True):
            target = desktop_window_identity(window['hwnd'], window['pid'])
            if target:
                windows.append(dict(window, target=target,
                                    bound_to=bindings.get(target),
                                    owner=self.window_owner(window['pid'], config.config_name)))
        return windows

    def arrangement_windows(self):
        from module.device.method.desktop_impl import (
            DESKTOP_WINDOW_TITLES, DesktopWindow, desktop_window_identity, list_desktop_windows)
        titles = set(DESKTOP_WINDOW_TITLES)
        bindings = {}
        pinned_targets = set()
        for name, settings in self.saved_desktop_settings():
            title = settings.get('window_title')
            if isinstance(title, str) and title.strip():
                titles.add(title.strip())
            target = settings.get('window_target')
            if isinstance(target, str) and target:
                bindings.setdefault(target, name)
                if name in self.processes and DesktopWindow.desktop_window_pos_parsed(settings.get('window_pos')):
                    pinned_targets.add(target)

        windows = []
        for window in list_desktop_windows(titles, selectable=True):
            target = desktop_window_identity(window['hwnd'], window['pid'])
            if target:
                windows.append(dict(window, target=target, bound_to=bindings.get(target),
                                    fixed_position=target in pinned_targets))
        return windows

    def select_desktop_window(self, name, config, target):
        if not isinstance(target, str):
            raise ValueError('请选择桌面窗口')
        size_ready = None
        if target:
            window = next((window for window in self.desktop_windows(config)
                           if window['target'] == target), None)
            if window is None:
                raise ValueError('所选窗口已失效，请刷新窗口列表')
            if window['owner']:
                raise ValueError(f"该窗口正在由配置 {window['owner']} 控制")
            if window['bound_to']:
                raise ValueError(f"该窗口已绑定到配置 {window['bound_to']}，请先在该配置中解除绑定")
            from module.device.method.desktop_impl import desktop_resize_selected_window
            size_ready = desktop_resize_selected_window(target)
        if target == config.script.desktop.window_target:
            return dict(config=name, window_target=target, size_ready=size_ready)
        running = name in self.processes
        if running:
            self.stop(name)
            config = self.config(name)
        config.script.desktop.window_target = target
        config.save()
        return dict(config=name, window_target=target, size_ready=size_ready)

    def start(self, name, config, task):
        if not isinstance(task, str) or task in ('Script', 'GlobalGame') or not any(
                task in tasks for tasks in self.menu.values()):
            raise ValueError('请选择要启动的任务')
        if task == 'MemoryScrolls' and not config.exploration.scrolls.scrolls_enable:
            raise ValueError('请先开启绘卷模式')
        if name in self.processes:
            raise ValueError('该配置已在运行')
        desktop = config.script.desktop
        target = desktop.window_target if desktop.enable else ''
        pid = None
        if target:
            from module.device.method.desktop_impl import desktop_selected_window
            from module.exception import RequestHumanTakeover
            try:
                pid, _ = desktop_selected_window(target)
            except RequestHumanTakeover as exc:
                raise ValueError(str(exc)) from exc
            if owner := self.window_owner(pid, name):
                raise ValueError(f'该窗口正在由配置 {owner} 控制')
        from module.server.setting import State
        from native_ocr import uses_native_ocr
        if State.deploy_config.StartOcrServer and not uses_native_ocr(State.deploy_config):
            from module.ocr.rpc import ensure_ocr_server_started
            if not ensure_ocr_server_started():
                raise RuntimeError('OCR 服务未就绪，请检查日志')
        process = subprocess.Popen([sys.executable, '-u', str(Path(__file__).resolve()),
                                    '--root', self.root, f'--profile={name}', f'--task={task}'],
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE, text=True, encoding='utf-8',
                                   errors='replace',
                                   creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        events = queue.Queue()

        def read_output(stream, protocol=False):
            for line in stream:
                try:
                    data = json.loads(line) if protocol else dict(event='log', config=name, text=line.rstrip())
                except ValueError:
                    data = dict(event='log', config=name, text=line.rstrip())
                events.put(data)

        readers = [threading.Thread(target=read_output, args=(process.stdout, True), daemon=True),
                   threading.Thread(target=read_output, args=(process.stderr,), daemon=True)]
        for reader in readers:
            reader.start()
        self.processes[name] = (process, events, readers)
        if pid is not None:
            self.window_claims[name] = pid
        self.emit(dict(event='state', config=name, state=1))
        return dict(pid=process.pid)

    def check_task(self, task):
        from module.config.utils import convert_to_underscore
        if convert_to_underscore(task) not in self.allowed_tasks:
            raise ValueError('此任务已从当前版本移除')

    def stop_preview(self):
        if self.preview_task is not None:
            item = self.processes.get(self.preview_task)
            if item:
                try:
                    item[0].stdin.write('0\n')
                    item[0].stdin.flush()
                except OSError:
                    pass
            self.preview_task = None

    def stop(self, name):
        if self.preview_task == name:
            self.preview_task = None
        item = self.processes.get(name)
        if item:
            process, events, readers = item
            if process.poll() is None:
                process.terminate()
            try:
                process.wait(timeout=2)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=2)
            for reader in readers:
                reader.join(timeout=1)
            while not events.empty():
                self.emit(events.get_nowait())
            process.stdin.close()
            process.stdout.close()
            process.stderr.close()
            del self.processes[name]
        self.window_claims.pop(name, None)
        self.emit(dict(event='state', config=name, state=0))

    def poll(self):
        for name, (process, events, readers) in list(self.processes.items()):
            # Bound work so a chatty task cannot starve incoming commands.
            for _ in range(100):
                try:
                    self.emit(events.get_nowait())
                except queue.Empty:
                    break
            if process.poll() is not None:
                code = process.returncode
                self.stop(name)
                self.emit(dict(event='log', config=name, text=f'任务进程结束，退出码 {code}'))

    def close(self):
        self.stop_preview()
        if self.annotator is not None:
            # The service watches this pipe and shuts down when it reaches EOF.
            self.annotator.stdin.close()
        for name in list(self.processes):
            self.stop(name)
        if self.native_config is not None:
            self.native_config.close()
            self.native_config = None
        # Never import OCR just to close an idle adapter: loading its native
        # inference libraries is expensive and may block process shutdown.
        ocr = sys.modules.get('module.ocr.rpc')
        if ocr is not None:
            ocr.shutdown_ocr_server()
        if self.annotator is not None:
            try:
                self.annotator.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.annotator.kill()
                self.annotator.wait()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--root', required=True)
    parser.add_argument('--profile')
    parser.add_argument('--task')
    parser.add_argument('--annotator', action='store_true')
    args = parser.parse_args()
    protocol = sys.stdout
    sys.stdout = sys.stderr
    protocol_lock = threading.Lock()

    def emit(value):
        with protocol_lock:
            protocol.write(json.dumps(value, ensure_ascii=False, default=str) + '\n')
            protocol.flush()

    runtime = None
    try:
        if args.task:
            return 0 if run_task(args.root, args.profile, args.task, emit) else 1
        runtime = Runtime(args.root, emit, args.annotator)
        emit(dict(event='ready', protocol=1))
        incoming = queue.Queue()

        def read_requests():
            for line in sys.stdin:
                incoming.put(line)
            incoming.put(None)

        threading.Thread(target=read_requests, daemon=True).start()
        while True:
            try:
                line = incoming.get(timeout=0.05)
            except queue.Empty:
                runtime.poll()
                continue
            if line is None:
                break
            request = {}
            try:
                request = json.loads(line)
                if not isinstance(request, dict):
                    raise ValueError('请求必须是 JSON 对象')
                result = runtime.dispatch(request)
                emit(dict(event='response', command=request.get('command'), id=request.get('id'), ok=True, data=result))
                if request.get('command') == 'shutdown':
                    break
            except Exception as exc:
                traceback.print_exc(file=sys.stderr)
                emit(dict(event='response', command=request.get('command') if isinstance(request, dict) else None,
                          id=request.get('id') if isinstance(request, dict) else None,
                          ok=False, error=str(exc)))
            runtime.poll()
    except Exception as exc:
        traceback.print_exc(file=sys.stderr)
        if args.task:
            emit(dict(event='log', config=args.profile, text='任务失败：' + str(exc)))
        else:
            emit(dict(event='fatal', error=str(exc)))
        return 1
    finally:
        if runtime is not None:
            runtime.close()
    return 0


if __name__ == '__main__':
    mp.freeze_support()
    raise SystemExit(main())
