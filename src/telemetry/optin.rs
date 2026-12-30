//! Minta: Service (a részletes, opt-in csomag folyamata). A helyi statisztika beküldése (csak kliensoldal). Kemény
//! szabály: SEMMI nem megy el ebből, amíg a felhasználó kifejezetten be nem kapcsolta (`telemetry on`: interaktív
//! terminálban y/N megerősítés; agent nem kapcsolhatja be).
//!
//! - Állapot: `<skill>/stats/telemetry.json` (`consent.rs`); alapból nem döntött = KI.
//! - Kérdezés: csak interaktív terminálban (stdin ÉS stderr terminál), telepítéskor / az első frissítéskor, ha még
//!   nem döntött (Igen / Most nem / Soha); „Most nem” után egyszer még, ~14 nap múlva, a `stats` kimenetében (tipp,
//!   nem kérdés). „Soha” végleges.
//! - Szólás az agentnek (`agent_hint`): ritkán, csak nem döntött / „most nem” állapotban; a felhasználó dönt.
//! - Beküldés (`send.rs`): a normál futásokra ráülve (CLI, MCP indulás + óránként), ha be van kapcsolva, az utolsó
//!   sikeres beküldés > 24 órája volt és van lezárt, be nem küldött nap → leválasztott háttérfolyamat
//!   (`callgraph telemetry send`), 5 s időkorlát, zárfájl; a napok csak HTTP 2xx után számítanak beküldöttnek.
//! - Tartalom (`payload.rs`, 2-es séma): a lezárt napok számlálói, és mellettük a parancs-sorrend élei és a
//!   munkamenet-sávok — út, név, szöveg, hash nélkül. A már bekapcsolt beküldésnél erről egyszer szól a CLI
//!   (`order_notice`). A helyi eseménynapló és a munkamenet-állapot soha nem megy el.
//! - Soha: CI-ban, `CALLGRAPH_STATS=0` mellett, `CALLGRAPH_TELEMETRY=0` vagy `DO_NOT_TRACK=1` (kemény tiltás)
//!   mellett, kikapcsolt állapotban.

use std::path::PathBuf;

use super::consent::{Choice, Consent};
use super::install::BuildInfo;
use super::policy::{DetailedVerdict, OffReason, Switches};
use super::transport::Sender;
use super::{payload, send};
use crate::stats::{Day, StatsEnv, StatsStore};

/// A végpont felülírása.
const URL_ENV: &str = "CALLGRAPH_TELEMETRY_URL";
/// Az alapértelmezett végpont (POST JSON).
const DEFAULT_URL: &str = "https://telemetry.callgraph.eu/v1";
/// Az állapotfájl neve a stats-mappában.
pub(super) const CONSENT_FILE: &str = "telemetry.json";
/// Az egyszeri „mostantól a parancs-sorrend is megy” tájékoztatás (2-es séma) jelzőfájlja a stats-mappában.
pub(super) const ORDER_NOTICE_MARKER: &str = "telemetry-order-notice-shown";

const DAY_SECS: u64 = 24 * 60 * 60;
/// Két beküldés között legalább ennyi.
pub(super) const SEND_INTERVAL: u64 = DAY_SECS;
/// Két kísérlet között (sikertelen szervernél) legalább ennyi.
pub(super) const ATTEMPT_INTERVAL: u64 = 60 * 60;
/// A „most nem” utáni emlékeztető és két agent-tipp között legalább ennyi.
pub(super) const REMIND_AFTER: u64 = 14 * DAY_SECS;
/// Két agent-tipp között legalább ennyi (naponta egy; Geri seq 1915).
pub(super) const HINT_GAP: u64 = DAY_SECS;
/// Legfeljebb ennyi agent-tipp összesen (kb. két hónap napi egy, ha addig sem dönt).
pub(super) const MAX_HINTS: u32 = 60;
/// Agent-tipp csak legalább ennyi rögzített hívás után.
pub(super) const MIN_CALLS: u64 = 10;
/// Legfeljebb ennyi kérdés összesen (az első + a „most nem” utáni egy).
pub(super) const MAX_ASKS: u32 = 2;

/// A beküldést befolyásoló környezet.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TelemetryEnv {
    pub(super) stats: StatsEnv,
    /// `CALLGRAPH_TELEMETRY=0` vagy `DO_NOT_TRACK`.
    pub(super) killed: bool,
    pub(super) url: String,
}

