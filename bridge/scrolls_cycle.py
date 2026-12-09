"""Exploration / personal raid workflow; upstream files remain updateable."""
import random
import re
import time
from pathlib import Path


# The collection page edits the same settings as the individual task pages.
COLLECTION_GROUPS = {
    'scrolls': ('Exploration', 'scrolls'),
    'exploration_config': ('Exploration', 'exploration_config'),
    'cycle_exploration_battle': ('Exploration', 'general_battle_config'),
    'cycle_exploration_soul': ('Exploration', 'switch_soul_config'),
    'raid_config': ('RealmRaid', 'raid_config'),
    'cycle_raid_battle': ('RealmRaid', 'general_battle_config'),
    'cycle_raid_soul': ('RealmRaid', 'switch_soul_config'),
}
LOGIN_GROUPS = ('harvest_config', 'login_character_config')


def desktop_manages_setting(task, group, field, desktop_enabled=True):
    return (
        group == 'scheduler' and field != 'enable'
        or task == 'script' and group == 'anti_ban'
        or task == 'script' and group == 'device' and desktop_enabled
        or task == 'script' and group == 'optimization' and field not in (
            'screenshot_interval', 'combat_screenshot_interval')
        or (task, group) in (('abyss_shadows', 'abyss_shadows_time'), ('demon_retreat', 'demon_retreat_time'))
        or (task, group, field) == ('ryou_toppa', 'raid_config', 'next_ryoutoppa_time')
        or (task, group, field) == ('frog_boss', 'frog_boss_config', 'before_end_frog')
    )


def install_config_models():
    import module.config.config as config_module
    if getattr(config_module.ConfigModel, '_desktop_scrolls_model', False):
        return
    from pydantic import create_model, Field
    from tasks.Exploration.config import Exploration, Scrolls

    scrolls = create_model('DesktopScrolls', __base__=Scrolls,
        scrolls_limit_minutes=(int, Field(default=270, ge=1, le=10080, description='scrolls_limit_minutes_help')),
        scrolls_threshold=(int, Field(default=25, ge=0, le=30, description='scrolls_threshold_help')),
        scrolls_transition_delay_enable=(bool, Field(default=False, description='scrolls_transition_delay_enable_help')))
    exploration = create_model('DesktopExploration', __base__=Exploration,
        scrolls=(scrolls, Field(default_factory=scrolls)))
    model = create_model('DesktopConfigModel', __base__=config_module.ConfigModel,
        exploration=(exploration, Field(default_factory=exploration)))
    model._desktop_scrolls_model = True
    # Keep the original model annotations for compatibility with saved profiles.
    config_module.ConfigModel = model


def task_schema(config, task):
    from module.config.utils import convert_to_underscore
    task_key = convert_to_underscore(task)
    if task_key == 'memory_scrolls':
        groups = {'scheduler': config.model.script_task('MemoryScrolls')['scheduler']}
        for name, (source_task, source_group) in COLLECTION_GROUPS.items():
            groups[name] = config.model.script_task(source_task)[source_group]
    else:
        groups = config.model.script_task(task)
        if task_key == 'exploration':
            groups.pop('scrolls', None)
        elif task_key == 'global_game':
            login = config.model.script_task('Restart')
            groups.update({group: login[group] for group in LOGIN_GROUPS})
    if 'scrolls' in groups:
        groups['scrolls'] = [field for field in groups['scrolls'] if field['name'] != 'scrolls_cd']
    hidden_fields = {'buff_gold_50_click', 'buff_gold_100_click',
                     'buff_exp_50_click', 'buff_exp_100_click', 'window_target'}
    if task_key == 'hero_test':
        hidden_fields.update(('exp_50_buff_enable_help', 'exp_100_buff_enable_help'))
    desktop_enabled = config.script.desktop.enable
    for name in list(groups):
        groups[name] = [field for field in groups[name]
                        if field['name'] not in hidden_fields
                        and not desktop_manages_setting(task_key, name, field['name'], desktop_enabled)]
        source_group = COLLECTION_GROUPS.get(name, (task, name))[1]
        if task_key == 'memory_scrolls' and source_group == 'exploration_config':
            groups[name] = [field for field in groups[name] if field['name'] not in (
                                'limit_time_enable', 'limit_time', 'limit_count_enable', 'minions_cnt')]
        if source_group in ('switch_soul', 'switch_soul_config'):
            del groups[name]
        elif source_group == 'general_battle_config' or (task_key == 'hero_test' and source_group == 'general_battle'):
            groups[name] = [field for field in groups[name]
                            if field['name'] in ('lock_team_enable', 'random_click_swipt_enable')]
        if not groups.get(name):
            groups.pop(name, None)
    return groups


