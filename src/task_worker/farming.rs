use super::{Action, BattleProgress, Result, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{BufRead, Write};

#[derive(Deserialize)]
struct Limits {
    count: Option<i64>,
    seconds: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    Alone,
    Leader,
    Member,
    Handoff1,
    Handoff2,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    HeroPrepare,
    HeroGoto,
    HeroLock,
    HeroCanRun,
    HeroEnter,
    HeroSuccess,
    HyakkiSwitchOnmyoji,
    HyakkiOne,
    HyakkiProgress { count: i64 },
    BondlingMoney,
    BondlingSwitchSoul,
    BondlingSelectArea,
    BondlingSetCount { limit: Option<i64> },
    BondlingRequireSolo,
    BondlingSearch,
    BondlingMember,
    BondlingInSearch { screenshot: bool },
    BondlingInCatch,
    BondlingSelectStone { index: u8 },
    BondlingUseStone { enabled: bool },
    BondlingSearchBatch,
    BondlingSwitchCaptureSoul,
    BondlingCaptureSettings,
    BondlingCatch,
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::Farming { step })
}

pub(super) fn hero_test<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let limits: Limits = io.call(Action::Settings)?;
    step::<(), _, _>(io, Step::HeroPrepare)?;
    step::<(), _, _>(io, Step::HeroGoto)?;
    step::<(), _, _>(io, Step::HeroLock)?;
    loop {
        let progress: BattleProgress = io.call(Action::BattleProgress)?;
        if limits.seconds.is_some_and(|seconds| progress.elapsed_seconds > seconds) {
            io.log("info", "Time out")?;
            break;
        }
        if limits.count.is_some_and(|limit| progress.count >= limit) {
            io.log("info", "Count out")?;
            break;
        }
        step::<(), _, _>(io, Step::HeroGoto)?;
        if !step::<bool, _, _>(io, Step::HeroCanRun)? || !step::<bool, _, _>(io, Step::HeroEnter)? {
            break;
        }
        io.call::<()>(Action::GeneralBattle)?;
    }
    let success = step(io, Step::HeroSuccess)?;
    io.call(Action::SetSchedule { success, finish: None })
}

pub(super) fn hyakkiyakou<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let limits: Limits = io.call(Action::Settings)?;
    io.call::<()>(Action::Goto { page: "onmyodo" })?;
    step::<(), _, _>(io, Step::HyakkiSwitchOnmyoji)?;
    io.call::<()>(Action::Goto { page: "hyakkiyakou" })?;
    for count in 0.. {
        if limits.count.is_some_and(|limit| count >= limit) {
            io.log("info", "Hyakkiyakou count limit out")?;
            break;
        }
        let progress: BattleProgress = io.call(Action::BattleProgress)?;
        if limits.seconds.is_some_and(|seconds| progress.elapsed_seconds >= seconds) {
            io.log("info", "Hyakkiyakou time limit out")?;
            break;
        }
        step::<(), _, _>(io, Step::HyakkiOne)?;
        step::<(), _, _>(io, Step::HyakkiProgress { count: count + 1 })?;
    }
    loop {
        io.screenshot()?;
        if io.appear("I_HACCESS")? && io.appear("I_HCLOSE_RED")? {
            break;
        }
    }
    io.call::<()>(Action::ClickUntilDisappears { rule: "I_HCLOSE_RED" })?;
    io.call(Action::Schedule { finish: false })
}

#[derive(Deserialize)]
struct BondlingSettings {
    role: Role,
    search_only: bool,
    use_stone: bool,
    allow_search: bool,
    money_limit: Option<i64>,
    limit: Option<i64>,
    stone_index: Option<u8>,
}

pub(super) fn bondling<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: BondlingSettings = io.call(Action::Settings)?;
    if let Some(limit) = settings.money_limit {
        if step::<i64, _, _>(io, Step::BondlingMoney)? >= limit {
            return bondling_finish(io);
        }
    }
    step::<(), _, _>(io, Step::BondlingSwitchSoul)?;
    io.call::<()>(Action::Goto { page: "bondling_fairyland" })?;
    step::<(), _, _>(io, Step::BondlingSetCount { limit: settings.limit })?;
    step::<(), _, _>(io, Step::BondlingSelectArea)?;
    if settings.search_only {
        if !matches!(settings.role, Role::Alone) {
            return step(io, Step::BondlingRequireSolo);
        }
        step::<(), _, _>(io, Step::BondlingSearch)?;
        return bondling_finish(io);
    }
    match settings.role {
        Role::Handoff1 | Role::Handoff2 => {
            let limit = settings.limit.map(|count| count.div_euclid(2));
            step::<(), _, _>(io, Step::BondlingSetCount { limit })?;
            if matches!(settings.role, Role::Handoff2) {
                step::<(), _, _>(io, Step::BondlingMember)?;
                step::<(), _, _>(io, Step::BondlingSetCount { limit })?;
                io.call::<()>(Action::Goto { page: "bondling_fairyland" })?;
            }
        }
        Role::Member => {
            step::<(), _, _>(io, Step::BondlingMember)?;
            return Ok(());
        }
        _ => {}
    }

    let index = settings.stone_index.unwrap_or(1);
    let mut capture_settings_checked = false;
    loop {
        if !step::<bool, _, _>(io, Step::BondlingInSearch { screenshot: true })? {
            io.call::<()>(Action::Goto { page: "bondling_fairyland" })?;
            continue;
        }
        if !step::<bool, _, _>(io, Step::BondlingSelectStone { index })? {
            if step::<bool, _, _>(io, Step::BondlingUseStone { enabled: settings.use_stone })? {
                continue;
            }
            if settings.allow_search && matches!(settings.role, Role::Alone) {
                if step::<bool, _, _>(io, Step::BondlingSearchBatch)? {
                    step::<(), _, _>(io, Step::BondlingSwitchCaptureSoul)?;
                    continue;
                }
            } else {
                io.log("info", "No bondling stone, exit")?;
            }
            break;
        }
        if !capture_settings_checked {
            step::<(), _, _>(io, Step::BondlingCaptureSettings)?;
            capture_settings_checked = true;
        }
        if !step::<bool, _, _>(io, Step::BondlingCatch)? {
            break;
        }
    }
    loop {
        io.screenshot()?;
        if step::<bool, _, _>(io, Step::BondlingInSearch { screenshot: false })? {
            break;
        }
        if step::<bool, _, _>(io, Step::BondlingInCatch)? {
            io.appear_click("I_BACK_Y", Some(1.0))?;
        }
    }
    io.log("info", "BondlingFairyland task finished")?;
    bondling_finish(io)
}

fn bondling_finish<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    io.call::<()>(Action::Goto { page: "main" })?;
    io.call(Action::Schedule { finish: true })
}
