//! Minta: Facade. A program többi része csak a `Telemetry` típuson keresztül éri el a küldéseket: a napi,
//! azonosító nélküli pinget (`daily.rs`) és a napi csomagot (`optin.rs` + `tier/`): alapból a sávos „basic”, a
//! tájékoztatás (`notice.rs`) utáni naptól; `telemetry on` után a részletes. Kikapcsolók és build-őr: `policy.rs`.

mod bands;
mod consent;
mod daily;
mod install;
mod notice;
mod optin;
mod payload;
mod ping;
mod policy;
mod prompt;
mod send;
mod state;
mod tier;
mod transport;

#[cfg(test)]
mod daily_tests;
#[cfg(test)]
mod optin_tests;

pub(crate) use bands::{OutputBand, RankBand};
pub(crate) use consent::Choice;
pub(crate) use optin::{SendOutcome, Tty, now_secs};
pub(crate) use ping::Via;
pub(crate) use prompt::decided_line;

use std::io::{BufRead, Write};

use daily::{DailyPing, PingConfig};
use install::{BuildInfo, InstallMode, Locations};
use optin::{OptIn, TelemetryEnv};
use policy::Switches;
use state::StateStore;
use transport::{DetachedSender, HttpSender, PingSender, ThreadSender};

use crate::skill::SkillHome;
use crate::stats::StatsStore;
use crate::update::{BACKGROUND_TIMEOUT, HttpFetcher, InstallTarget, Platform, Version};

/// A telemetria homlokzata.
pub(crate) struct Telemetry {
    optin: OptIn,
    ping: DailyPing,
}

impl Telemetry {
    /// CLI: a ping leválasztott gyerekfolyamatból megy.
    pub(crate) fn from_env(home: &SkillHome) -> Self {
        Self::build(home, Box::new(DetachedSender))
    }

    /// MCP-szerver: a ping háttérszálon megy.
    pub(crate) fn for_server(home: &SkillHome) -> Self {
        Self::build(home, Box::new(ThreadSender))
    }

    /// Semmit nem küld és nem ír (tesztek, beágyazott szerver).
    pub(crate) fn disabled() -> Self {
        Self {
            optin: OptIn::default(),
            ping: DailyPing::disabled(),
        }
    }

    fn build(home: &SkillHome, sender: Box<dyn PingSender>) -> Self {
        let env = TelemetryEnv::from_process();
        let mode = InstallMode::detect(InstallTarget::current().is_some(), home.dir());
        let locations = Locations::resolve(
            mode,
            home.dir(),
            env.stats.dir.as_deref(),
            std::env::consts::OS,
            |key| std::env::var_os(key),
        );
        let stats_dir = env.stats.data_dir(home);
        let stats = env
            .stats
            .enabled()
            .then(|| StatsStore::new(stats_dir.clone()));
        let consent_files = locations.consent_files.clone();
        let consent_dir = locations.consent_dir;
        let ping = DailyPing::new(
            PingConfig {
                switches: Switches::read(|key| std::env::var(key).ok()),
                build: BuildInfo::current(),
                consent_files: locations.consent_files,
                state: locations
                    .state
                    .map(|file| StateStore::new(file, locations.create_dir)),
                stats,
                version: Version::current().to_string(),
                platform: Platform::current().dir(),
                inst: mode,
            },
            sender,
        );
        let optin =
            OptIn::with_consent_dir(env, stats_dir, consent_dir).with_consent_files(consent_files);
        Self { optin, ping }
    }