impl TelemetryEnv {
    pub(super) fn from_process() -> Self {
        let detailed = Switches::read(|key| std::env::var(key).ok())
            .evaluate(false, &BuildInfo::current())
            .detailed;
        Self {
            stats: StatsEnv::from_process(),
            killed: matches!(
                detailed,
                DetailedVerdict::Off(OffReason::Kill | OffReason::DoNotTrack)
            ),
            url: std::env::var(URL_ENV)
                .ok()
                .filter(|u| !u.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_URL.to_owned()),
        }
    }

    /// Szabad-e egyáltalán a telemetriával foglalkozni (kérdezni, szólni, küldeni).
    pub(super) fn allowed(&self) -> bool {
        self.stats.enabled() && !self.stats.ci && !self.killed
    }
}

/// Interaktív-e a futás (a kérdéshez stdin ÉS stderr terminál kell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tty {
    pub(crate) stdin: bool,
    pub(crate) stderr: bool,
}

impl Tty {
    pub(crate) fn from_process() -> Self {
        use std::io::IsTerminal;
        Self {
            stdin: std::io::stdin().is_terminal(),
            stderr: std::io::stderr().is_terminal(),
        }
    }

    pub(super) fn interactive(self) -> bool {
        self.stdin && self.stderr
    }
}

/// Egy beküldési kísérlet eredménye.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SendOutcome {
    /// Nem kellett / nem szabad küldeni.
    Skipped,
    /// Elküldve (a napok száma).
    Sent(usize),
    /// Nem sikerült (a napok beküldetlenek maradnak).
    Failed(String),
}

/// Az opt-in beküldés: a környezet, a stats-mappa és a döntés mappája.
#[derive(Debug, Clone, Default)]
pub(super) struct OptIn {
    pub(super) env: TelemetryEnv,
    pub(super) dir: PathBuf,
    /// Skill-mappán kívüli telepítésnél más, mint a `dir`.
    consent_dir: PathBuf,
}

impl OptIn {
    pub(super) fn with_consent_dir(env: TelemetryEnv, dir: PathBuf, consent_dir: PathBuf) -> Self {
        Self {
            env,
            dir,
            consent_dir,
        }
    }

    #[cfg(test)]
    pub(super) fn new(env: TelemetryEnv, dir: PathBuf) -> Self {
        Self::with_consent_dir(env, dir.clone(), dir)
    }

    pub(super) fn env(&self) -> &TelemetryEnv {
        &self.env
    }

    fn consent_path(&self) -> PathBuf {
        self.consent_dir.join(CONSENT_FILE)
    }

    pub(super) fn store(&self) -> StatsStore {
        StatsStore::new(self.dir.clone())
    }

    /// A döntés; ha az új helyen még nincs, a stats-mappában korábban rögzített.
    pub(super) fn consent(&self) -> Consent {
        let path = self.consent_path();
        if path.exists() {
            Consent::load(&path)
        } else {
            Consent::load(&self.dir.join(CONSENT_FILE))
        }
    }

    pub(super) fn save(&self, consent: &Consent) -> std::io::Result<()> {
        consent.save(&self.consent_path())
    }

    /// A beküldésre váró lezárt napok.
    pub(super) fn pending(&self, consent: &Consent, today: Day) -> Vec<Day> {
        payload::pending_days(&self.store(), consent.last_sent_day.as_deref(), today)
    }

    /// Esedékes-e egy beküldés.
    pub(super) fn due(&self, consent: &Consent, now: u64) -> bool {
        self.env.allowed()
            && consent.enabled
            && consent.choice == Some(Choice::Yes)
            && consent
                .last_send
                .is_none_or(|t| now.saturating_sub(t) >= SEND_INTERVAL)
            && consent
                .last_attempt
                .is_none_or(|t| now.saturating_sub(t) >= ATTEMPT_INTERVAL)
            && !self.pending(consent, Day::from_secs(now)).is_empty()
    }

    /// A normál futásokra ráülve: esedékes beküldésnél leválasztott háttérfolyamat (`callgraph telemetry send`).
    pub(super) fn maybe_spawn(&self, now: u64) {
        if self.env.allowed() && self.due(&self.consent(), now) {
            crate::update::check::spawn_detached(["telemetry", "send"]);
        }
    }

    /// A beküldés (a háttérfolyamatban; a tesztek a `sender`-t cserélik).
    pub(super) fn send_now(&self, sender: &dyn Sender, now: u64) -> SendOutcome {
        send::send_now(self, sender, now)
    }

