use super::{Action, BattleProgress, Result, SoulSettings, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dungeon {
    FallenSun,
    EternitySea,
    OtherWorldTwilight,
    EvoZone,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    Alone,
    Leader,
    Member,
    Wild,
}

#[derive(Deserialize)]
struct Settings {
    role: Role,
    souls: Vec<SoulSettings>,
    lock: bool,
    buff: bool,
    count: Option<i64>,
    seconds: Option<f64>,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    SetLimits,
    Enter,
    SelectLayer,
    Lock { locked: bool },
    RequireLock,
    GotoTwilight,
    CurrentPage,
    CreateRoom,
    MakePrivate,
    ConfirmRoom,
    RepeatInvite,
    PetReward,
    InRoom { screenshot: bool },
    RoomDead,
    Invite { first: bool },
    ExitRoom,
    ExitTeam,
    ExitBattle,
    WaitRoomStable,
    BackToSoulZones,
    WatchBattle,
    ClearStuck,
    AcceptInvite,
    WaitBattle,
    TakeOver,
    InBattle,
    Sleep { seconds: f64 },
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, command: &str) -> Result {
    let dungeon = match command {
        "FallenSun" => Dungeon::FallenSun,
        "EternitySea" => Dungeon::EternitySea,
        "OtherWorldTwilight" => Dungeon::OtherWorldTwilight,
        "EvoZone" => Dungeon::EvoZone,
        _ => return Err(format!("Unknown dungeon: {command}").into()),
    };
    let mut settings: Settings = io.call(Action::Settings)?;
    if dungeon == Dungeon::EvoZone {
        step::<(), _, _>(io, Step::SetLimits)?;
    }
    for soul in std::mem::take(&mut settings.souls) {
        io.switch_soul(soul, true)?;
    }
    if dungeon == Dungeon::FallenSun {
        step::<(), _, _>(io, Step::SetLimits)?;
    }
    if dungeon == Dungeon::EvoZone {
        main_page(io)?;
        if settings.buff {
            awake_buff(io, true)?;
        }
    }

    let success = match settings.role {
        Role::Leader => leader(io, dungeon, &settings)?,
        Role::Member => {
            member(io, dungeon, &settings)?;
            true
        }
        Role::Alone => {
            solo(io, dungeon, &settings)?;
            true
        }
        Role::Wild => {
            io.log("error", "Wild mode is not implemented")?;
            true
        }
    };
    if matches!(dungeon, Dungeon::OtherWorldTwilight | Dungeon::EternitySea) {
        main_page(io)?;
    }
    if settings.buff {
        awake_buff(io, false)?;
    }
    io.call(Action::SetSchedule {
        success,
        finish: Some(success || dungeon == Dungeon::OtherWorldTwilight),
    })
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::Dungeon { step })
}

fn main_page<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    io.call(Action::Goto { page: "main" })
}

fn awake_buff<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, enabled: bool) -> Result {
    io.call::<()>(Action::OpenBuff)?;
    io.call::<()>(Action::SetBuff { buff: "awake", enabled })?;
    io.call(Action::CloseBuff)
}

fn enter<R: BufRead, W: Write>(
    io: &mut TaskIo<R, W>, dungeon: Dungeon, settings: &Settings, solo: bool,
) -> Result {
    if dungeon == Dungeon::OtherWorldTwilight {
        step::<(), _, _>(io, Step::GotoTwilight)?;
    } else {
        let page = if dungeon == Dungeon::EvoZone { "awake_zones" } else { "soul_zones" };
        io.call::<()>(Action::Goto { page })?;
        step::<(), _, _>(io, Step::Enter)?;
        if dungeon == Dungeon::EternitySea && solo {
            if !settings.lock {
                return step(io, Step::RequireLock);
            }
            return Ok(());
        }
        step::<(), _, _>(io, Step::SelectLayer)?;
    }
    step(io, Step::Lock { locked: settings.lock })
}

