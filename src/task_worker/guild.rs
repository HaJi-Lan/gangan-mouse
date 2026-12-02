use super::{Action, BattleProgress, Result, SoulSettings, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    io::{BufRead, Write},
    time::{Duration, Instant},
};

mod dokan;

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    EnterRealm,
    UtilizeCard,
    ReplaceTrainees,
    HarvestSharedCard,
    HarvestBox,
    HarvestGuild,
    HarvestCard,
    ActivateCard,
    PrepareToppa,
    OpenToppa,
    PlanToppa,
    HasToppaTicket,
    AttackArea { index: usize },
    FlushAreas,
    EnterAbyss,
    SelectAbyss { area: Area },
    WaitAbyss,
    FindEnemy { kind: Enemy },
    FightAndSwitch { kind: Enemy, limit: u32 },
    FightCounts,
    CurrentArea,
    ChangeArea { area: Area },
    ReturnHome,
    PlanAbyss { weekday: u8, days: u8 },
    EnterRetreat,
    FightRetreat,
    RetreatReward,
    PlanRetreat { days: u8 },
    PlanMonitor { days: u8 },
    ReadNotice,
    TriggerNotice { keyword: String },
    Dokan { action: dokan::Step },
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Area {
    Dragon,
    Peacock,
    Fox,
    Leopard,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Enemy {
    Boss,
    General,
    Elite,
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, command: &str) -> Result {
    match command {
        "KekkaiUtilize" => utilize(io),
        "KekkaiActivation" => activation(io),
        "RyouToppa" => toppa(io),
        "AbyssShadows" => abyss(io),
        "DemonRetreat" => retreat(io),
        "GuildActivityMonitor" => monitor(io),
        "Dokan" => dokan::run(io),
        _ => Err(format!("Unsupported guild task: {command}").into()),
    }
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::Guild { step })
}

fn schedule<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, success: bool, finish: bool) -> Result {
    io.call(Action::SetSchedule { success, finish: Some(finish) })
}

fn goto<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, page: &'static str) -> Result {
    io.call(Action::Goto { page })
}

fn mark<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, marker: Option<&'static str>, clear: bool) -> Result {
    io.call(Action::SetStuck { marker, clear })
}

fn matched<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, rule: &'static str, threshold: f64) -> Result<bool> {
    io.call(Action::Match { rule, threshold })
}

fn utilize<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let enabled: bool = io.call(Action::Settings)?;
    goto(io, "guild")?;
    step::<(), _, _>(io, Step::EnterRealm)?;
    if enabled {
        step::<(), _, _>(io, Step::UtilizeCard)?;
    }
    step::<(), _, _>(io, Step::ReplaceTrainees)?;
    step::<(), _, _>(io, Step::HarvestSharedCard)?;
    step::<(), _, _>(io, Step::HarvestBox)?;
    step::<(), _, _>(io, Step::HarvestGuild)?;
    if !enabled {
        schedule(io, true, true)?;
    }
    Ok(())
}

fn activation<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let (exchange_before, exchange_after): (bool, bool) = io.call(Action::Settings)?;
    goto(io, "guild")?;
    step::<(), _, _>(io, Step::EnterRealm)?;
    if exchange_before {
        step::<(), _, _>(io, Step::ReplaceTrainees)?;
    }
    step::<(), _, _>(io, Step::HarvestCard)?;
    step::<(), _, _>(io, Step::ActivateCard)?;
    loop {
        io.screenshot()?;
        if io.appear("I_REALM_SHIN")? || io.appear("I_SHI_GROWN")? {
            break;
        }
        io.appear_click("I_UI_BACK_RED", Some(1.0))?;
    }
    if exchange_after {
        step::<(), _, _>(io, Step::ReplaceTrainees)?;
    }
    goto(io, "main")
}

#[derive(Deserialize)]
struct ToppaSettings {
    soul: SoulSettings,
    access: bool,
    locked: bool,
    count: i64,
    seconds: f64,
    areas: usize,
}