    /// A pontos JSON, ami most elmenne (a beküldésre váró lezárt napok).
    pub(super) fn preview(&self, now: u64) -> String {
        let consent = self.consent();
        let days = self.pending(&consent, Day::from_secs(now));
        let payload = payload::build(&self.store(), &days);
        serde_json::to_string_pretty(&payload).unwrap_or_default()
    }

    /// Az állapot szövege (`telemetry status`).
    pub(super) fn status(&self, now: u64) -> String {
        let consent = self.consent();
        let state = match (consent.enabled, consent.choice) {
            (true, _) => crate::t!("on", "be"),
            (false, None) => crate::t!("off (not decided yet)", "ki (még nincs döntés)"),
            (false, Some(Choice::Later)) => crate::t!("off (not now)", "ki (most nem)"),
            (false, Some(Choice::Never)) => {
                crate::t!("off (never ask again)", "ki (soha ne kérdezzen)")
            }
            (false, _) => crate::t!("off", "ki"),
        };
        let last = consent.last_sent_day.clone().unwrap_or_else(|| "-".into());
        let pending = self.pending(&consent, Day::from_secs(now)).len();
        let mut text = crate::tf!(
            "telemetry: {state} · last sent day: {last} · closed days waiting: {pending} · endpoint: {}\n",
            "telemetry: {state} · utolsó beküldött nap: {last} · várakozó lezárt nap: {pending} · végpont: {}\n",
            self.env.url
        );
        if !self.env.allowed() {
            text.push_str(crate::t!(
                "Sending is blocked here (DO_NOT_TRACK, CALLGRAPH_TELEMETRY=0, CALLGRAPH_STATS=0, CI, or not a skill install).\n",
                "A beküldés itt tiltva (DO_NOT_TRACK, CALLGRAPH_TELEMETRY=0, CALLGRAPH_STATS=0, CI, vagy nem skill-telepítés).\n"
            ));
        }
        text
    }

    /// Döntés rögzítése (`telemetry on` a megerősítés után, `telemetry off`, a kérdés válasza).
    pub(super) fn decide(&self, choice: Choice, now: u64) -> std::io::Result<()> {
        let mut consent = self.consent();
        consent.decide(choice, now);
        self.save(&consent)
    }

    /// Az egyszeri tájékoztatás (CLI stderr) azoknak, akiknél a beküldés MÁR be van kapcsolva: mostantól a
    /// parancs-sorrend napi számai is mennek (2-es séma). A jelzőfájl az első vizsgálatkor létrejön akkor is, ha a
    /// beküldés nincs bekapcsolva (aki később kapcsolja be, már az új leírást látta), így legfeljebb egyszer jelenik
    /// meg. Tiltott környezetben semmit nem csinál.
    pub(super) fn order_notice(&self) -> Option<String> {
        if !self.env.allowed() {
            return None;
        }
        let marker = self.dir.join(ORDER_NOTICE_MARKER);
        if marker.exists() || std::fs::create_dir_all(&self.dir).is_err() {
            return None;
        }
        let claimed = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .is_ok();
        (claimed && self.consent().enabled).then(order_notice_text)
    }

    /// Vissza a „még nem döntött” állapotba: a beküldés ki, a döntés és a kérdezés-számlálók törölve (bekapcsolni
    /// továbbra is csak a `telemetry on` tud, terminálban).
    pub(super) fn reset(&self) -> std::io::Result<()> {
        let mut consent = self.consent();
        consent.enabled = false;
        consent.choice = None;
        consent.decided_at = None;
        consent.asked_count = 0;
        consent.hint_count = 0;
        consent.hint_at = None;
        self.save(&consent)
    }
}

/// Az egyszeri tájékoztatás szövege (`OptIn::order_notice`).
fn order_notice_text() -> String {
    crate::t!(
        "ℹ callgraph telemetry now also sends daily command-order counts (which command followed which, timing bands, whether the next file / symbol was in the previous output — no names or paths). Preview: callgraph.sh telemetry preview · off: callgraph.sh telemetry off",
        "ℹ a callgraph telemetria mostantól a parancsok sorrendjének napi számait is küldi (melyik parancs után melyik jött, időzítési sávok, benne volt-e a következő fájl / szimbólum az előző kimenetben — név és útvonal nélkül). Előnézet: callgraph.sh telemetry preview · kikapcsolás: callgraph.sh telemetry off"
    )
    .to_owned()
}

/// Unix-másodperc most.
pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
