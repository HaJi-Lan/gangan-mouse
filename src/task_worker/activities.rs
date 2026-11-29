use super::{Action, Result, SoulSettings, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    time::{Duration, Instant},
};

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    ClimbPage,
    BeginClimb { index: usize },
    EndClimb,
    ClimbRecords,
    Reward,
    ClimbTickets,
    ClimbPause,
    ClimbBattle,
    TidySouls,
    EnterMeta,
    CraftMeta,
    Fatigue,
    Summon,
    Tea,
    SharedBoss,
    BossName,
    BattleBoss { preset: Option<[i64; 2]> },
    EnterFrog,
    FrogHistory,
    FrogResult,
    FrogBet,
    PlanFrog { hour: u8, tomorrow: bool },
    DelayPending,
    AppRunning,
    DesktopWindow,
    OwnWindow,
    StopApp,
    StopDesktop,
    StartAndLogin { retryable: bool },
    RestartFailed,
    PlanStamina { hour: u8, tomorrow: bool },
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::Activity { step })
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, command: &str) -> Result {
    match command {
        "ActivityShikigami" => climb(io),
        "MetaDemon" => meta(io),
        "FrogBoss" => frog(io),
        "Restart" => restart(io),
        _ => Err(format!("unsupported activity: {command}").into()),
    }
}

#[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Pass,
    Ap,
    Boss,
    Ap100,
}

#[derive(Deserialize)]
struct ClimbMode {
    mode: Mode,
    limit: u64,
    preset: bool,
}

#[derive(Deserialize)]
struct ClimbSettings {
    modes: Vec<ClimbMode>,
    remaining_seconds: f64,
    random_sleep: bool,
    tidy_souls: bool,
}

fn climb<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: ClimbSettings = io.call(Action::Settings)?;
    let started = Instant::now();
    let mut counts = HashMap::new();
    for (index, mode) in settings.modes.into_iter().enumerate() {
        step::<(), _, _>(io, Step::ClimbPage)?;
        step::<(), _, _>(io, Step::BeginClimb { index })?;
        let timed_out = climb_mode(io, &mode, counts.entry(mode.mode).or_default(),
            started, settings.remaining_seconds, settings.random_sleep);
        let cleanup = step::<(), _, _>(io, Step::EndClimb);
        if timed_out? {
            cleanup?;
            break;
        }
        cleanup?;
    }
    io.call::<()>(Action::Goto { page: "main" })?;
    if settings.tidy_souls {
        step::<(), _, _>(io, Step::TidySouls)?;
    }
    io.call(Action::SetSchedule { success: true, finish: None })
}

fn climb_mode<R: BufRead, W: Write>(
    io: &mut TaskIo<R, W>, mode: &ClimbMode, count: &mut u64, started: Instant,
    seconds: f64, random_sleep: bool,
) -> Result<bool> {
    let scene = match mode.mode {
        Mode::Ap100 => return Ok(false),
        Mode::Pass => {
            enter_pass(io)?;
            "I_CHECK_BATTLE_MAIN"
        }
        Mode::Ap => {
            io.call::<()>(Action::UiClicks { rule: "I_TO_BATTLE_MAIN", stop: "I_CHECK_BATTLE_MAIN", interval: 1.0 })?;
            "I_CHECK_BATTLE_MAIN"
        }
        Mode::Boss => {
            io.call::<()>(Action::UiClicks { rule: "I_TO_BATTLE_BOSS", stop: "I_CHECK_BATTLE_BOSS", interval: 1.0 })?;
            "I_CHECK_BATTLE_BOSS"
        }
    };
    if mode.mode != Mode::Boss {
        step::<(), _, _>(io, Step::ClimbRecords)?;
    }

    let mut last_ocr = Instant::now();
    loop {
        io.screenshot()?;
        if started.elapsed().as_secs_f64() >= seconds {
            return Ok(true);
        }
        if *count >= mode.limit {
            break;
        }
        if mode.mode == Mode::Pass
            && (io.appear_click("I_UI_CONFIRM", Some(0.5))?
                || io.appear_click("I_UI_CONFIRM_SAMLL", Some(0.5))?
                || step::<bool, _, _>(io, Step::Reward)?)
        {
            continue;
        }
        if mode.mode != Mode::Boss && last_ocr.elapsed() < Duration::from_secs(1) {
            continue;
        }
        last_ocr = Instant::now();
        if !io.appear("O_FIRE")? {
            if mode.mode != Mode::Pass {
                io.appear_click(scene, Some(4.0))?;
            }
            continue;
        }
        if mode.mode != Mode::Boss {
            let (click, stop) = if mode.preset { ("I_LOCK", "I_UNLOCK") } else { ("I_UNLOCK", "I_LOCK") };
            io.ui_click(click, stop, Some(1.5))?;
            if !step::<bool, _, _>(io, Step::ClimbTickets)? {
                if mode.mode == Mode::Pass {
                    return exit_climb(io, true).map(|()| false);
                }
                break;
            }
        }
        if random_sleep {
            step::<(), _, _>(io, Step::ClimbPause)?;
        }
        if step::<bool, _, _>(io, Step::ClimbBattle)? {
            *count += 1;
        }
    }
    exit_climb(io, false)?;
    Ok(false)
}

