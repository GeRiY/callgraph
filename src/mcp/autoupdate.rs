//! Frissítés az MCP-szerverből, két módon (a stdout a protokollé: ide soha semmi nem kerül, csak a stderr-re).
//!
//! 1. `callgraph mcp --auto-update` (opt-in): a szerver AZONNAL indul a jelenlegi binárissal (a kliens indítási
//!    időkorlátját semmi nem tartja fel); a frissítés háttér-szálon fut: 6 óránként legfeljebb egyszer
//!    (`update-check.json`, `decide_auto`) megnézi a legutóbbi kiadást; ha újabb, letölti, a `SHA256SUMS` szerint
//!    ellenőrzi (kötelező) és telepíti — pontosan mint a `self-update` (bináris + skill-fájlok, a felhasználói adat
//!    marad). Munkamenet közben NEM indul újra (nincs `exec`, Windowson sem): a következő eszköz-eredmény végére
//!    egy sor kerül, hogy a telepített verzió az MCP-szerver újraindításakor lép életbe (`/mcp` → reconnect); a
//!    következő szerverindítás már az új binárist használja. Bármilyen hibánál (offline, rate limit, eltérő összeg,
//!    jogosultság) egy sor a stderr-re, és a szerver a jelenlegi verzióval fut tovább.
//! 2. Mindkét módban: ha a gyorsítótár 6 óránál régebbi, egy eszközhívás leválasztott háttér-ellenőrzést indít (mint a
//!    `callgraph.sh`; a kérést nem várja meg semmi), és ha újabb verzió van (dev-buildről újabb dev-build is), a
//!    következő sikeres eszköz-eredmény végére egy egysoros, az agentnek címzett értesítés kerül — verziónként
//!    legfeljebb 4 óránként, a `callgraph.sh` és a hookok értesítésétől függetlenül (`update::check::Channel::Mcp`).
//!
//! Mindkettő kikapcsolva: `CALLGRAPH_UPDATE_CHECK=0`, `CI`, illetve skill-telepítésen kívül (`CheckEnv`).
//! Csak a skill-mappába ír (állapotfájl, telepítés), projekt-fájlokba soha.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(test)]
use super::request::ShowQuery;
use super::runner::{Decorated, QueryRunner, push_line};
use crate::cli::commands::SelfUpdateCommand;
use crate::skill::SkillHome;
use crate::update::Version;
use crate::update::check::{Channel, CheckEnv, CheckState, UpdateCheck, decide_auto, now_secs};

/// A kapcsoló az MCP-kliens konfigurációjában: `"args": ["mcp", "--auto-update"]`.
pub(crate) const AUTO_UPDATE_FLAG: &str = "--auto-update";

/// Régi újraindítás-jelző: ha be van állítva, nincs frissítési lépés (a környezeti kapcsoló megmaradt).
pub(crate) const REEXEC_ENV: &str = "CALLGRAPH_MCP_REEXEC";

// ---------------------------------------------------------------------------------------------------------------
// 1. `--auto-update`

/// A frissítés végrehajtója (DI: a teszt hálózat nélküli hamisítványt ad): `Ok(Some((verzió, új bináris)))`,
/// ha telepített; `Ok(None)`, ha nincs újabb; `Err(üzenet)` bármilyen hibánál (akkor semmi nem települt).
pub(crate) trait Updater {
    fn update(&self) -> Result<Option<(Version, PathBuf)>, String>;
}

/// Az éles végrehajtó: a `self-update` logikája rövid időkorlátokkal; csak hívásra jön létre.
struct SelfUpdater(SkillHome);

impl Updater for SelfUpdater {
    fn update(&self) -> Result<Option<(Version, PathBuf)>, String> {
        SelfUpdateCommand::for_auto_update(self.0.clone())
            .update_if_newer()
            .map_err(|e| e.message)
    }
}

/// Az indításkori lépés eredménye.
#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    /// Nem kellett próbálkozni (kikapcsolva, újraindított folyamat, ma már próbálta, friss gyorsítótár).
    Skipped,
    /// Megnézte: nincs újabb.
    UpToDate,
    /// Telepítette: újra kell indulni az új binárissal.
    Updated { version: Version, binary: PathBuf },
    /// Nem sikerült (semmi nem települt): a jelenlegi verzióval folytatjuk.
    Failed(String),
}

