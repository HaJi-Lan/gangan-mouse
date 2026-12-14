# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey
import time
import cv2
import numpy as np
import random
from copy import copy
from enum import Enum
from cached_property import cached_property
from datetime import timedelta, datetime

from tasks.Component.SwitchSoul.switch_soul import SwitchSoul
from tasks.Component.GeneralRoom.general_room import GeneralRoom
from tasks.Component.GeneralInvite.general_invite import GeneralInvite
from tasks.Component.ReplaceShikigami.replace_shikigami import ReplaceShikigami
from tasks.Exploration.assets import ExplorationAssets
from tasks.Exploration.config import ChooseRarity, AutoRotate, AttackNumber, UpType
from tasks.Component.GeneralBattle.general_battle import GeneralBattle
from tasks.GameUi.game_ui import GameUi
from tasks.GameUi.page import page_shikigami_records, page_main, page_exploration
import tasks.Exploration.page as pages
from tasks.RealmRaid.script_task import ScriptTask as RealmRaidScriptTask
from tasks.Utils.config_enum import ShikigamiClass

from module.logger import logger
from module.base.timer import Timer
from module.exception import (
    RequestHumanTakeover,
    TaskEnd,
    GameStuckError,
    GameTooManyClickError,
    GamePageUnknownError,
)
from module.atom.image_grid import ImageGrid
from module.atom.animate import RuleAnimate
from module.base.utils import load_image

class Scene(Enum):
    UNKNOWN = 0  #
    WORLD = 1  # 探索大世界
    ENTRANCE = 2  # 入口弹窗
    MAIN = 3  # 探索里面
    BATTLE_PREPARE = 4  # 战斗准备
    BATTLE_FIGHTING = 5  # 战斗中
    TEAM = 6  # 组队
    REWARD = 7  # 战斗奖励结算
    EXIT_CONFIRM = 8  # 探索战斗中的退出确认弹窗




