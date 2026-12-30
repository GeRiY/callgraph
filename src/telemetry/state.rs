//! Minta: Repository. A helyi állapotfájl (`usage-check.json`) egyetlen olvasója és írója; a tartalma SOHA nem
//! megy el. A régi alakot (`{"last_day":…}`) is olvassa, így a meglévő telepítés nem számít újnak; hiányzó vagy
//! sérült fájl = friss telepítés.

use std::path::PathBuf;

use serde::Serialize;

use crate::update::usage::{format_day, parse_day};

/// Az állapotfájl neve.
pub(super) const STATE_FILE: &str = "usage-check.json";
/// Legfeljebb ennyi aktív nap marad meg (a mai és az előtte lévő 30).
const KEPT_DAYS: i64 = 31;

/// Az állapot (a napok sorszámok 1970-01-01 óta).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct State {
    /// Az első futás napja; régi telepítésnél nincs.
    pub(super) first: Option<i64>,
    /// Az utolsó ping napja (= a legutóbbi aktív nap).
    pub(super) last: Option<i64>,
    /// Az aktív napok, növekvő sorrendben.
    pub(super) days: Vec<i64>,
    /// Az utolsó CI-ping napja.
    pub(super) ci: Option<i64>,
}

/// A fájl alakja.
#[derive(Serialize)]
struct Wire {
    #[serde(skip_serializing_if = "Option::is_none")]
    first_day: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_day: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    days: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ci_day: Option<String>,
}

impl State {
    /// Egy aktív nap elkönyvelése.
    pub(super) fn record(&mut self, today: i64) {
        // első nap csak valóban friss telepítésnél: a régi marad „old”
        if self.last.is_none() {
            self.first = Some(today);
        }
        self.last = Some(today);
        self.days.retain(|d| *d < today && today - *d < KEPT_DAYS);
        self.days.push(today);
    }

    fn parse(text: &str) -> Self {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
            return Self::default();
        };
        let day = |key: &str| value.get(key).and_then(|v| v.as_str()).and_then(parse_day);
        let last = day("last_day");
        let mut days: Vec<i64> = value
            .get("days")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().and_then(parse_day))
            .collect();
        if days.is_empty() {
            days.extend(last);
        }
        days.sort_unstable();
        days.dedup();
        Self {
            first: day("first_day"),
            last,
            days,
            ci: day("ci_day"),
        }
    }

    fn to_json(&self) -> String {
        let wire = Wire {
            first_day: self.first.map(format_day),
            last_day: self.last.map(format_day),
            days: self.days.iter().copied().map(format_day).collect(),
            ci_day: self.ci.map(format_day),
        };
        serde_json::to_string(&wire).unwrap_or_default()
    }
}

/// Az állapotfájl helye.
#[derive(Debug, Clone)]
pub(super) struct StateStore {
    file: PathBuf,
    /// A skill-mappán kívüli adatmappát mentéskor létre kell hozni.
    create_dir: bool,
}

impl StateStore {
    pub(super) fn new(file: PathBuf, create_dir: bool) -> Self {
        Self { file, create_dir }
    }

    pub(super) fn load(&self) -> State {
        std::fs::read_to_string(&self.file)
            .map_or_else(|_| State::default(), |text| State::parse(&text))
    }

    /// Mentés átmeneti fájlon át, hogy félbeszakadt írás ne maradjon.
    pub(super) fn save(&self, state: &State) -> std::io::Result<()> {
        if self.create_dir
            && let Some(dir) = self.file.parent()
        {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, state.to_json())?;
        std::fs::rename(&tmp, &self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> i64 {
        parse_day(text).unwrap()
    }

    fn temp_store(name: &str) -> (PathBuf, StateStore) {
        let dir = crate::stats::tests::temp_dir(&format!("state-{name}"));
        let store = StateStore::new(dir.join(STATE_FILE), true);
        (dir, store)
    }

    #[test]
    fn round_trip_creates_the_directory() {
        let (dir, store) = temp_store("round");
        assert_eq!(store.load(), State::default());
        let mut state = State {
            ci: Some(day("2026-11-01")),
            ..State::default()
        };
        state.record(day("2026-11-12"));
        store.save(&state).unwrap();
        assert_eq!(store.load(), state);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_old_file_is_not_a_new_install() {
        let mut state = State::parse(r#"{"last_day":"2026-11-11"}"#);
        assert_eq!((state.first, state.last), (None, Some(day("2026-11-11"))));
        assert_eq!(state.days, vec![day("2026-11-11")]);
        state.record(day("2026-11-12"));
        assert_eq!(state.first, None);
        assert_eq!(State::parse("{broken"), State::default());
    }

    #[test]
    fn the_day_list_is_capped() {
        let mut state = State::default();
        let start = day("2026-01-01");
        for n in 0..50 {
            state.record(start + n);
        }
        assert_eq!(state.days.len(), 31);
        assert_eq!(state.days.first(), Some(&(start + 19)));
        assert_eq!(state.first, Some(start));
    }
}
