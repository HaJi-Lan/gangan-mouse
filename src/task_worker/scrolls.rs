use super::{Action, Result, TaskIo};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{BufRead, Write};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub(super) enum Phase {
    Exploration,
    RealmRaid,
}

#[derive(Deserialize)]
struct LegResult {
    ok: bool,
    interrupted: bool,
    requested: Option<Phase>,
    depleted: bool,
    #[serde(default)]
    finish_if_same: bool,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum Step {
    Enabled,
    RunLeg { phase: Phase },
    Transition { from: Phase, to: Phase },
    Pause { seconds: u32 },
    Remember { phase: Phase, success: bool },
    Finish,
}

fn step<T: DeserializeOwned, R: BufRead, W: Write>(io: &mut TaskIo<R, W>, step: Step) -> Result<T> {
    io.call(Action::Scrolls { step })
}

pub(super) fn run<R: BufRead, W: Write>(io: &mut TaskIo<R, W>) -> Result {
    let mut phase: Phase = io.call(Action::Settings)?;
    while step::<bool, _, _>(io, Step::Enabled)? {
        let result: LegResult = step(io, Step::RunLeg { phase })?;
        if !result.ok || result.interrupted {
            return step(io, Step::Remember { phase, success: result.ok });
        }
        if !step::<bool, _, _>(io, Step::Enabled)? {
            break;
        }
        let next = if phase == Phase::RealmRaid && result.depleted {
            Phase::Exploration
        } else {
            result.requested.unwrap_or(phase)
        };
        if result.finish_if_same && next == phase {
            break;
        }
        let seconds = if next != phase {
            step(io, Step::Transition { from: phase, to: next })?
        } else if phase == Phase::RealmRaid {
            30
        } else {
            1
        };
        if !step::<bool, _, _>(io, Step::Pause { seconds })? {
            break;
        }
        phase = next;
    }
    step(io, Step::Finish)
}
