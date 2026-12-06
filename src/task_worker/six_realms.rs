use super::{Action, BattleProgress, Result, SoulSettings, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{BufRead, Write};

#[derive(Deserialize)]
struct Settings {
    soul: SoulSettings,
    count: Option<i64>,
    seconds: Option<f64>,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    Start,
    WaitAnimateStable,
    InMain,
    Decide { prefer_store: bool },
    SkillLevel,
    ActivateStore,
    BossLock,
    BossBattle,
    EnterIsland,
    IslandName,
    Visit { island: u32 },
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::MoonSea { step })
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: Settings = io.call(Action::Settings)?;
    io.switch_soul(settings.soul, true)?;
    io.call::<()>(Action::Goto { page: "six_gates" })?;
    for completed in 0.. {
        if settings.count.is_some_and(|limit| completed >= limit) {
            io.log("info", "Run out of count, exit")?;
            break;
        }
        let progress: BattleProgress = io.call(Action::BattleProgress)?;
        if settings.seconds.is_some_and(|limit| progress.elapsed_seconds >= limit) {
            io.log("info", "Run out of time, exit")?;
            break;
        }
        moon_sea(io)?;
    }
    io.log("info", "Exit Moon Sea")?;
    io.ui_click("I_BACK_EXIT", "I_CHECK_SIX_GATES", None)?;
    loop {
        io.screenshot()?;
        if io.appear("I_CHECK_EXPLORATION")? || io.appear("I_CHECK_MAIN")? {
            break;
        }
        io.appear_click("I_BACK_EXIT", Some(2.0))?;
    }
    io.call(Action::Schedule { finish: true })
}

fn moon_sea<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    step::<(), _, _>(io, Step::Start)?;
    step::<(), _, _>(io, Step::WaitAnimateStable)?;
    loop {
        io.screenshot()?;
        if !step::<bool, _, _>(io, Step::InMain)? {
            continue;
        }
        let (mut island, distance): (u32, i64) = step(io, Step::Decide { prefer_store: false })?;
        if distance == 1 && island != 106 && step::<i64, _, _>(io, Step::SkillLevel)? < 5 {
            if io.appear("I_M_STORE")? {
                io.log("info", "There have no money to active store at the last island")?;
            } else {
                step::<(), _, _>(io, Step::ActivateStore)?;
                step::<(), _, _>(io, Step::WaitAnimateStable)?;
                (island, _) = step::<(u32, i64), _, _>(io, Step::Decide { prefer_store: true })?;
            }
        }
        if island == 106 {
            step::<(), _, _>(io, Step::BossLock)?;
            if step::<bool, _, _>(io, Step::BossBattle)? {
                return Ok(());
            }
            continue;
        }
        step::<(), _, _>(io, Step::EnterIsland)?;
        let island = step(io, Step::IslandName)?;
        if (101..=105).contains(&island) {
            step::<(), _, _>(io, Step::Visit { island })?;
        }
        step::<(), _, _>(io, Step::WaitAnimateStable)?;
    }
}
