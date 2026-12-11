//! Automatikus frissítés-ellenőrzés a `wrap` (a `callgraph.sh`) futásai, az MCP-eszközhívások és a hookok mellett,
//! lassítás nélkül.
//!
//! A forró úton csak egy kis állapotfájl olvasása / írása történik (`<skill>/update-check.json`), és legfeljebb
//! 6 óránként (`CHECK_INTERVAL_SECS`) egy várakozás nélküli folyamat-indítás: a gyerek (`self-update --check
//! --background`) végzi a hálózati lekérdezést, és beírja a `latest` (dev-buildről a `dev_latest`) mezőt. Ha az
//! állapot szerint újabb verzió van, a sikeres kimenet végére egy egysoros értesítés kerül — csatornánként (CLI,
//! MCP, hook) és verziónként legfeljebb 4 óránként (`NOTICE_REPEAT_SECS`).
//! Kikapcsolás: `CALLGRAPH_UPDATE_CHECK=0|off|false`; automatikusan ki van kapcsolva `CI` mellett és skill-telepítésen
//! kívül. A dev-csatorna figyelése (csak dev-buildről): `CALLGRAPH_UPDATE_DEV_CHECK=0` kapcsolja ki.

mod policy;
mod spawn;
mod state;

use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(test)]
pub(crate) use policy::{CHECK_INTERVAL_SECS, NOTICE_REPEAT_SECS};
pub(crate) use policy::{Channel, CheckEnv, Notice, decide, decide_auto, is_off};
pub(crate) use spawn::{
    BACKGROUND_ARGS, DetachedProcess, Spawner, spawn_detached, spawn_detached_as,
};
#[cfg(test)]
pub(crate) use state::Notified;
pub(crate) use state::{CheckState, STATE_FILE};

use super::{InstallTarget, Version};
use crate::skill::SkillHome;

/// A dev-csatorna kapcsolója (`0` / `off` / `false` / `no`: a dev-build nem figyeli a gördülő dev-kiadást).
pub(crate) const DEV_CHECK_ENV: &str = "CALLGRAPH_UPDATE_DEV_CHECK";

/// A jelenlegi unix-idő másodpercben.
pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Figyelje-e a dev-build a gördülő dev-kiadást (a `DEV_CHECK_ENV` értéke szerint; alapból igen).
pub(crate) fn dev_check_enabled(setting: Option<&str>) -> bool {
    !setting.is_some_and(is_off)
}

impl CheckEnv {
    /// A folyamat környezetéből; a skill-telepítést csak akkor vizsgálja, ha másképp nem lenne kikapcsolva.
    pub(crate) fn from_process() -> Self {
        let mut env = Self {
            setting: std::env::var("CALLGRAPH_UPDATE_CHECK").ok(),
            ci: std::env::var_os("CI").is_some_and(|v| !v.is_empty()),
            in_skill: true,
        };
        if env.enabled() {
            env.in_skill = InstallTarget::current().is_some();
        }
        env
    }
}

/// Az értesítő sor (egy sor, a tokenek miatt), az agentnek címezve, hogy továbbadja a felhasználónak:
/// `ℹ callgraph 0.2.0 is available (you have 0.1.0) — tell the user to run: `<cmd> update``.
/// Dev-buildről egy újabb stabilnál a `update --dev` is szerepel; egy újabb dev-buildnél csak az.
pub(crate) fn notice_line(notice: &Notice, current: &Version, update_cmd: &str) -> String {
    let version = &notice.version;
    if notice.dev {
        return crate::tf!(
            "ℹ callgraph dev {version} is available (you have {current}) — tell the user to run: `{update_cmd} update --dev`",
            "ℹ elérhető a callgraph dev {version} (telepítve: {current}) — szólj a felhasználónak, hogy futtassa: `{update_cmd} update --dev`"
        );
    }
    if current.is_dev() {
        return crate::tf!(
            "ℹ callgraph {version} is available (you have dev build {current}) — tell the user to run: `{update_cmd} update` (stable) or `{update_cmd} update --dev`",
            "ℹ elérhető a callgraph {version} (telepítve: {current} dev-build) — szólj a felhasználónak, hogy futtassa: `{update_cmd} update` (stabil) vagy `{update_cmd} update --dev`"
        );
    }
    crate::tf!(
        "ℹ callgraph {version} is available (you have {current}) — tell the user to run: `{update_cmd} update`",
        "ℹ elérhető a callgraph {version} (telepítve: {current}) — szólj a felhasználónak, hogy futtassa: `{update_cmd} update`"
    )
}