/// Az `--auto-update` döntése a függőségeivel (állapotfájl, környezet, újraindítás-jelző, saját verzió).
pub(crate) struct AutoUpdate {
    file: PathBuf,
    env: CheckEnv,
    reexec: bool,
    current: Version,
}

impl AutoUpdate {
    /// A valódi környezet: a skill-mappa állapotfájlja, a folyamat környezete és a `CALLGRAPH_MCP_REEXEC`.
    pub(crate) fn from_env(home: &SkillHome) -> Self {
        let reexec = std::env::var_os(REEXEC_ENV).is_some_and(|v| !v.is_empty());
        Self::new(home, CheckEnv::from_process(), reexec)
    }

    pub(crate) fn new(home: &SkillHome, env: CheckEnv, reexec: bool) -> Self {
        Self {
            file: home.update_check_file(),
            env,
            reexec,
            current: Version::current(),
        }
    }

    #[cfg(test)]
    fn with_current(mut self, current: Version) -> Self {
        self.current = current;
        self
    }

    /// A lépés: újraindított folyamatban és kikapcsolt ellenőrzésnél semmi (hálózat sem); különben 6 óránként
    /// legfeljebb egyszer a frissítés. A kísérlet idejét a hálózat ELŐTT menti; ha nem tudja menteni, nem próbálkozik (különben minden
    /// indítás próbálkozna — és a telepítés sem sikerülne).
    pub(crate) fn run(&self, now: u64, updater: &dyn Updater) -> Outcome {
        if self.reexec || !self.env.enabled() {
            return Outcome::Skipped;
        }
        let state = CheckState::load(&self.file);
        let Some(next) = decide_auto(&state, now, &self.current) else {
            return Outcome::Skipped;
        };
        if let Err(e) = next.save(&self.file) {
            return Outcome::Failed(crate::tf!(
                "cannot write {}: {e}",
                "nem írható: {}: {e}",
                self.file.display()
            ));
        }
        match updater.update() {
            Ok(Some((version, binary))) => Outcome::Updated { version, binary },
            Ok(None) => Outcome::UpToDate,
            Err(message) => Outcome::Failed(message),
        }
    }
}

/// A telepítés után a következő eszköz-eredményekre kerülő sor helye (a háttér-szál írja, a végrehajtó olvassa).
pub(crate) type Installed = Arc<Mutex<Option<String>>>;

/// A folyamat egyetlen helye a telepítési értesítésnek.
fn installed_slot() -> &'static Installed {
    static SLOT: OnceLock<Installed> = OnceLock::new();
    SLOT.get_or_init(Installed::default)
}

/// `callgraph mcp --auto-update`: SOHA nem blokkolja az indulást — a háttér-szálat elindítja és visszatér; a hívó
/// a jelenlegi verzióval szolgál ki. Telepítés után nem indul újra, hanem értesítő sor kerül az eszköz-eredményekre.
pub(crate) fn auto_update(home: &SkillHome) {
    let auto = AutoUpdate::from_env(home);
    spawn_update(
        auto,
        Box::new(SelfUpdater(home.clone())),
        Arc::clone(installed_slot()),
    );
}

/// A frissítés háttér-szálon (azonnal visszatér); a szál a stderr-re ír, telepítés esetén a `slot`-ba teszi az
/// értesítést. Ha a szál nem indítható, nincs frissítés (a szerver ettől még indul).
fn spawn_update(
    auto: AutoUpdate,
    updater: Box<dyn Updater + Send>,
    slot: Installed,
) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("callgraph-auto-update".into())
        .spawn(move || {
            let mut err = std::io::stderr();
            let current = &auto.current;
            match auto.run(now_secs(), updater.as_ref()) {
                Outcome::Updated { version, .. } => {
                    let line = updated_line(current, &version);
                    let _ = writeln!(err, "{line}");
                    if let Ok(mut guard) = slot.lock() {
                        *guard = Some(line);
                    }
                }
                Outcome::Failed(message) => {
                    let _ = writeln!(err, "{}", failed_line(current, &message));
                }
                Outcome::Skipped | Outcome::UpToDate => {}
            }
        })
        .ok()
}

