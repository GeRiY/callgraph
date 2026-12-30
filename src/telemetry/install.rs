//! Minta: Strategy (a telepítés módja választja ki a fájlok helyét) és a build-őr adatai: honnan fut a bináris,
//! hová kerül az állapot, és szabad-e ennek a buildnek egyáltalán pingelnie.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::optin::CONSENT_FILE;
use super::policy::OffReason;
use super::state::STATE_FILE;

/// A telepítés módja.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InstallMode {
    Skill,
    Mcpb,
    /// Se skill-mappában, se MCPB-csomagban nem lévő bináris.
    Manual,
}

impl InstallMode {
    pub(super) fn detect(in_skill: bool, home: &Path) -> Self {
        if in_skill {
            Self::Skill
        } else if home.join("manifest.json").is_file() && home.join("bin").is_dir() {
            Self::Mcpb
        } else {
            Self::Manual
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::Mcpb => "mcpb",
            Self::Manual => "manual",
        }
    }

    /// A parancs, ahogy a felhasználó ennél a telepítésnél beírja.
    pub(super) fn command_name(self) -> &'static str {
        match self {
            Self::Skill => "callgraph.sh",
            Self::Mcpb | Self::Manual => "callgraph",
        }
    }
}

/// A build-őr adatai.
#[derive(Debug, Clone, Copy)]
pub(super) struct BuildInfo {
    pub(super) debug: bool,
    pub(super) version: &'static str,
}

impl BuildInfo {
    pub(super) fn current() -> Self {
        Self {
            debug: cfg!(debug_assertions) || cfg!(test),
            version: crate::update::build_version(),
        }
    }

    /// Fejlesztői, teszt- és check-build soha nem pingel.
    pub(super) fn guard(&self) -> Option<OffReason> {
        if self.debug {
            Some(OffReason::DebugBuild)
        } else if self.version.contains("check") {
            Some(OffReason::CheckBuild)
        } else {
            None
        }
    }
}

/// A platform felhasználói adatmappája (skill-mappán kívüli telepítéshez): `$XDG_DATA_HOME/callgraph`, különben
/// `%LOCALAPPDATA%\callgraph`, `~/Library/Application Support/callgraph` vagy `~/.local/share/callgraph`.
pub(super) fn platform_data_dir(
    os: &str,
    get: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    let var = |key: &str| get(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("XDG_DATA_HOME").filter(|d| d.is_absolute()) {
        return Some(dir.join("callgraph"));
    }
    match os {
        "windows" => var("LOCALAPPDATA").map(|d| d.join("callgraph")),
        "macos" => var("HOME").map(|h| h.join("Library/Application Support/callgraph")),
        _ => var("HOME").map(|h| h.join(".local/share/callgraph")),
    }
}

/// A telemetria fájljainak helye.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Locations {
    /// Az állapotfájl (`None`: nincs hová írni, nem küldünk).
    pub(super) state: Option<PathBuf>,
    pub(super) create_dir: bool,
    /// Ide írja a `telemetry on|off` a döntést.
    pub(super) consent_dir: PathBuf,
    /// Ezek bármelyikében a „ki” döntés leállítja a pinget.
    pub(super) consent_files: Vec<PathBuf>,
}

impl Locations {
    /// `home`: a skill / MCPB mappa; `stats_dir`: a `CALLGRAPH_STATS_DIR`.
    pub(super) fn resolve(
        mode: InstallMode,
        home: &Path,
        stats_dir: Option<&Path>,
        os: &str,
        get: impl Fn(&str) -> Option<OsString>,
    ) -> Self {
        let manual = mode == InstallMode::Manual;
        let data = if manual {
            platform_data_dir(os, &get)
        } else {
            None
        };
        let own = home.join("stats");
        let consent_dir = match (stats_dir, &data) {
            (Some(dir), _) => dir.to_path_buf(),
            (None, Some(data)) => data.join("stats"),
            (None, None) => own.clone(),
        };
        let mut consent_files = vec![consent_dir.join(CONSENT_FILE), own.join(CONSENT_FILE)];
        // egy kézi bináris a skill-telepítésben mondott nemet is tiszteli
        if manual && let Some(user) = get("HOME").or_else(|| get("USERPROFILE")) {
            consent_files.push(
                PathBuf::from(user)
                    .join(".claude/skills/callgraph/stats")
                    .join(CONSENT_FILE),
            );
        }
        let state = if manual {
            data.map(|d| d.join(STATE_FILE))
        } else {
            Some(home.join(STATE_FILE))
        };
        Self {
            state,
            create_dir: manual,
            consent_dir,
            consent_files,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> PathBuf {
        std::env::temp_dir().join("callgraph-install")
    }

    fn env(pairs: Vec<(&'static str, PathBuf)>) -> impl Fn(&str) -> Option<OsString> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.clone().into_os_string())
        }
    }

    #[test]
    fn data_dir_per_platform() {
        let h = base().join("h");
        let x = base().join("x");
        assert_eq!(
            platform_data_dir("linux", env(vec![("HOME", h.clone())])),
            Some(h.join(".local/share/callgraph"))
        );
        assert_eq!(
            platform_data_dir(
                "linux",
                env(vec![("HOME", h.clone()), ("XDG_DATA_HOME", x.clone())])
            ),
            Some(x.join("callgraph"))
        );
        assert_eq!(
            platform_data_dir("macos", env(vec![("HOME", h.clone())])),
            Some(h.join("Library/Application Support/callgraph"))
        );
        assert_eq!(
            platform_data_dir("windows", env(vec![("LOCALAPPDATA", x.clone())])),
            Some(x.join("callgraph"))
        );
        assert_eq!(platform_data_dir("linux", env(vec![])), None);
    }

    #[test]
    fn manual_installs_use_the_data_dir_others_their_own_folder() {
        let home = base().join("skill");
        let user = base().join("user");
        let get = env(vec![("HOME", user.clone())]);
        let skill = Locations::resolve(InstallMode::Skill, &home, None, "linux", &get);
        assert_eq!(skill.state, Some(home.join(STATE_FILE)));
        assert_eq!(skill.consent_dir, home.join("stats"));
        assert!(!skill.create_dir);
        let manual = Locations::resolve(InstallMode::Manual, &home, None, "linux", &get);
        let data = user.join(".local/share/callgraph");
        assert_eq!(manual.state, Some(data.join(STATE_FILE)));
        assert_eq!(manual.consent_dir, data.join("stats"));
        assert!(manual.create_dir);
        assert!(
            manual
                .consent_files
                .contains(&user.join(".claude/skills/callgraph/stats/telemetry.json"))
        );
        let nowhere = Locations::resolve(InstallMode::Manual, &home, None, "linux", env(vec![]));
        assert_eq!(nowhere.state, None);
    }

    #[test]
    fn detects_the_mode() {
        let dir = crate::stats::tests::temp_dir("mode");
        assert_eq!(InstallMode::detect(false, &dir), InstallMode::Manual);
        assert_eq!(InstallMode::Manual.command_name(), "callgraph");
        assert_eq!(InstallMode::Skill.command_name(), "callgraph.sh");
        assert_eq!(InstallMode::detect(true, &dir), InstallMode::Skill);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("manifest.json"), "{}").unwrap();
        assert_eq!(InstallMode::detect(false, &dir), InstallMode::Mcpb);
        let _ = std::fs::remove_dir_all(dir);
    }
}