def set_task_arg(config, task, group, argument, value):
    from module.config.utils import convert_to_underscore
    task_key = convert_to_underscore(task)
    if task_key == 'memory_scrolls' and group in COLLECTION_GROUPS:
        task, group = COLLECTION_GROUPS[group]
    elif task_key == 'global_game' and group in LOGIN_GROUPS:
        task = 'Restart'
    if group == 'scrolls' and argument == 'scrolls_cd':
        raise ValueError('旧间隔时间已替换为可选的随机 5～25 秒切换间隔')
    if group == 'scrolls' and argument == 'scrolls_threshold':
        if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= 30:
            raise ValueError('突破券阈值必须为 0～30 的整数')
    if argument == 'scrolls_transition_delay_enable' and type(value) is not bool:
        raise ValueError('切换间隔开关必须为布尔值')
    if group == 'scrolls' and argument == 'scrolls_limit_minutes':
        if type(value) is not int or not 1 <= value <= 10080:
            raise ValueError('绘卷总运行时长必须为 1～10080 分钟的整数')
    return config.model.script_set_arg(task, group, argument, value)


def read_exploration_counter(task, rule, log):
    """Read one expanded chapter-entrance region, once per attempt."""
    import cv2
    x, y, width, height = rule.roi
    # Keep the icon out of the normal crop. Widen only when OCR drops the
    # leading digit, since including the icon can look like an extra "1".
    left, top = max(0, x + 6), max(0, y + 2)
    crop_width = width
    image = rule.pre_process(rule.crop(task.device.image,
        (left, top, crop_width, height + 4)))
    image = cv2.cvtColor(cv2.cvtColor(image, cv2.COLOR_BGR2GRAY), cv2.COLOR_GRAY2BGR)
    text, score = rule.model.ocr_single_line(image)
    match = re.fullmatch(r'\s*(0|[1-9][0-9]?)\s*/\s*30\s*', text)
    if not match and re.fullmatch(r'\s*/\s*30\s*', text):
        left = max(0, x + 4)
        crop_width = width + 2
        image = rule.pre_process(rule.crop(task.device.image,
            (left, top, crop_width, height + 4)))
        image = cv2.cvtColor(cv2.cvtColor(image, cv2.COLOR_BGR2GRAY), cv2.COLOR_GRAY2BGR)
        text, score = rule.model.ocr_single_line(image)
        match = re.fullmatch(r'\s*(0|[1-9][0-9]?)\s*/\s*30\s*', text)
    if score >= max(rule.score, 0.8) and match and int(match[1]) <= 30:
        count = int(match[1])
        log(f'章节入口突破券：{count}/30')
        return count
    log(f'章节入口突破券无法识别：原文={text!r}, 置信度={score:.2f}')
    try:
        from diagnostics import save_counter_failure
        path = save_counter_failure(task, rule, image, text, score, (left, top, crop_width, height + 4))
        log(f'突破券识别失败画面与素材对比已保存：{path}')
    except Exception as error:
        log(f'保存识别失败画面失败：{type(error).__name__}')
    return None


