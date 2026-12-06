use super::{Action, Result, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    io::{BufRead, Write},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Role {
    Alone,
    Leader,
    Member,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Scene {
    World,
    Entrance,
    Team,
    Main,
    Reward,
    BattlePrepare,
    BattleFighting,
    Unknown,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    Scene,
    SafeClick,
    Prepare,
    InitTimers { member: bool },
    ResetSearch { reset_swipe: bool, clear_click: bool },
    WorldStable,
    CheckExit,
    RoundLimit,
    DismissExitPrompt,
    OpenLevel,
    InRoom,
    WaitTeam,
    FireReady,
    StartTeam,
    Invite,
    AcceptInvite,
    InitializeMap { solo: bool },
    Treasure,
    PaperDoll,
    MateLeft,
    FindFight,
    Fight { boss: bool },
    SearchNextArea,
    CollectReward,
    TakeOverBattle,
    RecoverPage,
    Finish,
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::Exploration { step })
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let role: Role = io.call(Action::Settings)?;
    io.log("section", "exploration")?;
    let mut clicks = 0;
    loop {
        io.screenshot()?;
        if step::<Scene, _, _>(io, Step::Scene)? != Scene::Unknown {
            break;
        }
        if clicks >= 2 {
            step::<(), _, _>(io, Step::Prepare)?;
            break;
        }
        io.log("warning", "Unknown scene, random click")?;
        if step::<bool, _, _>(io, Step::SafeClick)? {
            clicks += 1;
        }
    }

    let member = role == Role::Member;
    let solo = role == Role::Alone;
    let leader = role == Role::Leader;
    io.log("section", if solo { "solo" } else if leader { "leader" } else { "member" })?;
    step::<(), _, _>(io, Step::InitTimers { member })?;
    let mut known_scene_at = Instant::now();
    let mut wait_for_invite = None::<Instant>;
    let mut map_initialized = false;
    loop {
        io.screenshot()?;
        let scene: Scene = step(io, Step::Scene)?;
        if scene != Scene::Unknown {
            known_scene_at = Instant::now();
        }
        if matches!(scene, Scene::Entrance | Scene::Main | Scene::Team)
            && step::<bool, _, _>(io, Step::RoundLimit)?
        {
            break;
        }
        match scene {
            Scene::World => {
                if !member {
                    map_initialized = false;
                    reset_search(io, true, true)?;
                }
                if !step::<bool, _, _>(io, Step::WorldStable)? {
                    continue;
                }
                if step::<bool, _, _>(io, Step::CheckExit)? {
                    if leader {
                        step::<(), _, _>(io, Step::DismissExitPrompt)?;
                    }
                    break;
                }
                if member {
                    if step::<bool, _, _>(io, Step::AcceptInvite)? {
                        wait_for_invite = None;
                    } else if wait_for_invite.is_some_and(|start| start.elapsed() > Duration::from_secs(50)) {
                        io.log("warning", "Wait timer reached")?;
                        break;
                    }
                } else if leader && io.appear("I_UI_CONFIRM")? {
                    io.call::<()>(Action::ClickUntilDisappears { rule: "I_UI_CONFIRM" })?;
                } else {
                    step::<(), _, _>(io, Step::OpenLevel)?;
                }
            }
            Scene::Entrance => {
                if member {
                    io.ui_click("I_UI_BACK_YELLOW", "I_CHECK_EXPLORATION", None)?;
                    continue;
                }
                map_initialized = false;
                reset_search(io, true, true)?;
                if solo {
                    if step::<bool, _, _>(io, Step::CheckExit)? {
                        break;
                    }
                    io.ui_click("I_E_EXPLORATION_CLICK", "I_E_SETTINGS_BUTTON", None)?;
                } else {
                    create_team(io)?;
                }
            }
            Scene::Team if leader => {
                map_initialized = false;
                reset_search(io, true, false)?;
                step::<(), _, _>(io, Step::WaitTeam)?;
                if step::<bool, _, _>(io, Step::FireReady)? && !io.appear("I_ADD_2")? {
                    step::<(), _, _>(io, Step::StartTeam)?;
                } else if !(io.appear("I_ADD_2")? && step::<bool, _, _>(io, Step::Invite)?) {
                    leave_failed_team(io)?;
                    break;
                }
            }
            Scene::Main => {
                if !map_initialized {
                    step::<(), _, _>(io, Step::InitializeMap { solo })?;
                    map_initialized = true;
                    if !member {
                        reset_search(io, true, false)?;
                    }
                    continue;
                }
                if step::<bool, _, _>(io, Step::Treasure)?
                    || (!member && (io.appear_click("I_UI_CONFIRM", Some(1.0))?
                        || io.appear_click("I_UI_CONFIRM_SAMLL", Some(1.0))?))
                    || (io.appear("I_BATTLE_REWARD")? && step::<bool, _, _>(io, Step::PaperDoll)?)
                {
                    if !member {
                        reset_search(io, false, false)?;
                    }
                    continue;
                }
                if !solo && step::<bool, _, _>(io, Step::MateLeft)? {
                    if member {
                        wait_for_invite = Some(Instant::now());
                    } else {
                        reset_search(io, false, false)?;
                    }
                    continue;
                }
                if !member {
                    let boss = io.appear("I_BOSS_BATTLE_BUTTON")?;
                    if boss || step::<bool, _, _>(io, Step::FindFight)? {
                        reset_search(io, false, true)?;
                        step::<(), _, _>(io, Step::Fight { boss })?;
                    } else {
                        step::<(), _, _>(io, Step::SearchNextArea)?;
                    }
                }
            }
            Scene::Reward => step::<(), _, _>(io, Step::CollectReward)?,
            Scene::BattlePrepare | Scene::BattleFighting => step::<(), _, _>(io, Step::TakeOverBattle)?,
            Scene::Unknown if solo && known_scene_at.elapsed() > Duration::from_secs(5) => {
                step::<(), _, _>(io, Step::RecoverPage)?;
                map_initialized = false;
                known_scene_at = Instant::now();
            }
            _ => {}
        }
    }
    step(io, Step::Finish)
}

fn reset_search<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, reset_swipe: bool, clear_click: bool) -> Result {
    step(io, Step::ResetSearch { reset_swipe, clear_click })
}

fn create_team<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    loop {
        io.screenshot()?;
        if step::<bool, _, _>(io, Step::InRoom)? {
            return Ok(());
        }
        if io.appear_click("I_ENSURE_PRIVATE_FALSE", Some(0.5))?
            || io.appear_click("I_ENSURE_PRIVATE_FALSE_2", Some(0.5))?
            || io.appear_click("I_EXP_CREATE_ENSURE", Some(2.0))?
        {
            continue;
        }
        io.appear_click("I_EXP_CREATE_TEAM", Some(1.0))?;
    }
}

fn leave_failed_team<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    io.log("warning", "Invite failed, quit")?;
    loop {
        io.screenshot()?;
        if io.appear("I_CHECK_EXPLORATION")? {
            return Ok(());
        }
        if !io.appear_click("I_UI_CONFIRM", Some(0.5))? && !io.appear_click("I_UI_BACK_RED", Some(0.7))? {
            io.appear_click("I_UI_BACK_YELLOW", Some(1.0))?;
        }
    }
}
