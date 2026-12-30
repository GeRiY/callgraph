//! Minta: Service (a napi csomag folyamata, mindkét szinten). A helyi statisztikából számolt beküldés (csak
//! kliensoldal). Két szint (`tier/`): az ALAP (3-as séma, arányok és sávok) mindenkinek, aki nem mondott nemet, de
//! csak miután ember látta a tájékoztatást (`notice.rs`), a következő naptól; a RÉSZLETES (2-es séma) csak annak,
//! aki a `telemetry on`-t interaktív terminálban y/N-nel megerősítette (agent nem kapcsolhatja be).
//!
//! - Állapot: `<stats>/telemetry.json` (`consent.rs`): döntés, tájékoztatás napja, beküldések.
//! - Szólás az agentnek (`agent_hint`): ritkán, csak nem döntött állapotban és amíg a tájékoztatás nem jelent meg.
//! - Beküldés (`send.rs`): a normál futásokra ráülve (CLI, MCP indulás + óránként), ha az utolsó sikeres beküldés
//!   több mint 24 órája volt és van lezárt, be nem küldött nap → leválasztott háttérfolyamat (`callgraph telemetry send`),
//!   5 s időkorlát, zárfájl; a napok csak HTTP 2xx után számítanak beküldöttnek.
//! - Soha: CI-ban, `CALLGRAPH_STATS=0`, `CALLGRAPH_TELEMETRY=0`, `DO_NOT_TRACK=1`, `telemetry off` mellett; az
//!   alap-szint a `CALLGRAPH_COUNT=0` / `CALLGRAPH_UPDATE_CHECK=0` mellett sem. A döntés helye a `policy.rs`.

use std::path::PathBuf;

use super::consent::{Choice, Consent, said_never};
use super::install::BuildInfo;
use super::payload;
use super::policy::{DetailedVerdict, OffReason, PacketVerdict, Switches};
use super::send;
use super::tier;
use super::transport::Sender;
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
    /// A környezet kapcsolói (a csomag döntéséhez).
    pub(super) switches: Switches,
    /// A build-őr (fejlesztői / check-build): az alap-szint nem megy.
    pub(super) build_off: Option<OffReason>,
}