class BaseExploration(GameUi, GeneralBattle, GeneralRoom, GeneralInvite, ReplaceShikigami, SwitchSoul, ExplorationAssets):
    minions_cnt = 0

    @cached_property
    def _config(self):
        self.config.exploration.general_battle_config.lock_team_enable = True
        limit_time = self.config.exploration.exploration_config.limit_time
        self.limit_time: timedelta = timedelta(
            hours=limit_time.hour,
            minutes=limit_time.minute,
            seconds=limit_time.second
        )
        return self.config.model.exploration

    @cached_property
    def _match_end(self):
        return RuleAnimate(self.I_SWIPE_END)

    def is_swipe_unchanged(self, before_image, after_image, threshold: float = 15) -> bool:
        # 对比滑屏前后中上部背景区域(避开顶部跑马灯、下方小怪挑战图标及最右侧浮动鬼火)，变化很小说明地图已滑到尽头。
        swipe_check_roi = (250, 140, 800, 90)
        before = self.I_SWIPE_END.corp(before_image, swipe_check_roi)
        after = self.I_SWIPE_END.corp(after_image, swipe_check_roi)
        diff = np.mean(np.abs(before.astype(np.int16) - after.astype(np.int16)))
        logger.info(f'Swipe end area diff: {diff:.2f}')
        return diff <= threshold

    def get_current_scene(self, reuse_screenshot: bool = True) -> Scene:
        if not reuse_screenshot:
            self.screenshot()

        # A loose world-map marker can match loading/result screens. Check
        # the chapter and battle anchors before accepting that marker.
        if self.appear(self.I_E_EXPLORATION_CLICK) and self.appear(self.I_EXP_CREATE_TEAM):
            return Scene.ENTRANCE
        elif self.appear(self.I_E_EXIT_CONFIRM):
            return Scene.EXIT_CONFIRM
        elif self.appear(self.I_E_SETTINGS_BUTTON) or self.appear(self.I_E_AUTO_ROTATE_ON) or self.appear(self.I_E_AUTO_ROTATE_OFF):
            return Scene.MAIN
        elif self.is_in_prepare(False):
            return Scene.BATTLE_PREPARE
        elif self.find_exploration_reward() is not None:
            return Scene.REWARD
        elif self.is_in_battle(False):
            return Scene.BATTLE_FIGHTING
        elif self.appear(self.I_EXIT):
            # Exploration battles can use a lighter HUD that misses the shared
            # battle markers. Its fixed battle exit control is a reliable anchor.
            return Scene.BATTLE_FIGHTING
        elif (self.appear(self.I_CHECK_EXPLORATION)
              and (self.appear(self.I_EXP_ARROW_RIGHT) or self.appear(self.I_EXP_ARROW_LEFT))):
            return Scene.WORLD
        elif self.is_in_room() or self.appear(self.I_CREATE_ENSURE):
            return Scene.TEAM

        logger.info("Unknown scene")
        return Scene.UNKNOWN

    def find_exploration_reward(self):
        # Fixed reward ROIs, grayscale fallback for screenshot backends with
        # differing channel order. Do not search the whole screen or lower scores.
        for rule in (self.I_REWARD_GOLD, self.I_REWARD):
            source = rule.corp(self.device.image)
            template = rule.image
            if source.shape[0] < template.shape[0] or source.shape[1] < template.shape[1]:
                continue
            result = cv2.matchTemplate(cv2.cvtColor(source, cv2.COLOR_BGR2GRAY),
                cv2.cvtColor(template, cv2.COLOR_BGR2GRAY), cv2.TM_CCOEFF_NORMED)
            _, score, _, point = cv2.minMaxLoc(result)
            if np.isfinite(score) and score >= 0.9:
                target = copy(rule)
                target.roi_front = [rule.roi_back[0] + point[0], rule.roi_back[1] + point[1],
                                    template.shape[1], template.shape[0]]
                return target
        return None

    def collect_exploration_reward(self):
        target = self.find_exploration_reward()
        if target is not None:
            logger.info('Exploration reward detected; click to continue')
            self.click(target, interval=1)

    def pre_process(self):
        explorationConfig = self._config
        if explorationConfig.switch_soul_config.enable:
            self.goto_page(page_shikigami_records)
            self.run_switch_soul(explorationConfig.switch_soul_config.switch_group_team)

        if explorationConfig.switch_soul_config.enable_switch_by_name:
            self.goto_page(page_shikigami_records)
            self.run_switch_soul_by_name(explorationConfig.switch_soul_config.group_name,
                                         explorationConfig.switch_soul_config.team_name)

        # 开启加成
        con = self.config.exploration.exploration_config
        if con.buff_gold_50_click or con.buff_gold_100_click or con.buff_exp_50_click or con.buff_exp_100_click:
            self.goto_page(page_main)
            self.open_buff()
            if con.buff_gold_50_click:
                self.gold_50()
            if con.buff_gold_100_click:
                self.gold_100()
            if con.buff_exp_50_click:
                self.exp_50()
            if con.buff_exp_100_click:
                self.exp_100()
            self.close_buff()

        # 探索页面（大地图始终处于主线/玩法 tab 之一，裸 page_exploration 永远被 prio 60 的 tab 页遮蔽、
        # 无法作为当前页抵达，故直接进入主线 tab）
        self.goto_page(pages.page_mainline)

    def post_process(self):
        self.wait_until_stable(self.I_UI_BACK_RED)
        if self.appear(self.I_UI_BACK_RED):
            self.ui_click_until_disappear(self.I_UI_BACK_RED)
        self.goto_page(page_main)
        con = self._config.exploration_config
        if con.buff_gold_50_click or con.buff_gold_100_click or con.buff_exp_50_click or con.buff_exp_100_click:
            self.open_buff()
            self.gold_50(is_open=False)
            self.gold_100(is_open=False)
            self.exp_50(is_open=False)
            self.exp_100(is_open=False)
            self.close_buff()
        self.set_next_run(task='Exploration', success=True, finish=False)
        raise TaskEnd

    # 打开指定的章节：
    def open_expect_level(self):
        # 选关依赖主线 tab 右侧的章节列表（I_E_EXPLORATION_CLICK + 章节名 OCR）。
        # 探索大地图常驻「主线/玩法」之一，若停在玩法 tab 不选回主线，右边会是御魂/今日掉落等模块名，
        # I_E_EXPLORATION_CLICK 不出现、OCR 交集为空 → 一直滑屏卡死。故进选关前无条件确保主线 tab。
        # This routine is only safe on the exploration world map. The generic
        # exploration marker can also appear on overlays and loading frames, so
        # verify the scene from a fresh screenshot before navigating between tabs.
        self.screenshot()
        scene = self.get_current_scene()
        if scene != Scene.WORLD:
            logger.warning(f'Skip chapter selection outside world map: {scene.name}')
            return False

        try:
            self.goto_page(pages.page_mainline, skip_first_screenshot=False, timeout=15)
        except (GameTooManyClickError, GamePageUnknownError) as error:
            logger.warning(f'Could not confirm exploration mainline tab; resume scene detection: {error}')
            return False

        # Navigation may have been interrupted by a chapter entry or overlay.
        # Do not keep swiping chapter coordinates after the screen has changed.
        self.screenshot()
        scene = self.get_current_scene()
        if scene != Scene.WORLD:
            logger.warning(f'Chapter selection interrupted by scene: {scene.name}')
            return False

        swipeCount = 0
        while 1:
            # 探索的 config
            explorationConfig = self.config.exploration

            # 判断有无目标章节
            self.screenshot()
            scene = self.get_current_scene()
            if scene != Scene.WORLD:
                logger.warning(f'Chapter selection left world map: {scene.name}')
                return False
            # 获取当前章节名
            results = self.O_E_EXPLORATION_LEVEL_NUMBER.detect_and_ocr(self.device.image)
            text1 = [result.ocr_text for result in results]
            # https://github.com/runhey/OnmyojiAutoScript/issues/1540
            text1 = [text.replace("名", "第").replace("书", "第") for text in text1]
            # 判断当前章节有无目标章节
            result = set(text1).intersection({explorationConfig.exploration_config.exploration_level})
            # 有则跳出检测
            if self.appear(self.I_E_EXPLORATION_CLICK) or result and len(result) > 0:
                break
            if self.appear_then_click(self.I_UI_CONFIRM, interval=1):
                continue
            if self.appear_then_click(self.I_UI_CONFIRM_SAMLL, interval=1):
                continue
            self.device.click_record_clear()
            self.swipe(self.S_SWIPE_LEVEL_DOWN)
            swipeCount += 1
            debug_info = f"Swiped {swipeCount} times, current exploration level: {text1}"
            logger.info(debug_info)
            if swipeCount >= 15:
                raise GameStuckError(
                    f"Swiped too many times ({swipeCount}), seems stuck in exploration level selection"
                )
            time.sleep(1)

        # 选中对应章节
        while 1:
            self.screenshot()
            scene = self.get_current_scene()
            if scene not in (Scene.WORLD, Scene.ENTRANCE):
                logger.warning(f'Chapter selection changed to scene: {scene.name}')
                return False
            if self.appear_then_click(self.I_UI_CONFIRM, interval=1):
                continue
            if self.appear_then_click(self.I_UI_CONFIRM_SAMLL, interval=1):
                continue
            self.O_E_EXPLORATION_LEVEL_NUMBER.keyword = explorationConfig.exploration_config.exploration_level
            if self.ocr_appear_click(self.O_E_EXPLORATION_LEVEL_NUMBER):
                self.wait_until_appear(self.I_E_EXPLORATION_CLICK, wait_time=3)
            if self.appear(self.I_E_EXPLORATION_CLICK):
                break
            if self.is_in_room():
                break

        return True

    def enter_exploration_chapter(self):
        timer = Timer(12).start()
        world_frames = 0
        attempts = 0
        while True:
            self.screenshot()
            scene = self.get_current_scene()
            if scene not in (Scene.ENTRANCE, Scene.WORLD, Scene.UNKNOWN):
                return
            if scene == Scene.WORLD and self.appear(self.I_EXP_ARROW_RIGHT):
                world_frames += 1
                if world_frames >= 2:
                    logger.warning('Chapter entry returned to the world map')
                    return
            else:
                world_frames = 0
            if timer.reached():
                if scene == Scene.ENTRANCE:
                    raise GameStuckError('Exploration chapter did not open within 12 seconds')
                logger.warning('Chapter entry timed out; resuming exploration detection')
                return
            if scene == Scene.ENTRANCE and attempts < 2:
                if self.appear_then_click(self.I_E_EXPLORATION_CLICK, interval=3):
                    attempts += 1
                    # The first minitouch click may initialize its ADB channel
                    # synchronously. Start the chapter-loading timeout after
                    # the click returns so setup latency is not mistaken for a
                    # failed chapter transition.
                    timer.reset()

    # 候补：
    def enter_settings_and_do_operations(self):
        # 打开设置
        while 1:
            self.screenshot()
            if self.appear(self.I_E_OPEN_SETTINGS):
                logger.info("Open settings")
                break
            if self.is_in_battle():
                logger.warning('Opening settings failed due to now in battle')
                return
            if (self.appear_then_click(self.I_UI_CONFIRM, interval=1)
                    or self.appear_then_click(self.I_UI_CONFIRM_SAMLL, interval=1)):
                continue
            if self.click(self.C_CLICK_SETTINGS, interval=2):
                continue

        # 候补出战数量识别
        self.screenshot()
        if not self.appear(self.I_E_OPEN_SETTINGS):
            logger.warning('Opening settings failed due to now in battle')
            return
        cu, res, total = self.O_E_ALTERNATE_NUMBER.ocr(self.device.image)
        if cu >= 40:
            logger.info("Alternate number is enough")
            self.ui_click_until_disappear(self.I_E_SURE_BUTTON)
            return
        else:
            self.add_shiki()

    # 添加式神
    def add_shiki(self, screenshot=True):
        if screenshot:
            self.screenshot()
            if not self.appear(self.I_E_OPEN_SETTINGS):
                logger.warning('Opening settings failed due to now in battle')
                return

        # 先点候补式神区域，再切换稀有度，避免点击失败
        self.click(self.C_CLICK_STANDBY_TEAM)

        choose_rarity = self._config.exploration_config.choose_rarity
        rarity = ShikigamiClass.N if choose_rarity == ChooseRarity.N else ShikigamiClass.MATERIAL
        self.switch_shikigami_class(rarity)

        # 移动至未候补的狗粮
        while 1:
            # 慢一点
            time.sleep(0.5)
            self.screenshot()
            if not self.appear(self.I_E_OPEN_SETTINGS):
                logger.warning('Opening settings failed due to now in battle')
                return
            if self.appear(self.I_E_RATATE_EXSIT):
                self.swipe(self.S_SWIPE_SHIKI_TO_LEFT)
            else:
                break
        while 1:
            # 候补出战数量识别
            self.screenshot()
            if not self.appear(self.I_E_OPEN_SETTINGS):
                logger.warning('Opening settings failed due to now in battle')
                return
            cu, res, total = self.O_E_ALTERNATE_NUMBER.ocr(self.device.image)
            if cu >= 40:
                break
            self.swipe(self.S_SWIPE_SHIKI_TO_LEFT_ONE)
            # 慢一点
            time.sleep(0.5)
            self.screenshot()
            self.click(self.L_ROTATE_1)
            self.device.click_record_clear()

        self.appear_then_click(self.I_E_SURE_BUTTON)

    # 找up按钮
    def search_up_fight(self, up_type: UpType = None):
        if up_type is None:
            up_type = self._config.exploration_config.up_type
        
        # 1. 如果选择了特定的 UP 类型 (比如达摩)
        if up_type != UpType.ALL:
            match up_type:
                case UpType.EXP:
                    find_flag = self.I_UP_EXP
                case UpType.COIN:
                    find_flag = self.I_UP_COIN
                case UpType.DARUMAA:
                    find_flag = self.I_UP_DARUMA
                case _:
                    find_flag = self.I_UP_EXP
            
            # 尝试寻找 UP 图标
            if up_type == UpType.DARUMAA:
                found_up = find_flag.sift_match(
                    self.device.image,
                    min_good_matches=6,
                    max_scene_features=500,
                    ratio_threshold=0.68,
                    flann_checks=32,
                )
            else:
                found_up = self.appear(find_flag)

            if found_up:
                # 获取 UP 图标的坐标和中心点
                x, y, w, h = find_flag.roi_front
                x_center, y_center = find_flag.front_center()
                
                logger.info(f'Found up type: {up_type} at {find_flag.roi_front}')

                # 缩小搜索范围 (ROI)
                # 原来左右各扩 160-200，太宽了容易甚至把隔壁怪算进来
                # 现在改为左右各扩 50-80，强制只找垂直线附近的战斗图标
                roi_back_y = max(0, y - 300)      # 向上找300像素
                roi_back_h = y - 20 - roi_back_y  #直到UP图标上方20像素截止
                
                # 左右范围缩窄：防止误触旁边的怪
                roi_back_x = max(0, x - 60)       
                roi_back_w = min(1280, x + w + 60) - roi_back_x
                
                logger.info(f'Searching sword icon in narrowed area: {roi_back_x, roi_back_y, roi_back_w, roi_back_h}')
                
                matches = self.I_NORMAL_BATTLE_BUTTON.match_all(
                    image=self.device.image,
                    threshold=0.9,
                    roi=[roi_back_x, roi_back_y, roi_back_w, roi_back_h]
                )
                
                if matches:
                    distances = []
                    for match in matches:
                        # 这里假设 match[1], match[2] 是 x, y
                        x_match = match[1] + match[3] / 2  # 战斗图标中心 X
                        y_match = match[2] + match[4] / 2  # 战斗图标中心 Y
                        
                        # 这样能完美避开“距离很近但属于隔壁怪”的情况
                        x_diff = abs(x_center - x_match)
                        y_diff = abs(y_center - y_match)
                        weighted_distance = (x_diff * 3) + y_diff
                        
                        distances.append((weighted_distance, match))
                    
                    # 按加权距离排序，取最正对着的一个
                    distances.sort(key=lambda x: x[0], reverse=False)
                    match = distances[0][1]
                    
                    roi_front = list(match[1:])  # x,y,w,h
                    self.I_NORMAL_BATTLE_BUTTON.roi_front = roi_front
                    logger.info(f"Target locked: sword at {roi_front} (aligned with UP icon)")
                    return self.I_NORMAL_BATTLE_BUTTON
            # 没找到 UP 图标或对应战斗图标，返回 None 让外层逻辑去处理(滑动或退出)
            return None

        # 2. 如果是默认情况 (UpType.ALL)，则只要有怪就打
        self.I_NORMAL_BATTLE_BUTTON.roi_back = (0, 0, 1279, 719)
        if self.appear(self.I_NORMAL_BATTLE_BUTTON):
            return self.I_NORMAL_BATTLE_BUTTON
            
        return None

    def activate_realm_raid(self, con_scrolls, con) -> None:
        # 判断是否开启突破票检测
        if not con_scrolls.scrolls_enable:
            return
        if not (self.appear(self.I_E_EXPLORATION_CLICK) and self.appear(self.I_EXP_CREATE_TEAM)):
            return
        cu, res, total = self.O_REALM_RAID_NUMBER1.ocr(self.device.image)
        # 判断突破票数量
        if cu < con_scrolls.scrolls_threshold:
            return

        # 关闭加成
        if self.appear(self.I_RED_CLOSE):
            self.ui_click_until_disappear(self.I_RED_CLOSE)
        if self.appear(self.I_UI_CANCEL):
            self.ui_click_until_disappear(self.I_UI_CANCEL)
        if self.appear(self.I_UI_CANCEL_SAMLL):
            self.ui_click_until_disappear(self.I_UI_CANCEL_SAMLL)
        self.goto_page(page_main)
        if con.buff_gold_50_click or con.buff_gold_100_click or con.buff_exp_50_click or con.buff_exp_100_click:
            self.open_buff()
            self.gold_50(is_open=False)
            self.gold_100(is_open=False)
            self.exp_50(is_open=False)
            self.exp_100(is_open=False)
            self.close_buff()

        # 设置下次执行行时间
        logger.info("RealmRaid and Exploration  set_next_run !")
        next_run = datetime.now() + con_scrolls.scrolls_cd
        self.set_next_run(task='Exploration', success=False, finish=False, target=next_run)
        self.set_next_run(task='RealmRaid', success=False, finish=False, server=False, target=datetime.now())
        self.set_next_run(task='MemoryScrolls', success=False, finish=False, target=datetime.now())
        raise TaskEnd

    #
    def check_exit(self) -> bool:
        if self.round_limit_reached():
            return True
        self.activate_realm_raid(self._config.scrolls, self._config.exploration_config)
        return False

    def round_limit_reached(self) -> bool:
        settings = self._config.exploration_config
        if settings.limit_count_enable and 0 < settings.minions_cnt <= self.minions_cnt:
            logger.info(f'探索已完成 {self.minions_cnt} 次挑战')
            return True
        if settings.limit_time_enable and self.limit_time and datetime.now() - self.start_time >= self.limit_time:
            logger.info('探索已达到本轮时限')
            return True
        return False

    def take_over_exploration_battle(self):
        if self.check_take_over_battle(is_screenshot=False, config=self._config.general_battle_config):
            self.minions_cnt += 1

    def quit_explore(self, *, allow_force=True):
        logger.info('Quit explore')
        self.device.click_record_remove(self.S_SWIPE_BACKGROUND_RIGHT.name)
        boss_timer = Timer(15)
        boss_timer.start()
        # click_yellow_button = 0 #用于保证只点一次左上返回按钮，不要直接触发连点回到主界面
        
        while 1:
            self.screenshot()
            
            # 探索章节标题界面
            if self.appear(self.I_UI_BACK_YELLOW) and self.appear(self.I_E_EXPLORATION_CLICK):
                return True
            # 探索大世界界面
            if self.appear(self.I_CHECK_EXPLORATION) and not self.appear(self.I_E_SETTINGS_BUTTON):
                return True

            if not allow_force and self.get_current_scene() in (Scene.BATTLE_PREPARE, Scene.BATTLE_FIGHTING, Scene.REWARD):
                return False
  
            # 防止BOSS打完箱子刚落地，脚本就手快点退出了
            if self.appear_then_click(self.I_BATTLE_REWARD, interval=1.5):
                logger.info("Found battle reward during exit, picking it up.")
                boss_timer.reset()
                continue

            if boss_timer.reached():
                if not allow_force:
                    logger.warning('Could not confirm chapter exit; resuming exploration detection')
                    return False
                logger.warning('Exit timeout, force clicking back button')
                boss_timer.reset()
                self.click(self.I_UI_BACK_BLUE)
                continue

            if self.appear_then_click(self.I_E_EXIT_CONFIRM, interval=0.8):
                continue
            if self.appear(self.I_BACK_YOLLOW):
                self.screenshot()
                # https://github.com/runhey/OnmyojiAutoScript/issues/1935
                if not self.appear(self.I_BACK_YOLLOW) or self.appear(self.I_E_EXPLORATION_CLICK):
                    continue
                is_main = (
                        self.appear(self.I_E_SETTINGS_BUTTON)
                        or self.appear(self.I_E_AUTO_ROTATE_ON)
                        or self.appear(self.I_E_AUTO_ROTATE_OFF)
                )
                if is_main and self.click(self.I_BACK_YOLLOW, interval=3.5):
                    continue
            
            if self.appear(self.I_EXPLORATION_TITLE) or self.appear(self.I_CHECK_EXPLORATION):
                continue

    def _hook_special_reward(self) -> bool:
        if self.appear(self.I_STATISTICS) and not self.appear(self.I_REWARD) and not self.appear(self.I_WIN):
            if self.appear_then_click(self.I_CONFIRM_CLOSE_DIFF_SOUL):
                return True
            self.click(self.C_RANDOM_CLICK, interval=1.5)
        return False

    def fire(self, button) -> bool:
        # Revalidate the selected icon locally on fresh frames. A vanished
        # icon can mean camera movement or a different page, not battle entry.
        target = copy(button)
        target.roi_front = list(button.roi_front)
        x, y, width, height = target.roi_front
        left, top = max(0, x - 35), max(0, y - 35)
        target.roi_back = (left, top, min(1280, x + width + 35) - left,
                           min(720, y + height + 35) - top)
        timer = Timer(12).start()
        attempts = 0
        departure_frames = 0
        while True:
            self.screenshot()
            scene = self.get_current_scene()
            if scene == Scene.REWARD:
                self.collect_exploration_reward()
                return False
            if scene == Scene.EXIT_CONFIRM:
                self.appear_then_click(self.I_UI_CANCEL, interval=0.5)
                return False
            if scene in (Scene.BATTLE_PREPARE, Scene.BATTLE_FIGHTING):
                if attempts:
                    self.device.click_record_remove(button.name)
                if self.run_general_battle(self._config.general_battle_config):
                    self.minions_cnt += 1
                    return True
                return False
            if timer.reached():
                if attempts and scene == Scene.MAIN and self.appear(target, threshold=button.threshold):
                    logger.warning('Battle icon still present after entry timeout; leaving the chapter')
                    if self.quit_explore(allow_force=False):
                        self.device.click_record_remove(button.name)
                else:
                    logger.warning('Battle entry timed out; resuming exploration detection')
                return False
            if scene in (Scene.ENTRANCE, Scene.WORLD, Scene.TEAM):
                if not attempts:
                    return False
                anchor = ((scene == Scene.WORLD and self.appear(self.I_EXP_ARROW_RIGHT))
                          or (scene == Scene.ENTRANCE and self.appear(self.I_EXP_CREATE_TEAM)))
                departure_frames = departure_frames + 1 if anchor else 0
                if departure_frames >= 2:
                    logger.warning(f'Battle entry cancelled: confirmed scene {scene.name}')
                    return False
                continue
            departure_frames = 0
            if scene == Scene.UNKNOWN:
                # Battle entry animations hide all UI anchors temporarily.
                # Never invoke a page closer while the client is loading.
                continue
            if not self.appear(target, threshold=button.threshold):
                logger.info('Selected battle icon moved or disappeared; search again')
                return False
            if attempts < 2 and self.appear_then_click(target, interval=3, threshold=button.threshold):
                attempts += 1

    def recover_exploration_page(self):
        if self.is_in_prepare(False) or self.is_in_battle(False):
            return False
        current = self.get_current_page(skip_first_screenshot=True, fallback=True)
        if current is None or current.key.startswith('page_battle') or current.key == 'page_reward':
            logger.info('Page unconfirmed or battle-related; wait without returning')
            return False
        logger.warning('Exploration page lost; use navigator to return instead of blind clicking')
        self.goto_page(page_exploration, skip_first_screenshot=False, timeout=15)
        return True

    def wait_world_stable(self) -> bool:
        """
        # 打开右边箭头 and https://github.com/runhey/OnmyojiAutoScript/pull/1589/
        https://github.com/runhey/OnmyojiAutoScript/issues/1588
        @return:
        """
        timer = Timer(8).start()
        stable_frames = 0
        while not timer.reached():
            scene = self.get_current_scene(reuse_screenshot=False)
            if scene not in (Scene.WORLD, Scene.UNKNOWN):
                logger.info(f'World wait yielded to {scene.name}')
                return False
            if scene == Scene.UNKNOWN:
                stable_frames = 0
                continue
            if self.appear(self.I_EXP_ARROW_RIGHT):
                stable_frames += 1
                if stable_frames >= 2:
                    return True
                continue
            stable_frames = 0
            self.appear_then_click(self.I_EXP_ARROW_LEFT, interval=2)
        logger.warning('World map not stable after 8s; return to scene detection')
        return False


if __name__ == "__main__":
    from module.config.config import Config
    from module.device.device import Device

    config = Config('oas1')
    device = Device(config)
    t = BaseExploration(config, device)
    t.screenshot()

    # IMAGE_FILE = r"C:\Users\萌萌哒\Desktop\QQ20240818-163854.png"
    # image = load_image(IMAGE_FILE)
    # t.device.image = image
    while 1:
        # print(t.search_up_fight(UpType.EXP))
        t.screenshot()
        print(t.get_current_scene())
    from PIL import Image
    # Image.fromarray(t.device.image.astype(np.uint8)).show()