fn exit_climb<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, pass_exhausted: bool) -> Result {
    loop {
        io.screenshot()?;
        if io.appear("I_TO_BATTLE_MAIN")? {
            return Ok(());
        }
        if pass_exhausted && io.appear("I_CHECK_BATTLE_MAIN")?
            && io.appear_click("I_UI_BACK_YELLOW", Some(2.5))?
        {
            continue;
        }
        let circle_interval = if pass_exhausted { 2.5 } else { 1.5 };
        if io.appear_click("I_UI_BACK_CIRCLE", Some(circle_interval))?
            || io.appear_click("I_UI_BACK_YELLOW", Some(2.5))?
        {
            continue;
        }
        io.appear_click("I_UI_BACK_RED", Some(1.5))?;
    }
}

fn enter_pass<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let mut center_clicks = 0;
    loop {
        io.screenshot()?;
        if (io.appear("I_UI_BACK_RED")? && io.appear("I_PASS_4")?) || io.appear("I_CHECK_BATTLE_MAIN")? {
            break;
        }
        if io.appear_click("I_UI_CONFIRM", Some(0.5))?
            || io.appear_click("I_UI_CONFIRM_SAMLL", Some(0.5))?
            || io.appear_click("I_TO_BATTLE_MAIN_2", Some(1.5))?
            || !io.appear("I_PASS_3")?
            || io.appear_click("I_PASS_1", Some(1.5))?
            || io.appear_click("I_PASS_2", Some(1.5))?
        {
            continue;
        }
        if center_clicks < 6 && io.call::<bool>(Action::ClickChecked { rule: "native_pass_center", interval: 3.5 })? {
            center_clicks += 1;
        }
    }
    for rule in ["I_PASS_5", "I_PASS_6", "I_PASS_7", "I_PASS_8", "I_PASS_9"].into_iter().cycle() {
        io.screenshot()?;
        if io.appear("I_CHECK_BATTLE_MAIN")? {
            return Ok(());
        }
        if io.call::<bool>(Action::ClickChecked { rule, interval: 1.5 })? {
            io.call::<()>(Action::Sleep { seconds: 1.0 })?;
        }
    }
    unreachable!("reward targets repeat until the challenge page appears")
}

#[derive(Deserialize)]
struct MetaSettings {
    soul: SoulSettings,
    craft: bool,
    summon_first: bool,
    shared: bool,
    tea: bool,
    strategy: bool,
    defaults: Vec<i64>,
    strategies: Vec<(String, Vec<i64>)>,
}

fn choose_preset(settings: &MetaSettings, name: &str, low_hp: bool) -> Option<[i64; 2]> {
    let length = name.chars().count();
    let presets = (0..=1).find_map(|difference| {
        settings.strategies.iter().find(|(candidate, _)| {
            difference < length && candidate.chars().count() == length
                && candidate.chars().zip(name.chars()).filter(|(left, right)| left != right).count() <= difference
        })
    }).map_or(&settings.defaults, |(_, presets)| presets);
    let offset = if low_hp { 2 } else { 0 };
    Some([*presets.get(offset)?, *presets.get(offset + 1)?])
}