class ScrollsCycle:
    def __init__(self, read_config, log, sleep=time.sleep, randint=random.randint, clock=time.monotonic,
                 on_timeout=None, native_executable=None, *, manual=False):
        self.read_config = read_config
        self.log = log
        self.sleep = sleep
        self.randint = randint
        self.clock = clock
        self.on_timeout = on_timeout
        self.native_executable = native_executable
        self.manual = manual
        self.started_at = None
        self.timed_out = False
        self.active = False
        self.owner = None
        self.requested = None
        self.depleted = False
        self.interrupted = False
        self.resume_owner = None
        self.resume_phase = 'Exploration'

    def enabled(self):
        config = self.read_config()
        return (config.exploration.scrolls.scrolls_enable
                and (self.manual or getattr(config, self.owner).scheduler.enable) and not self.expired())

    def expired(self):
        if self.started_at is None:
            return False
        minutes = getattr(self.read_config().exploration.scrolls, 'scrolls_limit_minutes', 270)
        self.timed_out = self.timed_out or self.clock() - self.started_at >= minutes * 60
        return self.timed_out

    def checkpoint(self):
        if self.expired():
            from module.exception import TaskEnd
            raise TaskEnd

    def pause(self, seconds):
        # Changes to the cycle switch take effect during phase transitions.
        for _ in range(seconds):
            if not self.enabled():
                return False
            self.sleep(1)
        return self.enabled()

    def run(self, owner, run_leg):
        if self.manual or self.resume_owner != owner:
            self.started_at = self.clock()
            self.timed_out = False
        self.owner = owner
        self.active = True
        self.interrupted = False
        phase = self.resume_phase if not self.manual and self.resume_owner == owner else 'Exploration'
        try:
            if self.native_executable is not None:
                return self._run_native(owner, phase, run_leg)
            while self.enabled():
                if not self._run_leg(phase, run_leg):
                    self.resume_owner, self.resume_phase = owner, phase
                    return False
                if self.interrupted:
                    self.resume_owner, self.resume_phase = owner, phase
                    return True
                if not self.enabled():
                    break
                next_phase = ('RealmRaid' if self.requested == 'RealmRaid' else phase)
                if phase == 'RealmRaid' and self.depleted:
                    next_phase = 'Exploration'
                if self.manual and next_phase == phase:
                    break
                if next_phase != phase:
                    delay = self._transition_delay(phase, next_phase)
                    if not self.pause(delay):
                        break
                else:
                    # Raid caps, losses, refresh cooldowns and OCR errors are
                    # not ticket depletion. Stay in raid and retry later.
                    if not self.pause(30 if phase == 'RealmRaid' else 1):
                        break
                phase = next_phase
            self._finish(owner)
            return True
        finally:
            self.active = False
            self.owner = None

    def _run_leg(self, phase, run_leg):
        self.requested = None
        self.depleted = False
        self.log(f'绘卷循环：执行 {phase}')
        return run_leg(phase)

    def _transition_delay(self, phase, next_phase):
        self.log(f'绘卷循环：{phase} → {next_phase}')
        delay = self.randint(5, 25) if self.read_config().exploration.scrolls.scrolls_transition_delay_enable else 0
        if delay:
            self.log(f'切换前等待 {delay} 秒')
        return delay

    def _finish(self, owner):
        self.resume_owner = None
        self.resume_phase = 'Exploration'
        if self.timed_out:
            self.log('绘卷总运行时长已到，结束本轮')
            if self.on_timeout:
                self.on_timeout(owner)
        self.started_at = None

    def _run_native(self, owner, phase, run_leg):
        from native_tasks import run_task_worker
        success = True

        def handle(action):
            nonlocal success
            if action['op'] == 'settings':
                return phase
            step = action['step']
            op = step['op']
            if op == 'enabled':
                return self.enabled()
            if op == 'run_leg':
                ok = bool(self._run_leg(step['phase'], run_leg))
                return dict(ok=ok, interrupted=self.interrupted, requested=self.requested,
                            depleted=self.depleted, finish_if_same=self.manual)
            if op == 'transition':
                return self._transition_delay(step['from'], step['to'])
            if op == 'pause':
                return self.pause(step['seconds'])
            if op == 'remember':
                self.resume_owner, self.resume_phase = owner, step['phase']
                success = step['success']
            elif op == 'finish':
                self._finish(owner)
            else:
                raise ValueError(f'Unknown MemoryScrolls operation: {op}')
            return None

        run_task_worker(self.native_executable, 'MemoryScrolls', handle)
        return success

    def exploration_check(self, task, scrolls, con):
        from module.exception import TaskEnd
        from tasks.GameUi.page import page_main
        if not self.active:
            return
        if not self.enabled():
            raise TaskEnd
        settings = self.read_config().exploration.scrolls
        entrance = task.appear(task.I_E_EXPLORATION_CLICK) and task.appear(task.I_EXP_CREATE_TEAM)
        if not entrance:
            return
        rule = task.O_REALM_RAID_NUMBER1
        try:
            from diagnostics import save_counter_frame
            save_counter_frame(task, rule)
        except Exception as error:
            self.log(f'保存识别裁片失败：{type(error).__name__}')
        count = read_exploration_counter(task, rule, self.log)
        if count is None:
            self.log('章节入口仍无法确认突破券，5 秒后重试，暂不进入探索')
            while count is None:
                if not self.pause(5):
                    raise TaskEnd
                task.screenshot()
                if not (task.appear(task.I_E_EXPLORATION_CLICK) and task.appear(task.I_EXP_CREATE_TEAM)):
                    return
                count = read_exploration_counter(task, rule, self.log)
        if count == 0 or count < settings.scrolls_threshold:
            return
        for target in (task.I_RED_CLOSE, task.I_UI_CANCEL, task.I_UI_CANCEL_SAMLL):
            if task.appear(target):
                task.ui_click_until_disappear(target)
        task.goto_page(page_main)
        if any((con.buff_gold_50_click, con.buff_gold_100_click, con.buff_exp_50_click, con.buff_exp_100_click)):
            task.open_buff()
            task.gold_50(is_open=False)
            task.gold_100(is_open=False)
            task.exp_50(is_open=False)
            task.exp_100(is_open=False)
            task.close_buff()
        self.log(f'突破券 {count} ≥ {settings.scrolls_threshold} 且有券，切换个人突破')
        self.requested = 'RealmRaid'
        raise TaskEnd

    def raid_check(self, task):
        from module.exception import TaskEnd
        if not self.enabled():
            raise TaskEnd
        count = task.read_ticket_count()
        self.depleted = count == 0
        if count is None:
            self.log('突破券识别失败，暂缓挑战并保留突破阶段')
            raise TaskEnd
        if self.depleted:
            self.log('突破券已用完，返回探索')
        return count > 0

    def adapt(self, module, task_name):
        """Adapt each dynamically loaded task, rather than patching source."""
        if not self.active or task_name not in ('Exploration', 'RealmRaid'):
            return module
        cycle = self
        upstream = module.ScriptTask
        if task_name == 'Exploration':
            class Task(upstream):
                def round_limit_reached(self):
                    # The combined task has its own total deadline.
                    return False

                def screenshot(self):
                    super().screenshot()
                    if not getattr(self, '_cycle_battle_active', False):
                        if (not self.is_in_real_battle(False) and not self.is_in_prepare(False)
                                and self.find_exploration_reward() is None):
                            cycle.checkpoint()

                def run_general_battle(self, *args, **kwargs):
                    self._cycle_battle_active = True
                    try:
                        return super().run_general_battle(*args, **kwargs)
                    finally:
                        self._cycle_battle_active = False

                def activate_realm_raid(self, scrolls, con):
                    return cycle.exploration_check(self, scrolls, con)

                def set_next_run(self, task, *args, **kwargs):
                    if task not in ('Exploration', 'RealmRaid', 'MemoryScrolls'):
                        return super().set_next_run(task, *args, **kwargs)
        else:
            class Task(upstream):
                def run_general_battle(self, *args, **kwargs):
                    cycle.checkpoint()
                    return super().run_general_battle(*args, **kwargs)

                def check_ticket(self, base=0):
                    # Once raid starts, consume the remaining tickets even
                    # below the independent personal-raid number_base setting.
                    return cycle.raid_check(self)

                def set_next_run(self, task, *args, **kwargs):
                    if task not in ('Exploration', 'RealmRaid', 'MemoryScrolls'):
                        return super().set_next_run(task, *args, **kwargs)
        module.ScriptTask = Task
        return module


def attach_cycle_loader(cycle):
    import script
    upstream_load = script.load_module

    def load(name, path):
        return cycle.adapt(upstream_load(name, path), Path(path).parent.name)

    script.load_module = load
