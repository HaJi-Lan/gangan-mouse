"""Compatibility executor for the native desktop's retained task catalog."""


def task_selection():
    import json
    import os
    from pathlib import Path
    from module.config.config_model import ConfigModel

    available = {field.default_factory.__name__
                 for name, field in ConfigModel.model_fields.items()
                 if name != 'restart' and field.default_factory is not None}
    # The Rust host supplies its compiled catalog to the executor and child tasks.
    # Direct Python/source use reads the same data, without a second policy table.
    source = os.environ.get('GANGAN_TASK_CATALOG')
    if source is None:
        source = (Path(__file__).resolve().parents[1] / 'assets/task-catalog.json').read_text('utf-8')
    catalog = json.loads(source)
    return {category: [task for task in tasks if task in available]
            for category, tasks in catalog.items()}


def install_runtime_policy(native=None):
    """Use the retained task catalog for each manually started task."""
    import os
    from types import SimpleNamespace

    from module.config.config import Config
    from module.config.utils import convert_to_underscore
    from module.logger import logger
    import script as script_module

    selected = task_selection()
    executable = {task for tasks in selected.values() for task in tasks
                  if task not in ('Script', 'GlobalGame')}
    use_rust = native is not None and os.environ.get('GANGAN_NATIVE_MODE', 'rust') == 'rust'
    if use_rust and 'task_worker' in native.features:
        from native_tasks import load_native_task
    else:
        load_native_task = None
    original_load = script_module.load_module
    cycle = None

    def load_task(name, path):
        from pathlib import Path
        task = Path(path).parent.name
        module = (load_native_task(task, native.executable, native.features, original_load, name, path)
                  if load_native_task is not None else None)
        if module is None:
            module = original_load(name, path)
        if task == 'Exploration' and not (cycle and cycle.active):
            upstream = module.ScriptTask
            class StandaloneExploration(upstream):
                def activate_realm_raid(self, scrolls, con):
                    return
            module.ScriptTask = StandaloneExploration
        elif task == 'HeroTest':
            class DesktopHeroTest(module.ScriptTask):
                # Historical profile values must not trigger removed desktop options.
                def check_and_switch_soul(self):
                    pass

                def open_exp_buff(self):
                    pass

                def close_exp_buff(self):
                    pass

            module.ScriptTask = DesktopHeroTest
        return cycle.adapt(module, task) if cycle else module
    script_module.load_module = load_task

    class Script(script_module.Script):
        def report_execution(self, task, owner=''):
            queue = getattr(self, 'state_queue', None)
            if queue is not None:
                execution = {'task': task, 'owner': owner}
                cycle = getattr(self, '_desktop_scrolls_cycle', None)
                if owner and cycle is not None and cycle.active and cycle.started_at is not None:
                    execution['scrolls_elapsed_seconds'] = max(0, cycle.clock() - cycle.started_at)
                queue.put({'execution': execution})

        def run(self, command):
            nonlocal cycle
            if command not in executable:
                raise ValueError(f'无法启动任务：{command}')
            if command != 'MemoryScrolls':
                self.report_execution(command, command)
                try:
                    return self.run_phase(command, self.config)
                finally:
                    self.report_execution('')

            from scrolls_cycle import ScrollsCycle

            def read_config():
                return Config(self.config_name)

            if not read_config().exploration.scrolls.scrolls_enable:
                raise ValueError('请先开启绘卷模式')
            worker = native.executable if use_rust and 'scrolls' in native.features else None
            cycle = self._desktop_scrolls_cycle = ScrollsCycle(
                read_config, logger.info, native_executable=worker, manual=True)

            def run_leg(phase):
                self.report_execution(phase, command)
                try:
                    return self.run_phase(phase, read_config())
                finally:
                    self.report_execution('', command)

            try:
                return cycle.run(convert_to_underscore(command), run_leg)
            finally:
                cycle = None
                self.report_execution('')

        def run_phase(self, command, config):
            self.config = config
            if 'device' in vars(self):
                self.device.config = config
            config.task = SimpleNamespace(command=command)
            return super().run(command)

    return Script
