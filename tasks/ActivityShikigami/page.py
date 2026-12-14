from tasks.ActivityShikigami.assets import ActivityShikigamiAssets as asa
from tasks.GameUi.page import Page, page_main
from tasks.GlobalGame.assets import GlobalGameAssets as gga
from tasks.GameUi.assets import GameUiAssets as G
from tasks.Component.RightActivity.assets import RightActivityAssets as RAA

# 当期爬塔体力挑战页
page_climb_act = Page(asa.I_TO_BATTLE_MAIN)
page_climb_act.add_enter_success_hooks(
    gga.I_UI_REWARD,
    gga.I_G_IGNORE,
    gga.I_UI_CONFIRM,
    gga.I_UI_BACK_RED,
)
page_climb_act.connect(page_main, G.I_BACK_Y, key='page_climb_act->page_main')
page_main.connect(page_climb_act, [asa.I_SHI, RAA.I_TOGGLE_BUTTON], key='page_main->page_climb_act')

# 当期爬塔牌中幻境地图
page_climb_pass = Page(asa.I_PASS_MAP)
page_climb_act.connect(page_climb_pass, G.I_BACK_Y, key='page_climb_act->page_climb_pass')
page_climb_pass.connect(page_climb_act, asa.I_TO_BATTLE_MAIN, key='page_climb_pass->page_climb_act')