impl TelemetryEnv {
    pub(super) fn from_process() -> Self {
        let switches = Switches::read(|key| std::env::var(key).ok());
        let build = BuildInfo::current();
        let detailed = switches.evaluate(false, &build).detailed;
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
            switches,
            build_off: build.guard(),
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

/// A beküldés: a környezet, a stats-mappa és a döntés mappája.
#[derive(Debug, Clone, Default)]
pub(super) struct OptIn {
    pub(super) env: TelemetryEnv,
    pub(super) dir: PathBuf,
    /// Skill-mappán kívüli telepítésnél más, mint a `dir`.
    consent_dir: PathBuf,
    /// Ezek bármelyikében a „ki” döntés itt is érvényes (kézi bináris mellett a skill-telepítés neme).
    consent_files: Vec<PathBuf>,
}

impl OptIn {
    pub(super) fn with_consent_dir(env: TelemetryEnv, dir: PathBuf, consent_dir: PathBuf) -> Self {
        Self {
            env,
            dir,
            consent_dir,
            consent_files: Vec::new(),
        }
    }

    pub(super) fn with_consent_files(mut self, files: Vec<PathBuf>) -> Self {
        self.consent_files = files;
        self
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

    /// Kifejezett nem (`telemetry off` / „soha”), bármelyik állapotfájlban.
    fn refused_with(&self, consent: &Consent) -> bool {
        consent.refused()
            || self
                .consent_files
                .iter()
                .any(|file| Consent::load(file).refused())
    }

    /// A tárolt döntés kifejezett nem.
    pub(super) fn refused(&self) -> bool {
        self.refused_with(&self.consent())
    }

    /// A csomag döntése (`policy::Policy::packet`).
    pub(super) fn verdict(&self, consent: &Consent, today: Day) -> PacketVerdict {
        let refused = self.refused_with(consent);
        // a build-őr külön jön (`build_off`): itt kiadási build
        let release = BuildInfo {
            debug: false,
            version: "",
        };
        let mut policy = self.env.switches.evaluate(refused, &release);
        if policy.detailed == DetailedVerdict::Allowed {
            if self.env.killed {
                policy.detailed = DetailedVerdict::Off(OffReason::Kill);
            } else if self.env.stats.ci {
                policy.detailed = DetailedVerdict::Off(OffReason::Ci);
            }
        }
        policy.packet(
            self.env.stats.enabled(),
            self.env.build_off,
            consent.choice,
            consent.notice_day,
            today,
        )
    }

    /// A beküldésre váró lezárt napok (amíg nem megy semmi: üres).
    pub(super) fn pending(&self, consent: &Consent, today: Day) -> Vec<Day> {
        tier::of(self.verdict(consent, today))
            .map_or_else(Vec::new, |tier| tier.pending(&self.store(), consent, today))
    }

    /// Esedékes-e egy beküldés.
    pub(super) fn due(&self, consent: &Consent, now: u64) -> bool {
        // `telemetry on` nélkül az `enabled` hamis; a két mező ellentmondásánál nem küldünk
        self.env.allowed()
            && consent.enabled == (consent.choice == Some(Choice::Yes))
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

    /// A pontos JSON, ami most elmenne (a beküldésre váró lezárt napok). Ha csak a tájékoztatás vagy a lezárt nap
    /// hiányzik, az ok után minta is jön (ugyanaz az alak); kapcsoló / őr mellett csak az ok. Nem ír és nem küld.
    pub(super) fn preview(&self, now: u64) -> String {
        let consent = self.consent();
        let today = Day::from_secs(now);
        let verdict = self.verdict(&consent, today);
        let why = self.why(verdict, &consent);
        let Some(tier) = tier::of(verdict) else {
            return match verdict {
                PacketVerdict::NoticePending | PacketVerdict::NoticeToday => {
                    self.sample(&consent, today, &why)
                }
                _ => crate::tf!(
                    "packet: nothing would be sent — {why}",
                    "csomag: semmi nem menne el — {why}"
                ),
            };
        };
        let days = tier.pending(&self.store(), &consent, today);
        if days.is_empty() {
            let why = crate::t!("no closed day is waiting", "nincs várakozó lezárt nap");
            let body = tier.body(&self.store(), &[today], true).unwrap_or_default();
            return today_sample(why, &body);
        }
        tier.body(&self.store(), &days, true).unwrap_or_default()
    }

    /// Minta a tájékoztatás előtti / napi állapotban: a korábbi lezárt napokból (ezek nem mennek el), különben a mai
    /// nap eddigi számaiból.
    fn sample(&self, consent: &Consent, today: Day, why: &str) -> String {
        let store = self.store();
        let closed: Vec<Day> =
            payload::pending_days(&store, consent.last_sent_day.as_deref(), today)
                .into_iter()
                .filter(|day| store.day_counters(*day).values().any(|c| c.calls > 0))
                .collect();
        let Some(tier) = tier::of(PacketVerdict::Basic) else {
            return String::new();
        };
        let days: &[Day] = if closed.is_empty() {
            std::slice::from_ref(&today)
        } else {
            &closed
        };
        let body = tier.body(&store, days, true).unwrap_or_default();
        if closed.is_empty() {
            return today_sample(why, &body);
        }
        crate::tf!(
            "packet: nothing is sent yet — {why}; a sample from earlier days (days before the notice are never sent):\n{body}",
            "csomag: még semmi nem megy el — {why}; minta korábbi napokból (a tájékoztatás előtti napok soha nem mennek el):\n{body}"
        )
    }

    /// A kikapcsolás / várakozás oka, a tárolt „soha” döntést a nevén.
    fn why(&self, verdict: PacketVerdict, consent: &Consent) -> String {
        blocked_text(verdict, said_never(consent.clone(), &self.consent_files))
    }

    /// Miért nem ment most semmi (`telemetry send` kézzel futtatva).
    pub(super) fn skip_reason(&self, now: u64) -> String {
        let consent = self.consent();
        let today = Day::from_secs(now);
        let verdict = self.verdict(&consent, today);
        if let PacketVerdict::Off(_) = verdict {
            let why = self.why(verdict, &consent);
            return crate::tf!("blocked by {why}", "tiltja: {why}");
        }
        if tier::of(verdict).is_none() {
            return self.why(verdict, &consent);
        }
        let why = if self.pending(&consent, today).is_empty() {
            crate::t!("nothing waiting", "nincs mit küldeni")
        } else if !self.due(&consent, now) {
            crate::t!("not due yet", "még nem esedékes")
        } else {
            crate::t!("another send is running", "egy másik beküldés fut")
        };
        why.to_owned()
    }

    /// A `telemetry notice` utáni sor: itt ki van kapcsolva, vagy a kiírás terminál híján nem számított.
    pub(super) fn notice_note(&self, terminal: bool, now: u64) -> Option<String> {
        let consent = self.consent();
        let verdict = self.verdict(&consent, Day::from_secs(now));
        match verdict {
            PacketVerdict::Off(_) => {
                let why = self.why(verdict, &consent);
                Some(crate::tf!(
                    "(statistics are currently off here: {why})",
                    "(a statisztika itt most ki van kapcsolva: {why})"
                ))
            }
            PacketVerdict::NoticePending if !terminal => Some(
                crate::t!(
                    "(not counted as shown: this is not a terminal)",
                    "(nem számít látottnak: ez nem terminál)"
                )
                .to_owned(),
            ),
            _ => None,
        }
    }

    /// Az állapot szövege (`telemetry status`): szint, tájékoztatás, utolsó nap, és hogy a csomag megy-e.
    pub(super) fn status(&self, now: u64) -> String {
        let consent = self.consent();
        let today = Day::from_secs(now);
        let verdict = self.verdict(&consent, today);
        let level = match consent.choice {
            Some(Choice::Yes) => "detailed",
            Some(Choice::Off | Choice::Never) => crate::t!("off", "ki"),
            None | Some(Choice::Later) => "basic",
        };
        let notice = consent.notice_day.map_or_else(
            || crate::t!("not shown", "még nem jelent meg").to_owned(),
            |day| crate::tf!("shown {day}", "megjelent: {day}"),
        );
        let last = consent.last_sent_day.clone().unwrap_or_else(|| "-".into());
        let waiting = self.pending(&consent, today).len();
        let packet = if tier::of(verdict).is_some() {
            crate::t!("on", "be").to_owned()
        } else {
            let why = self.why(verdict, &consent);
            crate::tf!("off ({why})", "ki ({why})")
        };
        crate::tf!(
            "telemetry: {level} · notice: {notice} · last sent day: {last} · closed days waiting: {waiting} · endpoint: {}\npacket: {packet}\n",
            "telemetria: {level} · tájékoztatás: {notice} · utolsó beküldött nap: {last} · várakozó lezárt nap: {waiting} · végpont: {}\ncsomag: {packet}\n",
            self.env.url
        )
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
    pub(super) fn reset(&self, now: u64) -> std::io::Result<()> {
        let mut consent = self.consent();
        consent.enabled = false;
        consent.choice = None;
        consent.decided_at = None;
        consent.asked_count = 0;
        consent.hint_count = 0;
        consent.hint_at = None;
        // aki már látta a tájékoztatást, annál a küldés mától számít újra: a kikapcsolt időszak napjai soha nem mennek
        if consent.notice_day.is_some() {
            consent.notice_day = Some(Day::from_secs(now));
        }
        self.save(&consent)
    }
}

/// A mai nap eddigi számaiból készült minta a fejsorával.
fn today_sample(why: &str, body: &str) -> String {
    crate::tf!(
        "packet: nothing is sent yet — {why}; today so far would look like this:\n{body}",
        "csomag: még semmi nem megy el — {why}; a mai nap eddig így festene:\n{body}"
    )
}

/// Miért nem megy csomag (a kapcsoló neve, vagy a tájékoztatás állapota).
fn blocked_text(verdict: PacketVerdict, never: bool) -> String {
    match verdict {
        PacketVerdict::Off(reason) => reason.shown(never).to_owned(),
        PacketVerdict::NoticePending => {
            let cmd = crate::telemetry::command_name();
            crate::tf!(
                "the notice has not been shown on a terminal yet (run: {cmd} telemetry notice)",
                "a tájékoztatás még nem jelent meg terminálban (futtasd: {cmd} telemetry notice)"
            )
        }
        PacketVerdict::NoticeToday => crate::t!(
            "the notice was shown today, the first send is tomorrow",
            "a tájékoztatás ma jelent meg, az első küldés holnap"
        )
        .to_owned(),
        PacketVerdict::Basic | PacketVerdict::Detailed => String::new(),
    }
}

/// Az egyszeri tájékoztatás szövege (`OptIn::order_notice`).
fn order_notice_text() -> String {
    let cmd = crate::telemetry::command_name();
    crate::tf!(
        "ℹ callgraph telemetry now also sends daily command-order counts (which command followed which, timing bands, whether the next file / symbol was in the previous output — no names or paths). Preview: {cmd} telemetry preview · off: {cmd} telemetry off",
        "ℹ a callgraph telemetria mostantól a parancsok sorrendjének napi számait is küldi (melyik parancs után melyik jött, időzítési sávok, benne volt-e a következő fájl / szimbólum az előző kimenetben — név és útvonal nélkül). Előnézet: {cmd} telemetry preview · kikapcsolás: {cmd} telemetry off"
    )
}

/// Unix-másodperc most.
pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