    /// A tájékoztatás szövege (a kifejezett `telemetry notice` mindig megmutatja).
    pub(crate) fn notice_text() -> &'static str {
        notice::text()
    }

    /// A tájékoztatás kiírása, ha még nem látta és `terminal` (a stderr terminál); `true`, ha most kiírta.
    pub(crate) fn notice(&self, terminal: bool, now: u64, err: &mut dyn Write) -> bool {
        self.optin.show_notice(terminal, now, err)
    }

    /// Egy valódi használat után (CLI-parancs, MCP-eszközhívás): a napi ping, ha esedékes.
    pub(crate) fn after_use(&self, now: u64, via: Via) {
        self.ping.after_use(now, via);
    }

    /// A háttér-gyerek (`usage-check --background`): csak a ping saját query-je mehet ki.
    pub(crate) fn send_ping(query: &str) {
        if ping::is_ping_query(query) {
            transport::send_now(&HttpFetcher::new(BACKGROUND_TIMEOUT), query);
        }
    }

    /// Lehet-e a saját (számoló) frissítő szerver az első a forrásláncban.
    pub(crate) fn update_server_allowed() -> bool {
        // a kifejezett nem (`telemetry off` / „soha”) után a frissítés-keresés sem megy a számláló szerverre
        Switches::read(|key| std::env::var(key).ok()).counted_update()
            && !Self::disabled_by_choice(&SkillHome::from_env())
    }

    /// A tárolt döntés kifejezett nem.
    fn disabled_by_choice(home: &SkillHome) -> bool {
        Self::build(home, Box::new(ThreadSender)).optin.refused()
    }

    /// Szabad-e a részletes telemetriával foglalkozni (kérdezni, szólni, küldeni).
    pub(crate) fn allowed(&self) -> bool {
        self.optin.env().allowed()
    }

    /// Még nem döntött (vagy „most nem”), és a tájékoztatást sem látta.
    pub(crate) fn decision_open(&self) -> bool {
        let consent = self.optin.consent();
        consent.open() && consent.notice_day.is_none()
    }

    /// `telemetry status`: a részletes csomag állapota és a ping sora.
    pub(crate) fn status(&self, now: u64) -> String {
        format!("{}{}\n", self.optin.status(now), self.ping.status_line())
    }

    /// `telemetry preview`: a részletes csomag pontos JSON-ja és a mai ping pontos kérése.
    pub(crate) fn preview(&self, now: u64) -> String {
        format!(
            "{}\n{}",
            self.optin.preview(now),
            self.ping.preview_line(now)
        )
    }

    pub(crate) fn reset(&self, now: u64) -> std::io::Result<()> {
        self.optin.reset(now)
    }

    pub(crate) fn decide(&self, choice: Choice, now: u64) -> std::io::Result<()> {
        self.optin.decide(choice, now)
    }

    pub(crate) fn confirm_on(
        &self,
        tty: Tty,
        input: &mut dyn BufRead,
        err: &mut dyn Write,
        now: u64,
    ) -> Result<bool, String> {
        self.optin.confirm_on(tty, input, err, now)
    }

    /// A részletes csomag beküldése (a háttérfolyamatban).
    pub(crate) fn send_detailed(&self, now: u64) -> SendOutcome {
        self.optin.send_now(&HttpSender, now)
    }

    /// Miért maradt ki a beküldés (`telemetry send` kézzel futtatva).
    pub(crate) fn skip_reason(&self, now: u64) -> String {
        self.optin.skip_reason(now)
    }

    /// A `telemetry notice` utáni sor, ha a kiírás nem számított.
    pub(crate) fn notice_note(&self, terminal: bool, now: u64) -> Option<String> {
        self.optin.notice_note(terminal, now)
    }

    pub(crate) fn maybe_spawn(&self, now: u64) {
        self.optin.maybe_spawn(now);
    }

    pub(crate) fn stats_hint(&self, now: u64) -> Option<String> {
        self.optin.stats_hint(now)
    }

    pub(crate) fn agent_hint(&self, now: u64) -> Option<String> {
        self.optin.agent_hint(now)
    }

    pub(crate) fn order_notice(&self) -> Option<String> {
        self.optin.order_notice()
    }
}

/// A parancs neve a felhasználónak szóló sorokban (skill-telepítés: `callgraph.sh`, különben `callgraph`).
pub(crate) fn command_name() -> &'static str {
    static NAME: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let home = SkillHome::from_env();
        InstallMode::detect(InstallTarget::current().is_some(), home.dir()).command_name()
    })
}

/// A helyi statisztika mappája skill-mappán kívüli telepítésnél (MCPB: a csomag mappája; kézi bináris: a
/// platform adatmappája).
pub(crate) fn local_stats_dir(home: &SkillHome) -> Option<std::path::PathBuf> {
    if InstallMode::detect(false, home.dir()) == InstallMode::Mcpb {
        return Some(home.stats_dir());
    }
    install::platform_data_dir(std::env::consts::OS, |key| std::env::var_os(key))
        .map(|dir| dir.join("stats"))
}