/// Az ellenőrzés a függőségeivel (DI): állapotfájl, környezet, indító, saját verzió, frissítő parancs, csatorna.
pub(crate) struct UpdateCheck {
    file: PathBuf,
    env: CheckEnv,
    spawner: Box<dyn Spawner + Send + Sync>,
    current: Version,
    update_cmd: String,
    channel: Channel,
}

impl UpdateCheck {
    /// A valódi környezet: a skill-mappa állapotfájlja, a folyamat környezete, leválasztott gyerekfolyamat; CLI-csatorna.
    pub(crate) fn from_env(home: &SkillHome) -> Self {
        Self::new(home, CheckEnv::from_process(), Box::new(DetachedProcess))
    }

    pub(crate) fn new(
        home: &SkillHome,
        env: CheckEnv,
        spawner: Box<dyn Spawner + Send + Sync>,
    ) -> Self {
        Self {
            file: home.update_check_file(),
            env,
            spawner,
            current: Version::current(),
            update_cmd: home.script("callgraph.sh"),
            channel: Channel::Cli,
        }
    }

    /// Más csatorna (MCP, hook): külön ritkítás.
    pub(crate) fn with_channel(mut self, channel: Channel) -> Self {
        self.channel = channel;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_current(mut self, current: Version) -> Self {
        self.current = current;
        self
    }

    /// Be van-e kapcsolva (kikapcsolva a `poll` semmit sem csinál).
    pub(crate) fn enabled(&self) -> bool {
        self.env.enabled()
    }

    /// Állapot mentése, szükség esetén háttér-ellenőrzés indítása, és az értesítés, ha most szólni kell.
    /// Semmilyen hibája nem érinti a hívót.
    pub(crate) fn poll(&self, now: u64, succeeded: bool) -> Option<Notice> {
        if !self.env.enabled() {
            return None;
        }
        let state = CheckState::load(&self.file);
        let decision = decide(&state, now, &self.current, succeeded, self.channel);
        // mentés nélkül (pl. írásvédett mappa) nem indítunk és nem szólunk: különben minden futás ezt tenné
        let saved = decision.state == state || decision.state.save(&self.file).is_ok();
        if !saved {
            return None;
        }
        if decision.spawn {
            self.spawner.spawn();
        }
        decision.notice
    }

    /// Mint a `poll`, a kész értesítő sorral.
    pub(crate) fn poll_line(&self, now: u64, succeeded: bool) -> Option<String> {
        self.poll(now, succeeded).map(|notice| self.line(&notice))
    }

    /// Az értesítő sor ehhez a telepítéshez.
    pub(crate) fn line(&self, notice: &Notice) -> String {
        notice_line(notice, &self.current, &self.update_cmd)
    }

    /// A parancs utáni lépés (CLI): a `poll`, és az értesítés a kimenet végére.
    pub(crate) fn after_command(&self, now: u64, succeeded: bool, out: &mut dyn Write) {
        if let Some(line) = self.poll_line(now, succeeded) {
            let _ = writeln!(out, "{line}");
        }
    }
}

/// A háttér-gyerek eredményének rögzítése: `latest` (vagy `None`, ha nincs kiadás) és `checked_at`;
/// a hívó hibánál (`Err`) csak az időbélyeget frissíti. Minden hibát elnyel.
pub(crate) fn record_latest(home: &SkillHome, now: u64, latest: Result<Option<Version>, ()>) {
    let file = home.update_check_file();
    let mut state = CheckState::load(&file);
    state.checked_at = now;
    if let Ok(latest) = latest {
        state.latest = latest.map(|v| v.to_string());
    }
    let _ = state.save(&file);
}

/// A gördülő dev-kiadás verziójának rögzítése (`dev_latest`; `None`: nincs / kikapcsolt dev-figyelés);
/// hibánál (`Err`) a régi marad. Minden hibát elnyel.
pub(crate) fn record_dev_latest(home: &SkillHome, dev: Result<Option<Version>, ()>) {
    let Ok(dev) = dev else {
        return;
    };
    let file = home.update_check_file();
    let mut state = CheckState::load(&file);
    let dev = dev.map(|v| v.to_string());
    if state.dev_latest != dev {
        state.dev_latest = dev;
        let _ = state.save(&file);
    }
}

#[cfg(test)]
mod tests;