/// Egysoros alak (a hibaüzenetek több sorosak is lehetnek; a kliensek soronként naplózzák a stderr-t).
fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn updated_line(current: &Version, version: &Version) -> String {
    crate::tf!(
        "callgraph {version} installed (was {current}); it takes effect when the MCP server restarts (/mcp → reconnect)",
        "callgraph {version} telepítve (eddig: {current}); az MCP-szerver újraindításakor lép életbe (/mcp → reconnect)"
    )
}

fn failed_line(current: &Version, message: &str) -> String {
    crate::tf!(
        "callgraph: auto-update skipped, continuing with {current}: {}",
        "callgraph: az automatikus frissítés elmaradt, a(z) {current} fut tovább: {}",
        one_line(message)
    )
}

/// Egysoros alak (a hibaüzenetek több sorosak is lehetnek; a kliensek soronként naplózzák a stderr-t).
fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn updated_line(current: &Version, version: &Version) -> String {
    crate::tf!(
        "callgraph: auto-update {current} → {version} installed; restarting the MCP server",
        "callgraph: automatikus frissítés {current} → {version} telepítve; az MCP-szerver újraindul"
    )
}

fn failed_line(current: &Version, message: &str) -> String {
    crate::tf!(
        "callgraph: auto-update skipped, continuing with {current}: {}",
        "callgraph: az automatikus frissítés elmaradt, a(z) {current} fut tovább: {}",
        one_line(message)
    )
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Értesítés (mindkét módban)

/// Az „újabb verzió érhető el” értesítés egy MCP-munkamenetre: az `update::check` MCP-csatornája. Minden eszközhívás
/// csak az állapotfájlt olvassa (hálózat soha); ha a gyorsítótár 6 óránál régebbi, leválasztott háttér-ellenőrzést
/// indít (mint a `callgraph.sh`), így egy napokig futó munkamenet is megtudja az új kiadást. Ugyanarról a verzióról
/// legfeljebb 4 óránként szól (`NOTICE_REPEAT_SECS`), a CLI-től és a hooktól függetlenül.
pub(crate) struct UpdateNotice {
    check: UpdateCheck,
    /// Egyszerre egy hívás döntsön (a párhuzamos eszközhívások ne szóljanak kétszer).
    lock: Mutex<()>,
}

impl UpdateNotice {
    /// Kikapcsolt ellenőrzésnél `None` (semmi nem fut, semmi nem íródik).
    fn new(check: UpdateCheck) -> Option<Self> {
        check.enabled().then(|| Self {
            check: check.with_channel(Channel::Mcp),
            lock: Mutex::new(()),
        })
    }

    /// Az értesítő sor, ha most kell szólni.
    pub(crate) fn take(&self, now: u64) -> Option<String> {
        let _guard = self.lock.lock().ok()?;
        self.check.poll_line(now, true)
    }
}

/// A szerver végrehajtója az értesítéssel (mindkét módban: `--auto-update` mellett is, hiszen az csak indításkor
/// frissít); kikapcsolt ellenőrzésnél változatlan.
pub(crate) fn with_notice(runner: Arc<dyn QueryRunner>, home: &SkillHome) -> Arc<dyn QueryRunner> {
    with_notice_from(
        runner,
        UpdateCheck::from_env(home),
        Arc::clone(installed_slot()),
    )
}

fn with_notice_from(
    runner: Arc<dyn QueryRunner>,
    check: UpdateCheck,
    installed: Installed,
) -> Arc<dyn QueryRunner> {
    let notice = UpdateNotice::new(check);
    Arc::new(Decorated::new(runner, move |mut text: String| {
        // a telepített verzió értesítője (egyszer): az eszköz-eredmény végére
        let line = installed.lock().ok().and_then(|mut slot| slot.take());
        if let Some(line) = line {
            push_line(&mut text, &line);
        }
        if let Some(line) = notice.as_ref().and_then(|n| n.take(now_secs())) {
            push_line(&mut text, &line);
        }
        text
    }))
}

#[cfg(test)]
mod tests;
