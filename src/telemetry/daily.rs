//! Minta: Service (a napi ping folyamata). Összeköti a Policy-t, a Repository-t, a Buildert és az Adaptert. A forró
//! úton naponta legfeljebb egy kis fájl olvasása / írása történik (a napot memóriában is megjegyzi).

use std::path::PathBuf;
use std::sync::Mutex;

use super::consent::Consent;
use super::install::{BuildInfo, InstallMode};
use super::ping::{Plan, Query, Via};
use super::policy::{OffReason, PingVerdict, Switches};
use super::state::{State, StateStore};
use super::transport::{CHECK_URL, NoSender, PingSender};
use crate::stats::{CommandKind, Day, StatsStore};
use crate::update::usage::day_number;

/// A ping beállításai (DI: a tesztek maguk adják).
pub(super) struct PingConfig {
    pub(super) switches: Switches,
    pub(super) build: BuildInfo,
    pub(super) consent_files: Vec<PathBuf>,
    /// `None`: nincs hová írni az állapotot.
    pub(super) state: Option<StateStore>,
    /// A helyi statisztika (`None`: kikapcsolva).
    pub(super) stats: Option<StatsStore>,
    pub(super) version: String,
    pub(super) platform: String,
    pub(super) inst: InstallMode,
}

pub(super) struct DailyPing {
    config: PingConfig,
    sender: Box<dyn PingSender>,
    /// A már elintézett nap.
    done: Mutex<Option<i64>>,
}

impl DailyPing {
    pub(super) fn new(config: PingConfig, sender: Box<dyn PingSender>) -> Self {
        Self {
            config,
            sender,
            done: Mutex::new(None),
        }
    }

    /// Soha nem küld (tesztek, beágyazott szerver).
    pub(super) fn disabled() -> Self {
        Self::new(
            PingConfig {
                switches: Switches::default(),
                build: BuildInfo {
                    debug: true,
                    version: "",
                },
                consent_files: Vec::new(),
                state: None,
                stats: None,
                version: String::new(),
                platform: String::new(),
                inst: InstallMode::Manual,
            },
            Box::new(NoSender),
        )
    }

    /// A döntés a tárolt hozzájárulással együtt.
    fn verdict(&self) -> PingVerdict {
        let refused = self
            .config
            .consent_files
            .iter()
            .any(|file| Consent::load(file).refused());
        let verdict = self
            .config
            .switches
            .evaluate(refused, &self.config.build)
            .ping;
        match verdict {
            PingVerdict::Off(_) => verdict,
            _ if self.config.state.is_none() => PingVerdict::Off(OffReason::NoStateDir),
            _ => verdict,
        }
    }

    fn plan(&self, verdict: PingVerdict, state: &State, today: i64, via: Via) -> Option<Plan> {
        let query = Query {
            version: &self.config.version,
            platform: &self.config.platform,
            inst: self.config.inst,
        };
        let mut plan = query.plan(verdict, state, today, via, &|day| self.calls(day))?;
        // helyi statisztika nélkül (`CALLGRAPH_STATS=0`) nincs hívás-szám: a `c` (az utolsó mező) kimarad
        if self.config.stats.is_none()
            && let Some(end) = plan.query.find("&c=")
        {
            plan.query.truncate(end);
        }
        Some(plan)
    }

    /// Egy nap hívásai a helyi statisztikából (a hookok automatikus hívásai nélkül).
    fn calls(&self, day: i64) -> u64 {
        let Some(stats) = &self.config.stats else {
            return 0;
        };
        let day = Day::from_secs(u64::try_from(day).unwrap_or(0) * 86_400);
        stats
            .day_counters(day)
            .into_iter()
            .filter(|(command, _)| *command != CommandKind::Hook)
            .map(|(_, counters)| counters.calls)
            .sum()
    }

    /// Egy valódi használat után: ha ma még nem volt ping, elkönyveli a napot és elküldi. Hibát nem ad.
    pub(super) fn after_use(&self, now: u64, via: Via) {
        let Some(store) = &self.config.state else {
            return;
        };
        // környezeti kapcsoló vagy build-őr: egyetlen fájlt sem olvasunk
        let env_only = self
            .config
            .switches
            .evaluate(false, &self.config.build)
            .ping;
        if matches!(env_only, PingVerdict::Off(_)) {
            return;
        }
        let today = day_number(now);
        let Ok(mut done) = self.done.lock() else {
            return;
        };
        if *done == Some(today) {
            return;
        }
        let verdict = self.verdict();
        let Some(plan) = self.plan(verdict, &store.load(), today, via) else {
            *done = Some(today);
            return;
        };
        // előbb a nap elkönyvelése: párhuzamos futások ne küldjenek még egyet, és mentés nélkül (írásvédett
        // mappa) ne küldjünk minden futáskor
        if store.save(&plan.next).is_err() {
            return;
        }
        *done = Some(today);
        self.sender.send(plan.query);
    }

    /// A `telemetry status` sora.
    pub(super) fn status_line(&self) -> String {
        match self.verdict() {
            PingVerdict::Send => crate::t!(
                "ping: on (at most once a day, no identifier)",
                "ping: be (naponta legfeljebb egyszer, azonosító nélkül)"
            )
            .to_owned(),
            PingVerdict::CiOnly => crate::t!(
                "ping: on (CI: only the ci=1 form)",
                "ping: be (CI: csak a ci=1 alak)"
            )
            .to_owned(),
            PingVerdict::Off(reason) => off_line(reason),
        }
    }

    /// A `telemetry preview` sora: a mai első használat pontos kérése (nem ír semmit).
    pub(super) fn preview_line(&self, now: u64) -> String {
        let verdict = self.verdict();
        if let PingVerdict::Off(reason) = verdict {
            return off_line(reason);
        }
        let state = self
            .config
            .state
            .as_ref()
            .map(StateStore::load)
            .unwrap_or_default();
        let today = day_number(now);
        if let Some(plan) = self.plan(verdict, &state, today, Via::Cli) {
            return format!("ping: GET {CHECK_URL}?{}", plan.query);
        }
        let query = self
            .plan(verdict, &state, today + 1, Via::Cli)
            .map(|plan| plan.query)
            .unwrap_or_default();
        crate::tf!(
            "ping: already sent today; tomorrow's first use would send: GET {CHECK_URL}?{query}",
            "ping: ma már elment; a holnapi első használat ezt küldené: GET {CHECK_URL}?{query}"
        )
    }
}

fn off_line(reason: OffReason) -> String {
    format!("ping: {} ({})", crate::t!("off", "ki"), reason.label())
}
