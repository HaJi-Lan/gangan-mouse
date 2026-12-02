"""Compatibility executor for the native desktop's retained task catalog."""


def task_selection():
    import json
    import os
    from pathlib import Path
    from module.config.config_menu import ConfigMenu
    menu = ConfigMenu().gui_menu_list
    available = {task for tasks in menu.values() for task in tasks}
    # The Rust host supplies its compiled catalog to the executor and child tasks.
    # Direct Python/source use reads the same data, without a second policy table.
    source = os.environ.get('GANGAN_TASK_CATALOG')
    if source is None:
        source = (Path(__file__).resolve().parents[1] / 'assets/task-catalog.json').read_text('utf-8')
    catalog = json.loads(source)
    return {category: [task for task in tasks if task in available]
            for category, tasks in catalog.items()}


def install_runtime_policy(native=None):
    """Apply policy to reloads, callbacks and direct Script.run calls alike."""
    from datetime import datetime
    import os
    import module.config.config as config_module
    from module.config.utils import convert_to_underscore
    from module.logger import logger
    selected = task_selection()
    allowed = {convert_to_underscore(task) for tasks in selected.values() for task in tasks}
    allowed_for_scheduler = sorted(allowed)
    upstream_config = config_module.Config
    cycle_context = {'cycle': None, 'recovery': False}
    use_rust = native is not None and os.environ.get('GANGAN_NATIVE_MODE', 'rust') == 'rust'
    native_schedule = use_rust and 'schedule' in native.features
    if use_rust and 'task_worker' in native.features:
        from native_tasks import load_native_task
    else:
        load_native_task = None

    class Config(upstream_config):
        def update_scheduler(self):
            if native_schedule and self._update_native_scheduler():
                return
            super().update_scheduler()
            self.pending_task = [task for task in self.pending_task
                                 if convert_to_underscore(task.command) in allowed]
            self.waiting_task = [task for task in self.waiting_task
                                 if convert_to_underscore(task.command) in allowed]
            scrolls = self.model.exploration.scrolls
            hidden = set()
            if not scrolls.scrolls_enable:
                hidden.add('MemoryScrolls')
            elif self.model.memory_scrolls.scheduler.enable:
                hidden.update(('Exploration', 'RealmRaid'))
            self.pending_task = [task for task in self.pending_task if task.command not in hidden]
            self.waiting_task = [task for task in self.waiting_task if task.command not in hidden]
            if cycle_context['recovery']:
                self.pending_task.sort(key=lambda task: task.command != 'Restart')

        def _update_native_scheduler(self):
            now = datetime.now()
            tasks = []
            entries = []
            rule = self.model.script.optimization.schedule_rule
            for key, value in self.model.dict().items():
                task = config_module.Function(key, value)
                if not task.enable:
                    continue
                when = task.next_run
                if isinstance(when, datetime):
                    if when.utcoffset() is not None:
                        return False
                    when = when.isoformat(timespec='microseconds')
                else:
                    when = None
                priority = task.priority if rule == 'Priority' and when is not None else 0
                if not isinstance(priority, int) or not -(2**63) <= priority < 2**63:
                    return False
                tasks.append(task)
                entries.append(dict(command=task.command, next_run=when, priority=int(priority)))
            running = self.model.running_task or ''
            reply, _ = native.request(
                'schedule', rule=rule, now=now.isoformat(timespec='microseconds'),
                running=running, filter=self.SCHEDULER_PRIORITY, allowed=allowed_for_scheduler,
                scrolls_enabled=self.model.exploration.scrolls.scrolls_enable,
                scrolls_scheduled=self.model.memory_scrolls.scheduler.enable,
                recovering=cycle_context['recovery'], tasks=entries)
            self.scheduler_update_dt = now
            self.pending_task = [tasks[index] for index in reply['pending']]
            self.waiting_task = [tasks[index] for index in reply['waiting']]
            if reply['running']:
                logger.info(f'{running} is running')
            return True

        def task_call(self, task=None, force_call=True):
            if task:
                key = convert_to_underscore(task)
                if key not in allowed:
                    return False
                cycle = cycle_context['cycle']
                if key == 'restart' and cycle is not None and cycle.active:
                    cycle.interrupted = True
                    cycle_context['recovery'] = True
            return super().task_call(task, force_call=force_call)

    config_module.Config = Config
    import script as script_module
    from script import Script as UpstreamScript
    original_load = script_module.load_module

    def load_task(name, path):
        from pathlib import Path
        task = Path(path).parent.name
        module = (load_native_task(task, native.executable, native.features, original_load, name, path)
                  if load_native_task is not None else None)
        if module is None:
            module = original_load(name, path)
        cycle = cycle_context['cycle']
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
        elif task == 'GuildActivityMonitor':
            class DesktopGuildActivityMonitor(module.ScriptTask):
                def build_keyword_map(self):
                    config = self.config.guild_activity_monitor.guild_activity
                    activities = {'道馆': 'Dokan', '狭间': 'AbyssShadows', '退治': 'DemonRetreat'}
                    keywords = {keyword: activity for keyword, activity in activities.items()
                                if convert_to_underscore(activity) in allowed and getattr(config, activity)}
                    logger.info(f'监控活动: {list(keywords)}')
                    return keywords
            module.ScriptTask = DesktopGuildActivityMonitor
        return module
    script_module.load_module = load_task

    class Script(UpstreamScript):
        def report_execution(self, task, owner=''):
            queue = getattr(self, 'state_queue', None)
            if queue is not None:
                execution = {'task': task, 'owner': owner}
                cycle = getattr(self, '_desktop_scrolls_cycle', None)
                if owner and cycle is not None and cycle.active and cycle.started_at is not None:
                    execution['scrolls_elapsed_seconds'] = max(0, cycle.clock() - cycle.started_at)
                queue.put({'execution': execution})

        def run(self, command):
            if convert_to_underscore(command) not in allowed:
                logger.info(f'已移除任务，跳过执行：{command}')
                return True
            self.report_execution(command, command)
            try:
                return self.run_enabled(command)
            finally:
                self.report_execution('')

        def run_enabled(self, command):
            key = convert_to_underscore(command)
            if key == 'memory_scrolls':
                from scrolls_cycle import ScrollsCycle, attach_cycle_loader
                def read_config():
                    return Config(self.config_name)
                if read_config().exploration.scrolls.scrolls_enable:
                    cycle = getattr(self, '_desktop_scrolls_cycle', None)
                    if cycle is None:
                        def finish_timeout(owner):
                            config = read_config()
                            config.task_delay('MemoryScrolls' if owner == 'memory_scrolls' else 'Exploration',
                                              start_time=datetime.now(), success=True)
                        executable = native.executable if use_rust and 'scrolls' in native.features else None
                        cycle = ScrollsCycle(read_config, logger.info, on_timeout=finish_timeout,
                                             native_executable=executable)
                        attach_cycle_loader(cycle)
                        self._desktop_scrolls_cycle = cycle
                        cycle_context['cycle'] = cycle
                    def run_leg(phase):
                        self.report_execution(phase, command)
                        self.__dict__.pop('config', None)
                        self.config.model.running_task = phase
                        try:
                            return super(Script, self).run(phase)
                        finally:
                            self.report_execution('', command)
                            # The upstream loop saves running_task after run().
                            # Reload first so that save cannot restore an old
                            # manual switch value edited while this leg ran.
                            self.__dict__.pop('config', None)
                    return cycle.run(key, run_leg)
                return True
            result = super().run(command)
            if key == 'restart' and result:
                cycle_context['recovery'] = False
            return result

    return Script
