use super::{Action, BattleProgress, Result, SoulSettings, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{BufRead, Write};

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
    soul: SoulSettings,
    role: Role,
    soul_buff: bool,
    check_true_orochi: bool,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    Prepare,
    InBattle { screenshot: bool },
    SetSoulBuff { enabled: bool },
    SelectLayer { force_lock: bool },
    CreateTeam,
    SetTeamPrivate { private: bool },
    ConfirmTeam,
    RepeatInvite,
    PetReward,
    InRoom,
    RoomDead,
    Invite { first: bool },
    ExitRoom,
    ExitTeam,
    ExitBattle,
    RecordWait,
    ClearStuck,
    AcceptInvite,
    WaitBattle,
    TakeOverBattle,
    ResumePendingBattle,
    WildFire { click: bool },
    ScheduleTrueOrochi,
    Schedule { success: bool },
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: Settings = io.call(Action::Settings)?;
    io.switch_soul(settings.soul, true)?;
    step::<(), _, _>(io, Step::Prepare)?;
    let in_battle: bool = step(io, Step::InBattle { screenshot: true })?;
    if settings.soul_buff && !in_battle {
        soul_buff(io, true)?;
    }
    let success = match settings.role {
        Role::Alone => {
            solo(io)?;
            true
        }
        Role::Member => {
            member(io)?;
            true
        }
        Role::Leader => team(io, false)?,
        Role::Wild => team(io, true)?,
    };
    io.call::<()>(Action::Goto { page: "main" })?;
    if settings.check_true_orochi {
        io.call::<()>(Action::Goto { page: "orochi" })?;
        io.screenshot()?;
        if io.appear("I_FIND_TS")? {
            step::<(), _, _>(io, Step::ScheduleTrueOrochi)?;
        }
    }
    if settings.soul_buff {
        soul_buff(io, false)?;
    }
    step(io, Step::Schedule { success })
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::Orochi { step })
}

fn soul_buff<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, enabled: bool) -> Result {
    io.call::<()>(Action::Goto { page: "main" })?;
    io.call::<()>(Action::OpenBuff)?;
    step::<(), _, _>(io, Step::SetSoulBuff { enabled })?;
    io.call(Action::CloseBuff)
}

fn limit<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, room_required: bool) -> Result<bool> {
    #[derive(Deserialize)]
    struct Progress {
        #[serde(flatten)]
        progress: BattleProgress,
        limit_count: i64,
        limit_seconds: f64,
    }
    let status: Progress = io.call(Action::BattleProgress)?;
    for (reached, message) in [
        (status.progress.count >= status.limit_count, "Orochi count limit out"),
        (status.progress.elapsed_seconds >= status.limit_seconds, "Orochi time limit out"),
    ] {
        if reached && (!room_required || step::<bool, _, _>(io, Step::InRoom)?) {
            io.log("info", message)?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn enter<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, force_lock: bool) -> Result {
    io.call::<()>(Action::Goto { page: "orochi" })?;
    step(io, Step::SelectLayer { force_lock })
}

fn solo<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    io.log("info", "Start run alone")?;
    enter(io, false)?;
    loop {
        io.screenshot()?;
        if step::<bool, _, _>(io, Step::PetReward)?
            || step::<bool, _, _>(io, Step::ResumePendingBattle)?
            || !io.appear("I_OROCHI_FIRE")?
        {
            continue;
        }
        if limit(io, false)? {
            break;
        }
        loop {
            io.screenshot()?;
            io.appear_click("I_OROCHI_FIRE", Some(1.0))?;
            if !io.appear("I_OROCHI_FIRE")? {
                io.call::<()>(Action::GeneralBattle)?;
                break;
            }
        }
    }
    loop {
        io.screenshot()?;
        if !io.appear("I_FORM_TEAM")? {
            return Ok(());
        }
        io.appear_click("I_UI_BACK_YELLOW", Some(1.0))?;
    }
}

fn member<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    io.log("info", "Start run member")?;
    step::<(), _, _>(io, Step::RecordWait)?;
    loop {
        io.screenshot()?;
        if step::<bool, _, _>(io, Step::PetReward)? {
            continue;
        }
        if limit(io, false)? {
            break;
        }
        if step::<bool, _, _>(io, Step::AcceptInvite)? {
            continue;
        }
        if step::<bool, _, _>(io, Step::InRoom)? {
            step::<(), _, _>(io, Step::ClearStuck)?;
            if !step::<bool, _, _>(io, Step::WaitBattle)? {
                break;
            }
            io.call::<()>(Action::GeneralBattle)?;
        } else {
            step::<bool, _, _>(io, Step::TakeOverBattle)?;
        }
    }
    while !io.appear("I_CHECK_MAIN")? && !io.appear("I_CHECK_EXPLORATION")? {
        step::<(), _, _>(io, Step::ExitRoom)?;
        step::<(), _, _>(io, Step::ExitBattle)?;
    }
    Ok(())
}

fn team<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, wild: bool) -> Result<bool> {
    io.log("info", if wild { "Start run wild" } else { "Start run leader" })?;
    if !wild || !step::<bool, _, _>(io, Step::InBattle { screenshot: true })? {
        enter(io, !wild)?;
        io.log("info", "Create team")?;
        loop {
            io.screenshot()?;
            if io.appear("I_CHECK_TEAM")? {
                break;
            }
            io.appear_click("I_FORM_TEAM", Some(1.0))?;
        }
        step::<(), _, _>(io, Step::CreateTeam)?;
        step::<(), _, _>(io, Step::SetTeamPrivate { private: !wild })?;
        step::<(), _, _>(io, Step::ConfirmTeam)?;
    }
    let mut first = true;
    let success = loop {
        io.screenshot()?;
        if step::<bool, _, _>(io, Step::RepeatInvite)? || step::<bool, _, _>(io, Step::PetReward)? {
            continue;
        }
        if limit(io, true)? {
            break true;
        }
        if !step::<bool, _, _>(io, Step::InRoom)? {
            if step::<bool, _, _>(io, Step::RoomDead)? {
                io.log("warning", "Orochi task failed")?;
                break false;
            }
            continue;
        }
        if wild {
            wild_challenge(io)?;
        } else {
            if !step::<bool, _, _>(io, Step::Invite { first })? {
                io.log("warning", "Invite failed and exit this orochi task")?;
                break false;
            }
            first = false;
            io.call::<()>(Action::GeneralBattle)?;
        }
    };
    step::<(), _, _>(io, Step::ExitRoom)?;
    step::<(), _, _>(io, Step::ExitTeam)?;
    Ok(success)
}

fn wild_challenge<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    io.log("info", "Wait for starting")?;
    loop {
        io.screenshot()?;
        if !step::<bool, _, _>(io, Step::InBattle { screenshot: false })? {
            if !step::<bool, _, _>(io, Step::InRoom)? && step::<bool, _, _>(io, Step::RoomDead)? {
                return Ok(());
            }
            if !step::<bool, _, _>(io, Step::WildFire { click: true })? {
                continue;
            }
        }
        io.screenshot()?;
        if !step::<bool, _, _>(io, Step::WildFire { click: false })? {
            return io.call(Action::GeneralBattle);
        }
    }
}