fn toppa<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: ToppaSettings = io.call(Action::Settings)?;
    step::<(), _, _>(io, Step::PrepareToppa)?;
    io.switch_soul(settings.soul, true)?;
    goto(io, "kekkai_toppa")?;
    loop {
        io.screenshot()?;
        if io.appear_click("I_REALM_RAID", Some(1.0))? {
            continue;
        }
        if matched(io, "I_REAL_RAID_REFRESH", 0.8)? {
            io.appear_click("I_RYOU_TOPPA", Some(1.0))?;
        } else if matched(io, "I_SUCCESS_PENETRATION", 0.8)? {
            return step(io, Step::PlanToppa);
        } else if matched(io, "I_SELECT_RYOU_BUTTON", 0.8)? {
            if settings.access {
                step::<(), _, _>(io, Step::OpenToppa)?;
                break;
            }
            return schedule(io, false, true);
        } else if matched(io, "I_NO_SELECT_RYOU", 0.8)? {
            return schedule(io, false, true);
        } else if matched(io, "I_RYOU_REWARD", 0.8)? || matched(io, "I_RYOU_REWARD_90", 0.8)? {
            break;
        }
    }
    let (click, stop) = if settings.locked {
        ("I_TOPPA_UNLOCK_TEAM", "I_TOPPA_LOCK_TEAM")
    } else {
        ("I_TOPPA_LOCK_TEAM", "I_TOPPA_UNLOCK_TEAM")
    };
    io.ui_click(click, stop, None)?;
    let mut area = 0;
    let success = loop {
        io.screenshot()?;
        if !matched(io, "I_TOPPA_RECORD", 0.6)? {
            continue;
        }
        mark(io, Some("PREPARE_BEFORE_BATTLE"), false)?;
        if !step::<bool, _, _>(io, Step::HasToppaTicket)? {
            break false;
        }
        let progress: BattleProgress = io.call(Action::BattleProgress)?;
        if progress.count >= settings.count || progress.elapsed_seconds >= settings.seconds {
            break true;
        }
        if !step::<bool, _, _>(io, Step::AttackArea { index: area })? {
            area += 1;
            if area >= settings.areas {
                area = 0;
                step::<(), _, _>(io, Step::FlushAreas)?;
            }
        }
    };
    goto(io, "main")?;
    schedule(io, success, true)
}

#[derive(Deserialize)]
struct AbyssSettings {
    soul: SoulSettings,
    smart: bool,
    weekday: u8,
}

const ENEMIES: [(Enemy, u32); 3] = [(Enemy::Boss, 2), (Enemy::General, 4), (Enemy::Elite, 6)];

fn abyss<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: AbyssSettings = io.call(Action::Settings)?;
    io.switch_soul(settings.soul, true)?;
    if settings.weekday < 4 {
        return step(io, Step::PlanAbyss { weekday: 4, days: 4 - settings.weekday });
    }
    step::<(), _, _>(io, Step::EnterAbyss)?;
    if !step::<bool, _, _>(io, Step::SelectAbyss { area: Area::Dragon })? {
        step::<(), _, _>(io, Step::ReturnHome)?;
        return schedule(io, false, false);
    }
    mark(io, Some("BATTLE_STATUS_S"), false)?;
    step::<(), _, _>(io, Step::WaitAbyss)?;
    mark(io, None, true)?;

    if settings.smart {
        let counts: [u32; 3] = step(io, Step::FightCounts)?;
        for ((kind, limit), count) in ENEMIES.into_iter().zip(counts) {
            if count < limit {
                step::<(), _, _>(io, Step::FightAndSwitch { kind, limit })?;
            }
        }
        if !abyss_complete(step(io, Step::FightCounts)?) {
            find_enemies(io)?;
        }
    } else {
        loop {
            find_enemies(io)?;
            if abyss_complete(step(io, Step::FightCounts)?) {
                break;
            }
            io.appear_click("I_ABYSS_MAP_EXIT", Some(1.0))?;
            let area: Option<Area> = step(io, Step::CurrentArea)?;
            let next = match area {
                Some(Area::Dragon) => Area::Peacock,
                Some(Area::Peacock) => Area::Fox,
                Some(Area::Fox) => Area::Leopard,
                _ => break,
            };
            step::<(), _, _>(io, Step::ChangeArea { area: next })?;
        }
    }
    step::<(), _, _>(io, Step::ReturnHome)?;
    let (weekday, days) = if settings.weekday == 6 { (4, 5) } else { (settings.weekday + 1, 1) };
    step(io, Step::PlanAbyss { weekday, days })
}

