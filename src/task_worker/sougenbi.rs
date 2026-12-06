use super::{Action, BattleProgress, Result, SoulSettings, TaskIo};
use serde::Deserialize;
use std::{io::{BufRead, Write}, thread, time::Duration};

#[derive(Deserialize)]
enum Stage {
    #[serde(rename = "贪")]
    Greed,
    #[serde(rename = "嗔")]
    Anger,
    #[serde(rename = "痴")]
    Foolery,
}

#[derive(Deserialize)]
struct Settings {
    stage: Stage,
    limit_seconds: Option<u32>,
    limit_count: Option<i64>,
    lock_team: bool,
    buff_enable: bool,
    buffs: [bool; 4],
    soul: SoulSettings,
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: Settings = io.call(Action::Settings)?;
    io.call::<()>(Action::BattleLimits { seconds: settings.limit_seconds })?;
    if settings.buff_enable {
        set_buffs(io, settings.buffs, true)?;
    }
    io.switch_soul(settings.soul, true)?;
    io.call::<()>(Action::Goto { page: "soul_zones" })?;
    loop {
        io.screenshot()?;
        if io.appear("I_S_CHECK_SOUGENBI")? {
            break;
        }
        io.appear_click("I_S_SOUGENBI", Some(1.0))?;
    }
    io.log("info", "Click sougenbi in soul zones")?;
    thread::sleep(Duration::from_millis(500));
    let (selected, select, ticket_rule) = match settings.stage {
        Stage::Greed => ("I_S_FIRE_GREED", "C_C_GREED", "O_S_GREED"),
        Stage::Anger => ("I_S_FIRE_ANGER", "C_C_ANGER", "O_S_ANGER"),
        Stage::Foolery => ("I_S_FIRE_FOOLERY", "C_C_FOOLERY", "O_S_FOOLERY"),
    };
    io.call::<()>(Action::CheckLock { locked: settings.lock_team, lock: "I_S_TEAM_LOCK", unlock: "I_S_TEAM_UNLOCK" })?;
    loop {
        io.screenshot()?;
        if io.appear(selected)? {
            break;
        }
        io.call::<()>(Action::Click { rule: select, interval: 0.5 })?;
    }
    loop {
        io.screenshot()?;
        if !io.appear("I_S_CHECK_SOUGENBI")? {
            continue;
        }
        let progress: BattleProgress = io.call(Action::BattleProgress)?;
        if settings.limit_count.is_some_and(|limit| progress.count >= limit) {
            io.log("info", "Sougenbi count limit out")?;
            break;
        }
        if settings.limit_seconds.is_some_and(|limit| progress.elapsed_seconds >= f64::from(limit)) {
            io.log("info", "Sougenbi time limit out")?;
            break;
        }
        if io.call::<i64>(Action::ReadTicket { rule: ticket_rule })? == 0 {
            break;
        }
        loop {
            io.screenshot()?;
            io.appear_click("I_S_FIRE", Some(1.0))?;
            if !io.appear("I_S_FIRE")? {
                io.call::<()>(Action::GeneralBattle)?;
                break;
            }
        }
    }
    loop {
        io.screenshot()?;
        if io.appear("I_CHECK_EXPLORATION")? {
            break;
        }
        io.appear_click("I_UI_BACK_YELLOW", Some(1.0))?;
    }
    io.log("info", "Back to exploration")?;
    if settings.buff_enable {
        set_buffs(io, settings.buffs, false)?;
    }
    io.call(Action::Schedule { finish: true })
}

fn set_buffs<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, buffs: [bool; 4], enabled: bool) -> Result {
    io.call::<()>(Action::Goto { page: "main" })?;
    io.call::<()>(Action::OpenBuff)?;
    for (buff, selected) in ["gold_50", "gold_100", "exp_50", "exp_100"].into_iter().zip(buffs) {
        if selected {
            io.call::<()>(Action::SetBuff { buff, enabled })?;
        }
    }
    io.call(Action::CloseBuff)
}
