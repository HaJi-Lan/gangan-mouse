use super::{Action, BattleProgress, Result, SoulSettings, TaskIo};
use serde::Deserialize;
use std::{io::{BufRead, Write}, thread, time::{Duration, Instant}};

#[derive(Deserialize)]
struct Settings {
    stage: Option<usize>,
    limit_seconds: Option<u32>,
    limit_count: Option<i64>,
    lock_team: bool,
    soul: SoulSettings,
}

const PAGE_TIMEOUT: Duration = Duration::from_secs(30);
const FIRE: &str = "I_GR_FIRE";
const STAGE_RULES: [&str; 4] = ["C_GR_C_1", "C_GR_C_2", "C_GR_C_3", "C_GR_C_4"];

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: Settings = io.call(Action::Settings)?;
    io.call::<()>(Action::BattleLimits { seconds: settings.limit_seconds })?;
    io.switch_soul(settings.soul, false)?;
    if !io.call::<bool>(Action::GotoFresh { page: "goryou_realm" })? {
        return io.call(Action::RetryGoryou { reason: "Cannot enter GoryouRealm" });
    }
    let stage = match settings.stage {
        Some(stage) => stage,
        None => io.call::<usize>(Action::ChooseGoryou)?,
    };
    let select = *STAGE_RULES.get(stage).ok_or("invalid GoryouRealm stage index")?;
    let entered = Instant::now();
    loop {
        if entered.elapsed() >= PAGE_TIMEOUT {
            return io.call(Action::RetryGoryou { reason: "GoryouRealm challenge button not found" });
        }
        io.screenshot()?;
        if io.appear(FIRE)? {
            io.log("info", "Enter GoryouRealm")?;
            break;
        }
        io.call::<()>(Action::Click { rule: select, interval: 1.0 })?;
    }
    io.call::<()>(Action::CheckLock { locked: settings.lock_team, lock: "I_GR_LOCK", unlock: "I_GR_UNLOCK" })?;

    let mut previous = None;
    let mut screen = Instant::now();
    loop {
        io.screenshot()?;
        if !io.appear(FIRE)? {
            if screen.elapsed() >= PAGE_TIMEOUT {
                return io.call(Action::RetryGoryou { reason: "GoryouRealm challenge page not restored" });
            }
            continue;
        }
        let progress: BattleProgress = io.call(Action::BattleProgress)?;
        if settings.limit_count.is_some_and(|limit| progress.count >= limit) {
            io.log("info", "GoryouRealm count limit out")?;
            break;
        }
        if settings.limit_seconds.is_some_and(|limit| progress.elapsed_seconds >= f64::from(limit)) {
            io.log("info", "GoryouRealm time limit out")?;
            break;
        }
        let Some(ticket) = confirmed_ticket(io, previous)? else {
            return io.call(Action::RetryGoryou { reason: "ticket count could not be confirmed" });
        };
        if ticket == 0 {
            break;
        }
        let challenge = Instant::now();
        loop {
            if challenge.elapsed() >= PAGE_TIMEOUT {
                return io.call(Action::RetryGoryou { reason: "GoryouRealm challenge did not start" });
            }
            io.screenshot()?;
            io.appear_click(FIRE, Some(1.0))?;
            if !io.appear(FIRE)? {
                io.call::<()>(Action::GeneralBattle)?;
                previous = Some(ticket);
                screen = Instant::now();
                break;
            }
        }
    }
    if !io.call::<bool>(Action::UiClickChecked { rule: "I_UI_BACK_YELLOW", stop: "I_CHECK_EXPLORATION" })? {
        return io.call(Action::RetryGoryou { reason: "Cannot leave GoryouRealm" });
    }
    io.log("info", "Back to exploration")?;
    io.call(Action::Schedule { finish: true })
}

fn confirmed_ticket<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, previous: Option<u64>) -> Result<Option<u64>> {
    let mut last = None;
    let mut confirmations = 0;
    for attempt in 0..5 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(300));
        }
        io.screenshot()?;
        let value = if io.appear(FIRE)? {
            let (text, score, minimum): (String, Option<f64>, f64) =
                io.call(Action::ReadRawTicket { rule: "O_GR_TICKET" })?;
            parse_ticket(text.trim(), score, minimum)
        } else {
            None
        };
        let value = value.filter(|&count| previous.is_none_or(|old| count == old.saturating_sub(1)));
        let Some(count) = value else {
            last = None;
            confirmations = 0;
            continue;
        };
        confirmations = if last == Some(count) { confirmations + 1 } else { 1 };
        last = Some(count);
        if confirmations >= if count == 0 { 3 } else { 2 } {
            io.call::<()>(Action::TicketConfirmed { count })?;
            return Ok(Some(count));
        }
    }
    Ok(None)
}

fn parse_ticket(text: &str, score: Option<f64>, minimum: f64) -> Option<u64> {
    if !score.is_some_and(|score| score >= minimum)
        || (text.starts_with('0') && text.len() > 1)
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}
