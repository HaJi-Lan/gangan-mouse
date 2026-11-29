use super::{step, Step as GuildStep};
use crate::task_worker::{Action, Result, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    io::{BufRead, Write},
    time::{Duration, Instant},
};

#[derive(Deserialize)]
struct Settings {
    skip_today: bool,
    allow_start: bool,
    cheer: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Scene {
    Outside,
    Gathering,
    InField,
    StartChallenge,
    Cooldown,
    FirstMaster,
    SecondMaster,
    AbandonVote,
    FailedVote,
    BattleOver,
    BossWaiting,
    MasterBattling,
    Rank,
    Finding,
    Found,
    Finished,
    Other,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(in crate::task_worker) enum Step {
    Init,
    Scene,
    Navigate,
    Count,
    Create,
    Find,
    WaitForFound,
    Enter,
    ChoosePriority,
    SwitchSoul,
    ClearChecks { clicks: bool },
    MasterCount,
    DailyCount,
    Abandon,
    QuitBattle,
    SetPreset { master: bool, wait: bool },
    Battle { count: Option<i64> },
    ResetMarks,
    Cheer,
    VoteAbandon,
    Schedule { skip_today: bool, activated: bool },
}

fn call<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, action: Step) -> Result<T> {
    step(io, GuildStep::Dokan { action })
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let settings: Settings = io.call(Action::Settings)?;
    if settings.skip_today {
        return call(io, Step::Schedule { skip_today: true, activated: true });
    }
    call::<(), _, _>(io, Step::Init)?;
    let mut outside = None;
    let mut scene: Scene = call(io, Step::Scene)?;
    if matches!(scene, Scene::Outside) {
        outside = Some(Instant::now());
        call::<(), _, _>(io, Step::Navigate)?;
        scene = call(io, Step::Scene)?;
    }
    if settings.allow_start && matches!(scene, Scene::Finding) && call::<i64, _, _>(io, Step::Count)? > 0 {
        call::<(), _, _>(io, Step::Create)?;
    }

    let mut priority_selected = false;
    let mut first_master_killed = false;
    let activated = loop {
        io.screenshot()?;
        let scene: Scene = call(io, Step::Scene)?;
        if matches!(scene, Scene::Outside) {
            if outside.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(60) {
                break true;
            }
            sleep(io)?;
            continue;
        }
        outside = None;
        match scene {
            Scene::BattleOver | Scene::Rank => {
                io.call::<()>(Action::Click { rule: "C_DOKAN_TOPPA_RANK_CLOSE_AREA", interval: 2.0 })?;
                if matches!(scene, Scene::BattleOver) {
                    sleep(io)?;
                }
            }
            Scene::Finding => {
                if call::<i64, _, _>(io, Step::Count)? <= 0 {
                    break true;
                }
                if !settings.allow_start || !call::<bool, _, _>(io, Step::Find)? {
                    break false;
                }
                call::<(), _, _>(io, Step::WaitForFound)?;
            }
            Scene::Found => call::<(), _, _>(io, Step::Enter)?,
            Scene::Gathering => {
                if !priority_selected {
                    call::<(), _, _>(io, Step::ChoosePriority)?;
                    priority_selected = true;
                    continue;
                }
                switch_soul(io, true)?;
                sleep(io)?;
            }
            Scene::BossWaiting => {
                switch_soul(io, false)?;
                if settings.allow_start && call::<i64, _, _>(io, Step::MasterCount)? == 0 {
                    call::<(), _, _>(io, Step::Abandon)?;
                }
                sleep(io)?;
            }
            Scene::MasterBattling => {
                let count: i64 = call(io, Step::MasterCount)?;
                if count > i64::from(first_master_killed) {
                    challenge(io, 2.0)?;
                } else if settings.allow_start {
                    call::<(), _, _>(io, Step::Abandon)?;
                }
            }
            Scene::StartChallenge => {
                call::<(), _, _>(io, Step::SwitchSoul)?;
                challenge(io, 1.0)?;
            }
            Scene::FirstMaster => {
                let count: i64 = call(io, Step::MasterCount)?;
                if count <= 0 {
                    call::<(), _, _>(io, Step::QuitBattle)?;
                }
                call::<(), _, _>(io, Step::SetPreset { master: true, wait: true })?;
                let won: bool = call(io, Step::Battle { count: Some(count) })?;
                if count == 1 && won {
                    first_master_killed = true;
                } else {
                    call::<(), _, _>(io, Step::QuitBattle)?;
                }
            }
            Scene::SecondMaster | Scene::InField => {
                let master = matches!(scene, Scene::SecondMaster);
                if master {
                    first_master_killed = true;
                    if call::<i64, _, _>(io, Step::MasterCount)? < 2 {
                        call::<(), _, _>(io, Step::QuitBattle)?;
                        continue;
                    }
                }
                call::<(), _, _>(io, Step::SetPreset { master, wait: false })?;
                call::<bool, _, _>(io, Step::Battle { count: None })?;
                call::<(), _, _>(io, Step::QuitBattle)?;
                call::<(), _, _>(io, Step::ResetMarks)?;
            }
            Scene::Cooldown => {
                switch_soul(io, false)?;
                if settings.cheer {
                    call::<(), _, _>(io, Step::Cheer)?;
                }
                sleep(io)?;
            }
            Scene::AbandonVote => call::<(), _, _>(io, Step::VoteAbandon)?,
            Scene::FailedVote => {
                let count: i64 = call(io, Step::DailyCount)?;
                let rule = if count == 2 {
                    "I_RYOU_DOKAN_FAILED_VOTE_BATTLE_AGAIN"
                } else {
                    "I_RYOU_DOKAN_FAILED_VOTE_KEEP_BOUNTY"
                };
                if io.appear(rule)? {
                    io.call::<()>(Action::ClickUntilDisappears { rule })?;
                }
            }
            Scene::Finished => {
                call::<i64, _, _>(io, Step::Count)?;
                break true;
            }
            _ => {}
        }
    };
    step::<(), _, _>(io, GuildStep::ReturnHome)?;
    call(io, Step::Schedule { skip_today: false, activated })
}

fn sleep<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    io.call(Action::Sleep { seconds: 2.0 })
}

fn switch_soul<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, clicks: bool) -> Result {
    call::<(), _, _>(io, Step::SwitchSoul)?;
    call(io, Step::ClearChecks { clicks })
}

fn challenge<R: BufRead, W: Write>(io: &mut TaskIo<R, W>, interval: f64) -> Result {
    io.call(Action::Click { rule: "I_RYOU_DOKAN_START_CHALLENGE", interval })
}