fn meta_ready<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result<bool> {
    Ok(io.appear("I_FIND_DEMON")? || io.appear("I_BATTLE_DEMON")?)
}

fn meta<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: MetaSettings = io.call(Action::Settings)?;
    io.switch_soul(settings.soul.clone(), true)?;
    step::<(), _, _>(io, Step::EnterMeta)?;
    loop {
        io.screenshot()?;
        if meta_ready(io)? {
            break;
        }
        if step::<bool, _, _>(io, Step::Reward)?
            || io.appear_click("I_UI_BACK_RED", Some(1.5))?
            || io.appear_click("I_ENTER_ENSURE", Some(1.0))?
        {
            continue;
        }
        io.appear_click("I_ENTER2", Some(1.0))?;
    }
    if settings.craft {
        step::<(), _, _>(io, Step::CraftMeta)?;
    }
    let mut last_activity = Instant::now();
    let mut first_normal = true;
    loop {
        io.screenshot()?;
        if !meta_ready(io)? {
            continue;
        }
        if settings.summon_first && (61..=100).contains(&step::<i64, _, _>(io, Step::Fatigue)?)
            && io.appear("I_BOSS_EMPTY")? && step::<bool, _, _>(io, Step::Summon)?
        {
            last_activity = Instant::now();
            continue;
        }
        let mut boss = None;
        if !io.appear("I_BOSS_EMPTY")? && (io.appear("I_BOSS_CONVENE")? || io.appear("I_BOOS_PUBLIC")?) {
            io.call::<()>(Action::Click { rule: "I_BOSS_EMPTY", interval: 1.5 })?;
            boss = Some(!io.appear("I_STAR56_POS_1")?);
        } else if settings.shared && step::<bool, _, _>(io, Step::SharedBoss)? {
            boss = Some(true);
        }
        let fatigue: i64 = step(io, Step::Fatigue)?;
        if fatigue > 100 {
            if !settings.tea {
                break;
            }
            last_activity = Instant::now();
            step::<(), _, _>(io, Step::Tea)?;
        }
        if last_activity.elapsed() > Duration::from_secs(50) {
            break;
        }
        let preset = if settings.strategy && boss == Some(true) {
            let name: String = step(io, Step::BossName)?;
            let low_hp = io.appear("I_STAR56_HP_THRESHOLD_F")? && !io.appear("I_STAR56_HP_THRESHOLD_T")?;
            choose_preset(&settings, &name, low_hp)
        } else if settings.strategy && first_normal {
            settings.defaults.first().copied().zip(settings.defaults.get(1).copied()).map(|(group, team)| [group, team])
        } else {
            None
        };
        if let Some(hard) = boss {
            if io.appear("I_BATTLE_DEMON")? {
                step::<(), _, _>(io, Step::BattleBoss { preset })?;
                first_normal = hard;
                last_activity = Instant::now();
                continue;
            }
        }
        if fatigue < 90 && step::<bool, _, _>(io, Step::Summon)? {
            last_activity = Instant::now();
        }
    }
    io.ui_click("I_UI_BACK_YELLOW", "I_CHECK_MAIN", Some(1.4))?;
    io.call(Action::SetSchedule { success: true, finish: None })
}

fn frog_advance<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, idle: &mut Instant) -> Result<bool> {
    if !io.appear("I_FROG_CHECK")? {
        *idle = Instant::now();
    } else if idle.elapsed() >= Duration::from_secs(5) && io.appear_click("I_NEXT_COMPETITION", Some(1.0))? {
        io.log("info", "FrogBoss idle for 5 seconds; advance via next-competition fallback")?;
        *idle = Instant::now();
        return Ok(true);
    }
    Ok(false)
}

fn frog_can_bet<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result<bool> {
    Ok(io.appear("I_BET_LEFT")? && io.appear("I_BET_RIGHT")?)
}

