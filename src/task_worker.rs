//! Run a task's control flow while the desktop executor handles device and configuration calls.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{self, BufRead, Write};

mod goryou_realm;
mod sougenbi;
mod six_realms;
mod orochi;
mod dungeons;
mod exploration;
mod farming;
mod realm_raid;
mod scrolls;
mod guild;
mod activities;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Action {
    Settings,
    Goto { page: &'static str },
    GotoFresh { page: &'static str },
    Screenshot,
    Appear { rule: &'static str, interval: Option<f64> },
    Match { rule: &'static str, threshold: f64 },
    AppearClick { rule: &'static str, interval: Option<f64> },
    Click { rule: &'static str, interval: f64 },
    ClickChecked { rule: &'static str, interval: f64 },
    UiClick { rule: &'static str, stop: &'static str, interval: Option<f64> },
    UiClicks { rule: &'static str, stop: &'static str, interval: f64 },
    UiClickChecked { rule: &'static str, stop: &'static str },
    ClickUntilDisappears { rule: &'static str },
    ClickUntilDisappearsChecked { rule: &'static str },
    SwitchSoul { preset: String },
    SwitchSoulByName { group: String, team: String },
    OpenBuff,
    SetBuff { buff: &'static str, enabled: bool },
    CloseBuff,
    BattleLimits { seconds: u32 },
    BattleProgress,
    CheckLock { locked: bool, lock: &'static str, unlock: &'static str },
    GeneralBattle,
    ReadTicket { rule: &'static str },
    ReadRawTicket { rule: &'static str },
    TicketConfirmed { count: u64 },
    ChooseGoryou,
    RetryGoryou { reason: &'static str },
    MoonSea { step: six_realms::Step },
    Orochi { step: orochi::Step },
    Dungeon { step: dungeons::Step },
    Farming { step: farming::Step },
    Exploration { step: exploration::Step },
    RealmRaid { step: realm_raid::Step },
    Scrolls { step: scrolls::Step },
    Guild { step: guild::Step },
    Activity { step: activities::Step },
    LocalHour,
    Sleep { seconds: f64 },
    SetStuck { marker: Option<&'static str>, clear: bool },
    SetSchedule { success: bool, finish: Option<bool> },
    Log { level: &'static str, text: &'static str },
    Schedule { finish: bool },
    Done,
}

#[derive(Clone, Deserialize)]
struct SoulSettings {
    enable: bool,
    switch_group_team: String,
    enable_switch_by_name: bool,
    group_name: String,
    team_name: String,
}

#[derive(Deserialize)]
struct BattleProgress {
    count: i64,
    elapsed_seconds: f64,
}

struct TaskIo<R, W> {
    input: R,
    output: W,
    line: String,
}

impl<R: BufRead, W: Write> TaskIo<R, W> {
    fn call<T: DeserializeOwned>(&mut self, action: Action) -> Result<T> {
        serde_json::to_writer(&mut self.output, &action)?;
        self.output.write_all(b"\n")?;
        self.output.flush()?;
        self.line.clear();
        if self.input.read_line(&mut self.line)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "task adapter disconnected").into());
        }
        Ok(serde_json::from_str(&self.line)?)
    }

    fn log(&mut self, level: &'static str, text: &'static str) -> Result {
        self.call(Action::Log { level, text })
    }

    fn screenshot(&mut self) -> Result {
        self.call(Action::Screenshot)
    }

    fn appear(&mut self, rule: &'static str) -> Result<bool> {
        self.call(Action::Appear { rule, interval: None })
    }

    fn appear_click(&mut self, rule: &'static str, interval: Option<f64>) -> Result<bool> {
        self.call(Action::AppearClick { rule, interval })
    }

    fn ui_click(&mut self, rule: &'static str, stop: &'static str, interval: Option<f64>) -> Result {
        self.call(Action::UiClick { rule, stop, interval })
    }

    fn switch_soul(&mut self, settings: SoulSettings, by_name: bool) -> Result {
        if settings.enable {
            self.call::<()>(Action::Goto { page: "shikigami_records" })?;
            self.call::<()>(Action::SwitchSoul { preset: settings.switch_group_team })?;
        }
        if by_name && settings.enable_switch_by_name {
            self.call::<()>(Action::Goto { page: "shikigami_records" })?;
            self.call::<()>(Action::SwitchSoulByName { group: settings.group_name, team: settings.team_name })?;
        }
        Ok(())
    }
}

pub fn run(command: &str) -> Result {
    let mut io = TaskIo {
        input: io::stdin().lock(),
        output: io::stdout().lock(),
        line: String::new(),
    };
    match command {
        "Sougenbi" => sougenbi::run(&mut io)?,
        "GoryouRealm" => goryou_realm::run(&mut io)?,
        "SixRealms" => six_realms::run(&mut io)?,
        "Orochi" => orochi::run(&mut io)?,
        "FallenSun" | "EternitySea" | "OtherWorldTwilight" | "EvoZone" => dungeons::run(&mut io, command)?,
        "HeroTest" => farming::hero_test(&mut io)?,
        "Hyakkiyakou" => farming::hyakkiyakou(&mut io)?,
        "Exploration" => exploration::run(&mut io)?,
        "BondlingFairyland" => farming::bondling(&mut io)?,
        "RealmRaid" => realm_raid::run(&mut io)?,
        "MemoryScrolls" => scrolls::run(&mut io)?,
        "KekkaiUtilize" | "KekkaiActivation" | "CollectiveMissions" | "Hunt" |
        "RyouToppa" | "AbyssShadows" | "DemonRetreat" | "GuildBanquet" |
        "GuildActivityMonitor" | "Dokan" => guild::run(&mut io, command)?,
        "ActivityShikigami" | "MetaDemon" | "FrogBoss" | "Restart" => activities::run(&mut io, command)?,
        _ => return Err(format!("unsupported native task: {command}").into()),
    }
    io.call(Action::Done)
}