fn reached_limit<R: BufRead, W: Write>(
    io: &mut TaskIo<R, W>, settings: &Settings, room_check: Option<bool>,
) -> Result<bool> {
    let status: BattleProgress = io.call(Action::BattleProgress)?;
    for (reached, message) in [
        (settings.count.is_some_and(|limit| status.count >= limit), "Count limit out"),
        (settings.seconds.is_some_and(|limit| status.elapsed_seconds >= limit), "Time limit out"),
    ] {
        if reached {
            if let Some(screenshot) = room_check {
                if !step::<bool, _, _>(io, Step::InRoom { screenshot })? {
                    continue;
                }
            }
            io.log("info", message)?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn pet_rewards(dungeon: Dungeon) -> bool {
    matches!(dungeon, Dungeon::FallenSun | Dungeon::EvoZone)
}

fn leader<R: BufRead, W: Write>(
    io: &mut TaskIo<R, W>, dungeon: Dungeon, settings: &Settings,
) -> Result<bool> {
    io.log("info", "Start run leader")?;
    enter(io, dungeon, settings, false)?;
    io.log("info", "Create team")?;
    let twilight = dungeon == Dungeon::OtherWorldTwilight;
    if twilight {
        io.ui_click("I_OWT_TEAM", "I_CHECK_TEAM", Some(1.0))?;
    } else {
        loop {
            io.screenshot()?;
            if io.appear("I_CHECK_TEAM")? {
                break;
            }
            io.appear_click("I_FORM_TEAM", Some(1.0))?;
        }
    }
    if !step::<bool, _, _>(io, Step::CreateRoom)? && twilight {
        io.log("warning", "Create room failed")?;
        return Ok(false);
    }
    step::<(), _, _>(io, Step::MakePrivate)?;
    if !step::<bool, _, _>(io, Step::ConfirmRoom)? && twilight {
        io.log("warning", "Create ensure failed")?;
        return Ok(false);
    }
    let mut first = true;
    let success = loop {
        io.screenshot()?;
        if step::<bool, _, _>(io, Step::RepeatInvite)?
            || (pet_rewards(dungeon) && step::<bool, _, _>(io, Step::PetReward)?)
        {
            continue;
        }
        let room_check = (dungeon != Dungeon::EternitySea).then_some(true);
        if reached_limit(io, settings, room_check)? {
            break true;
        }
        if !step::<bool, _, _>(io, Step::InRoom { screenshot: !twilight })? {
            if step::<bool, _, _>(io, Step::RoomDead)? {
                io.log("warning", "Task failed")?;
                break false;
            }
            continue;
        }
        if !step::<bool, _, _>(io, Step::Invite { first })? {
            io.log("warning", "Invite failed and exit this task")?;
            break false;
        }
        first = false;
        io.call::<()>(Action::GeneralBattle)?;
    };
    if dungeon == Dungeon::EternitySea {
        step::<(), _, _>(io, Step::WaitRoomStable)?;
    }
    step::<(), _, _>(io, Step::ExitRoom)?;
    step::<(), _, _>(io, Step::ExitTeam)?;
    if dungeon == Dungeon::EternitySea {
        step::<(), _, _>(io, Step::BackToSoulZones)?;
    }
    if matches!(dungeon, Dungeon::EternitySea | Dungeon::EvoZone) {
        main_page(io)?;
    }
    Ok(success)
}

fn member<R: BufRead, W: Write>(
    io: &mut TaskIo<R, W>, dungeon: Dungeon, settings: &Settings,
) -> Result {
    io.log("info", "Start run member")?;
    let twilight = dungeon == Dungeon::OtherWorldTwilight;
    if twilight {
        main_page(io)?;
    } else if dungeon == Dungeon::EternitySea {
        enter(io, dungeon, settings, false)?;
    }
    step::<(), _, _>(io, Step::WatchBattle)?;
    loop {
        io.screenshot()?;
        if pet_rewards(dungeon) && step::<bool, _, _>(io, Step::PetReward)? {
            continue;
        }
        if reached_limit(io, settings, None)? {
            break;
        }
        if step::<bool, _, _>(io, Step::AcceptInvite)? {
            continue;
        }
        let in_room: bool = step(io, Step::InRoom { screenshot: !twilight })?;
        if in_room {
            step::<(), _, _>(io, Step::ClearStuck)?;
            if !step::<bool, _, _>(io, Step::WaitBattle)? {
                break;
            }
            io.call::<()>(Action::GeneralBattle)?;
        }
        if twilight {
            if step::<bool, _, _>(io, Step::InBattle)? {
                io.call::<()>(Action::GeneralBattle)?;
            }
        } else if !in_room {
            step::<bool, _, _>(io, Step::TakeOver)?;
        }
    }
    let (home, zone) = if twilight {
        ("I_CHECK_MAIN", "I_OWT_FIRE")
    } else {
        ("I_GI_HOME", "I_GI_EXPLORE")
    };
    while !io.appear(home)? && !io.appear(zone)? {
        step::<(), _, _>(io, Step::ExitRoom)?;
        step::<(), _, _>(io, Step::ExitBattle)?;
    }
    if matches!(dungeon, Dungeon::EternitySea | Dungeon::EvoZone) {
        main_page(io)?;
    }
    Ok(())
}

fn solo<R: BufRead, W: Write>(
    io: &mut TaskIo<R, W>, dungeon: Dungeon, settings: &Settings,
) -> Result {
    io.log("info", "Start run alone")?;
    enter(io, dungeon, settings, true)?;
    let fire = match dungeon {
        Dungeon::FallenSun => "I_FALLEN_SUN_FIRE",
        Dungeon::EternitySea => "I_ETERNITY_SEA_FIRE",
        Dungeon::EvoZone => "I_EVOZONE_FIRE",
        Dungeon::OtherWorldTwilight => return twilight_solo(io, settings),
    };
    loop {
        io.screenshot()?;
        if pet_rewards(dungeon) && step::<bool, _, _>(io, Step::PetReward)? {
            continue;
        }
        if dungeon == Dungeon::EternitySea {
            io.screenshot()?;
        }
        if !io.appear(fire)? {
            continue;
        }
        if reached_limit(io, settings, None)? {
            break;
        }
        loop {
            io.screenshot()?;
            io.appear_click(fire, Some(1.0))?;
            if !io.appear(fire)? {
                io.call::<()>(Action::GeneralBattle)?;
                break;
            }
        }
    }
    if dungeon == Dungeon::EternitySea {
        return Ok(());
    }
    loop {
        io.screenshot()?;
        if !io.appear("I_FORM_TEAM")? {
            break;
        }
        if dungeon == Dungeon::EvoZone {
            io.appear_click("I_BACK_Y", Some(1.0))?;
        } else if !io.appear_click("I_UI_BACK_BLUE", Some(2.0))? {
            io.appear_click("I_UI_BACK_YELLOW", Some(2.0))?;
        }
    }
    if dungeon == Dungeon::EvoZone {
        main_page(io)?;
    }
    Ok(())
}

fn twilight_solo<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, settings: &Settings) -> Result {
    let mut unknown_since = None;
    while !reached_limit(io, settings, None)? {
        io.screenshot()?;
        let page: Option<String> = step(io, Step::CurrentPage)?;
        match page.as_deref() {
            None => step::<(), _, _>(io, Step::Sleep { seconds: 0.5 })?,
            Some("dungeon") => {
                unknown_since = None;
                io.appear_click("I_OWT_FIRE", Some(1.2))?;
            }
            Some("battle") => {
                unknown_since = None;
                io.call::<()>(Action::GeneralBattle)?;
            }
            Some(_) => {
                let started = unknown_since.get_or_insert_with(Instant::now);
                if started.elapsed() >= Duration::from_secs(10) {
                    io.log("warning", "Unknown page, goto page_owt")?;
                    step::<(), _, _>(io, Step::GotoTwilight)?;
                    unknown_since = None;
                }
            }
        }
    }
    Ok(())
}