fn frog<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let use_history: bool = io.call(Action::Settings)?;
    step::<(), _, _>(io, Step::EnterFrog)?;
    let mut history_checked = false;
    let mut idle = Instant::now();
    loop {
        io.screenshot()?;
        if frog_advance(io, &mut idle)? {
            continue;
        }
        if use_history && !history_checked
            && (io.appear("I_FROG_LOG_CHECK")? || io.appear("I_BETTED")?
                || io.appear("I_FROG_BOSS_REST")? || frog_can_bet(io)?)
        {
            step::<(), _, _>(io, Step::FrogHistory)?;
            history_checked = true;
            idle = Instant::now();
            continue;
        }
        if io.appear("I_BETTED")? || io.appear("I_FROG_BOSS_REST")? {
            break;
        }
        if io.appear("I_BET_SUCCESS")? {
            step::<(), _, _>(io, Step::FrogResult)?;
            loop {
                io.screenshot()?;
                if frog_advance(io, &mut idle)? {
                    continue;
                }
                if io.appear("I_FROG_BOSS_REST")? || frog_can_bet(io)? {
                    break;
                }
                if io.appear_click("I_BET_SUCCESS_BOX", Some(1.0))?
                    || io.appear_click("I_REWARD", Some(2.0))?
                    || io.appear_click("I_NEXT_COMPETITION", Some(4.0))?
                {
                    idle = Instant::now();
                }
            }
            continue;
        }
        if io.appear("I_BET_FAILURE")? {
            if io.call::<bool>(Action::ClickUntilDisappearsChecked { rule: "I_NEXT_COMPETITION" })? {
                idle = Instant::now();
            }
            step::<(), _, _>(io, Step::FrogResult)?;
            continue;
        }
        if frog_can_bet(io)? {
            step::<(), _, _>(io, Step::FrogBet)?;
            idle = Instant::now();
        }
    }
    let hour: u8 = io.call(Action::LocalHour)?;
    let (hour, tomorrow) = match hour {
        10..=19 => ((hour / 2) * 2 + 4, false),
        20..=21 => (0, true),
        22..=23 => (12, true),
        _ => (12, false),
    };
    step(io, Step::PlanFrog { hour, tomorrow })
}

#[derive(Deserialize)]
struct RestartSettings {
    desktop: bool,
    force_restart: bool,
    harvest_stamina: bool,
    weekday: u8,
    hour: u8,
}

fn restart<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: RestartSettings = io.call(Action::Settings)?;
    if settings.weekday == 2 && (6..=8).contains(&settings.hour) {
        step::<(), _, _>(io, Step::DelayPending)?;
        return io.call(Action::Schedule { finish: true });
    }
    if settings.desktop {
        if settings.force_restart {
            if step::<bool, _, _>(io, Step::DesktopWindow)? && !step::<bool, _, _>(io, Step::OwnWindow)?
                && !step::<bool, _, _>(io, Step::StopDesktop)?
            {
                return step(io, Step::RestartFailed);
            }
        } else if step::<bool, _, _>(io, Step::AppRunning)? {
            step::<(), _, _>(io, Step::StopApp)?;
        }
        let mut ready = false;
        for _ in 0..3 {
            if step::<bool, _, _>(io, Step::StartAndLogin { retryable: true })? {
                ready = true;
                break;
            }
            if !step::<bool, _, _>(io, Step::StopDesktop)? {
                break;
            }
        }
        if !ready {
            return step(io, Step::RestartFailed);
        }
    } else {
        step::<(), _, _>(io, Step::StopApp)?;
        step::<bool, _, _>(io, Step::StartAndLogin { retryable: false })?;
    }
    io.call::<()>(Action::Schedule { finish: true })?;
    if settings.harvest_stamina {
        let hour: u8 = io.call(Action::LocalHour)?;
        let (hour, tomorrow) = match hour {
            0..=11 => (12, false),
            12..=19 => (20, false),
            _ => (12, true),
        };
        step::<(), _, _>(io, Step::PlanStamina { hour, tomorrow })?;
    }
    Ok(())
}
