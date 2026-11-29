use super::{Action, BattleProgress, Result, SoulSettings, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{BufRead, Write};

#[derive(Deserialize)]
enum OnFailure {
    Continue,
    Refresh,
    Exit,
}

#[derive(Deserialize)]
struct Settings {
    soul: SoulSettings,
    lock: bool,
    minimum_tickets: i64,
    count: i64,
    exit_four: bool,
    three_refresh: bool,
    on_failure: OnFailure,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    ResumeResult,
    Lock { locked: bool },
    IsFrog,
    CheckTicket { minimum: i64 },
    FindTarget,
    RetreatFour,
    Fight { frog_event: bool },
    WaitForReturn,
    ClaimReward,
    HasThreeWins,
    Refresh,
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::RealmRaid { step })
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: Settings = io.call(Action::Settings)?;
    step::<(), _, _>(io, Step::ResumeResult)?;
    io.switch_soul(settings.soul, true)?;
    io.call::<()>(Action::Goto { page: "realm_raid" })?;
    io.screenshot()?;
    if io.appear("I_FROG_RAID")? {
        loop {
            io.screenshot()?;
            if !io.appear("I_FROG_RAID")? {
                break;
            }
            io.appear_click("I_FROG_RAID", Some(1.0))?;
        }
    }
    step::<(), _, _>(io, Step::Lock { locked: settings.lock })?;
    let frog_event: bool = step(io, Step::IsFrog)?;
    if frog_event {
        io.log("info", "Frog raid")?;
    }
    let success = loop {
        io.screenshot()?;
        if io.appear("I_UI_CONFIRM")? {
            io.appear_click("I_UI_CONFIRM", Some(1.5))?;
            continue;
        }
        if !step::<bool, _, _>(io, Step::CheckTicket { minimum: settings.minimum_tickets })? {
            break true;
        }
        let progress: BattleProgress = io.call(Action::BattleProgress)?;
        if progress.count >= settings.count {
            io.log("info", "RealmRaid count limit out")?;
            break true;
        }
        let index: Option<i64> = step(io, Step::FindTarget)?;
        let Some(index) = index else {
            if matches!(settings.on_failure, OnFailure::Continue) {
                if step::<bool, _, _>(io, Step::Refresh)? {
                    continue;
                }
            } else if io.appear("I_UI_CONFIRM")? {
                io.appear_click("I_UI_CONFIRM", Some(2.0))?;
            }
            break false;
        };
        if index == 1 && settings.exit_four && !step::<bool, _, _>(io, Step::RetreatFour)? {
            continue;
        }
        let won: bool = step(io, Step::Fight { frog_event })?;
        if !io.appear("I_BACK_RED")? && !io.appear("I_SOUL_RAID")? {
            step::<(), _, _>(io, Step::WaitForReturn)?;
        }
        if step::<bool, _, _>(io, Step::ClaimReward)? {
            io.log("info", "Rewards of three wins")?;
            continue;
        }
        let refresh_after_wins = settings.three_refresh && step::<bool, _, _>(io, Step::HasThreeWins)?;
        if refresh_after_wins || (!won && matches!(settings.on_failure, OnFailure::Refresh)) {
            if step::<bool, _, _>(io, Step::Refresh)? {
                continue;
            }
            break false;
        }
        if !won && matches!(settings.on_failure, OnFailure::Exit) {
            break true;
        }
    };
    io.ui_click("I_BACK_RED", "I_CHECK_EXPLORATION", None)?;
    io.call::<()>(Action::Goto { page: "main" })?;
    io.call(Action::SetSchedule { success, finish: Some(true) })
}
