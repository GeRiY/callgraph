//! Minta: Repository. A beküldés hozzájárulási állapota: `<skill>/stats/telemetry.json` (egyetlen kis objektum,
//! mint az `update-check.json`). Alapból (nincs fájl / nincs döntés) a részletes beküldés KI; a kifejezett „ki” /
//! „soha” a napi pinget is leállítja.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::stats::Day;

/// A felhasználó döntése.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Choice {
    /// Igen (be).
    Yes,
    /// Most nem: egyszer még megkérdezzük (~14 nap múlva, a `stats` kimenetében).
    Later,
    /// Soha: végleges, többé nem kérdezünk és nem szólunk.
    Never,
    /// Kikapcsolta (`telemetry off`).
    Off,
}

/// Az állapotfájl.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Consent {
    /// Be van-e kapcsolva a beküldés (csak `Choice::Yes` mellett igaz).
    pub(super) enabled: bool,
    /// A döntés; `None` = még nem döntött (KI).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) choice: Option<Choice>,
    /// A döntés ideje (Unix-másodperc).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) decided_at: Option<u64>,
    /// Hányszor kérdeztük meg (telepítéskor / frissítéskor, és a „most nem” utáni egy emlékeztető).
    pub(super) asked_count: u32,
    /// Az utolsó sikeresen beküldött nap (`YYYY-MM-DD`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_sent_day: Option<String>,
    /// Az utolsó sikeres beküldés ideje.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_send: Option<u64>,
    /// Az utolsó beküldési kísérlet ideje (sikertelen szervernél se induljon minden futásnál).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) last_attempt: Option<u64>,
    /// Hányszor kérte meg az agentet, hogy szóljon a felhasználónak (legfeljebb 3).
    pub(super) hint_count: u32,
    /// Az utolsó ilyen sor ideje.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) hint_at: Option<u64>,
    /// A tájékoztatás (`notice.rs`) napja, ha ember látta terminálban; a `telemetry reset` megtartja.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) notice_day: Option<Day>,
}

impl Consent {
    /// Betöltés; hiányzó vagy sérült fájlnál az alapállapot (nem döntött, KI).
    pub(super) fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Mentés atomikusan.
    pub(super) fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = serde_json::to_string(self).map_err(std::io::Error::other)?;
        text.push('\n');
        crate::stats::store::write_atomic(path, &text)
    }

    /// Döntés rögzítése.
    pub(super) fn decide(&mut self, choice: Choice, now: u64) {
        self.choice = Some(choice);
        self.enabled = choice == Choice::Yes;
        self.decided_at = Some(now);
    }

    /// Még nem döntött, vagy „most nem”-et mondott (csak ilyenkor szabad kérdezni / szólni).
    pub(super) fn open(&self) -> bool {
        matches!(self.choice, None | Some(Choice::Later))
    }

    /// Kifejezett nem (`telemetry off` / „soha”): a napi ping sem megy.
    pub(super) fn refused(&self) -> bool {
        matches!(self.choice, Some(Choice::Off | Choice::Never))
    }
}

/// A kifejezett nem „soha”-e (nem `telemetry off`): az első nemet mondó döntés számít, a saját, majd a `files`.
pub(super) fn said_never(own: Consent, files: &[std::path::PathBuf]) -> bool {
    std::iter::once(own)
        .chain(files.iter().map(|file| Consent::load(file)))
        .find(Consent::refused)
        .is_some_and(|consent| consent.choice == Some(Choice::Never))
}