fn abyss_complete(counts: [u32; 3]) -> bool {
    ENEMIES.into_iter().zip(counts).all(|((_, limit), count)| count >= limit)
}

fn find_enemies<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    for (kind, _) in ENEMIES {
        if !step::<bool, _, _>(io, Step::FindEnemy { kind })? {
            break;
        }
    }
    Ok(())
}

fn retreat<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let (soul, weekday): (SoulSettings, u8) = io.call(Action::Settings)?;
    if weekday != 5 {
        return step(io, Step::PlanRetreat { days: (12 - weekday) % 7 });
    }
    io.switch_soul(soul, true)?;
    if !step::<bool, _, _>(io, Step::EnterRetreat)? {
        io.appear_click("I_DEMON_BACK_CHECK", Some(1.0))?;
        step::<(), _, _>(io, Step::ReturnHome)?;
        return schedule(io, false, false);
    }
    let success: bool = step(io, Step::FightRetreat)?;
    loop {
        io.screenshot()?;
        if io.appear_click("I_PRAY", Some(1.0))? {
            io.log("info", "Claim rewards")?;
        }
        if io.appear_click("I_HUNT", Some(1.0))? {
            continue;
        }
        if io.appear_click("I_REWARD_ALL", Some(1.5))? {
            step::<(), _, _>(io, Step::RetreatReward)?;
            break;
        }
        if io.appear("I_RANK_LSIT")? && io.appear_click("I_DEMON_BACK_CHECK", Some(1.0))? {
            break;
        }
    }
    step::<(), _, _>(io, Step::ReturnHome)?;
    if success {
        step(io, Step::PlanRetreat { days: 7 })
    } else {
        schedule(io, false, true)
    }
}

#[derive(Deserialize)]
struct MonitorSettings {
    weekdays: Vec<u8>,
    today: u8,
    ocr: bool,
    duration: f64,
    interval: f64,
}

fn monitor<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: MonitorSettings = io.call(Action::Settings)?;
    let days = settings.weekdays.iter()
        .map(|&day| if day > settings.today { day - settings.today } else { day + 7 - settings.today })
        .min();
    let Some(days) = days else {
        io.log("warning", "No valid guild activity monitor weekdays")?;
        return Ok(());
    };
    step::<(), _, _>(io, Step::PlanMonitor { days })?;
    if !settings.weekdays.contains(&settings.today) {
        return Ok(());
    }
    goto(io, "main")?;
    let start = Instant::now();
    let (initial_time, initial_keyword): (f64, String) = step(io, Step::ReadNotice)?;
    let mut last_mark = None;
    while start.elapsed().as_secs_f64() <= settings.duration {
        if last_mark.is_none_or(|at: Instant| at.elapsed() > Duration::from_secs(280)) {
            mark(io, Some("PAUSE"), true)?;
            last_mark = Some(Instant::now());
        }
        io.screenshot()?;
        let (timestamp, keyword): (f64, String) = step(io, Step::ReadNotice)?;
        let changed = if settings.ocr { keyword != initial_keyword } else { timestamp > initial_time };
        if !keyword.is_empty() && changed {
            return step(io, Step::TriggerNotice { keyword });
        }
        io.call::<()>(Action::Sleep { seconds: settings.interval })?;
    }
    Ok(())
}
