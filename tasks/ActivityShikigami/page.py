from tasks.ActivityShikigami.assets import ActivityShikigamiAssets as asa
from tasks.GameUi.page import Page, page_main
from tasks.GlobalGame.assets import GlobalGameAssets as gga
from tasks.GameUi.assets import GameUiAssets as G
from tasks.GameUi.matcher import all_of, any_of

# 当期爬塔体力挑战页
# The event hub can show either the stamina climb entry or the boss entry.
# Requiring only the stamina entry makes boss navigation misidentify the hub.
page_climb_act = Page(any_of(asa.I_TO_BATTLE_MAIN, asa.I_BOSS_CLIMB_ENTRY))
page_climb_act.add_enter_success_hooks(
    gga.I_UI_REWARD,
    gga.I_G_IGNORE,
    gga.I_UI_CONFIRM,
    gga.I_UI_BACK_RED,
)
page_climb_act.connect(page_main, G.I_BACK_Y, key='page_climb_act->page_main')
page_main.connect(page_climb_act, asa.I_SHI, key='page_main->page_climb_act')

# 当期爬塔牌中幻境地图
page_climb_pass = Page(asa.I_PASS_MAP)
page_climb_act.connect(page_climb_pass, G.I_BACK_Y, key='page_climb_act->page_climb_pass')
page_climb_pass.connect(page_climb_act, asa.I_TO_BATTLE_MAIN, key='page_climb_pass->page_climb_act')

# Challenge pages are separate navigation destinations so an active challenge
# is accepted directly instead of being routed back through the courtyard.
page_climb_ap_challenge = Page(
    all_of(asa.I_STAMINA_TICKET, any_of(asa.I_LOCK, asa.I_UNLOCK)),
    key='page_climb_ap_challenge', name='page_climb_ap_challenge', priority=90,
)
page_climb_pass_challenge = Page(
    all_of(asa.I_SCORE_TICKET, any_of(asa.I_LOCK, asa.I_UNLOCK)),
    key='page_climb_pass_challenge', name='page_climb_pass_challenge', priority=90,
)
page_climb_ap_challenge.connect(
    page_climb_act, G.I_BACK_Y, key='page_climb_ap_challenge->page_climb_act',
)
page_climb_pass_challenge.connect(
    page_climb_pass, G.I_BACK_Y, key='page_climb_pass_challenge->page_climb_pass',
)

page_climb_boss_challenge = Page(
    asa.I_BOSS_CLIMB_TITLE,
    key='page_climb_boss_challenge', name='page_climb_boss_challenge', priority=95,
)
page_climb_act.connect(
    page_climb_boss_challenge, asa.I_BOSS_CLIMB_ENTRY,
    key='page_climb_act->page_climb_boss_challenge',
)
page_climb_boss_challenge.connect(
    page_climb_act, G.I_BACK_Y, key='page_climb_boss_challenge->page_climb_act',
)
