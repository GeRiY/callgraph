//! A CSAK helyi részletek (a `callgraph stats` riportjához; a beküldésbe SOHA nem kerülnek, a `telemetry::payload`
//! csak a `days` / `edges` / `sessions` / `uses` mezőket olvassa): parancsonként a hívás változata (a formátum vagy
//! a nézet neve és a fő kapcsolók, rögzített listából), a felhasználói hibák fajtája, és a `locate` utáni
//! „egyik sem” esetek kategóriája. Mind zárt név: a kért szöveg, út, név soha nem kerül bele.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::buckets::SizeBucket;
use super::event::{CommandKind, ErrorKind};

/// A változat-kulcsok száma naponként legfeljebb ennyi; a többi `{parancs}|more`.
const MAX_VARIANTS: usize = 300;

/// A `--format` ismert nevei (a `bare_args::FORMATS` és a belső nevek): más érték `format_other` lesz, hogy a
/// felhasználó által begépelt szöveg ne kerülhessen a fájlba.
const FORMATS: [&str; 36] = [
    "outline",
    "api",
    "flow",
    "arch",
    "hotspots",
    "unused",
    "clusters",
    "risks",
    "events",
    "summary",
    "stats",
    "coverage",
    "json",
    "mermaid",
    "dot",
    "routes",
    "middleware",
    "validation",
    "jobs",
    "providers",
    "magic",
    "di",
    "views",
    "inertia",
    "ziggy",
    "forms",
    "models",
    "i18n",
    "classes",
    "props",
    "livewire",
    "filament",
    "grep-outline",
    "method-index",
    "body",
    "jsonl",
];

/// Az elsődleges kapcsolók (ha nincs `--format`): az első talált adja a változat nevét.
const PRIMARY: [(&str, &str); 8] = [
    ("--body", "body"),
    ("--grep", "grep"),
    ("--strings", "strings"),
    ("--const", "const"),
    ("--uses", "uses"),
    ("--notes", "notes"),
    ("--category", "category"),
    ("--doc", "doc"),
];

/// A módosító kapcsolók (a változat-név után, ebben a sorrendben).
const MODIFIERS: [(&str, &str); 7] = [
    ("--full", "full"),
    ("--lines", "lines"),
    ("--layer", "layer"),
    ("--by-layer", "by_layer"),
    ("--compact", "compact"),
    ("--all", "all"),
    ("--def", "def"),
];

/// Egy értékes kapcsoló értéke (`--format x` vagy `--format=x`).
fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, arg)| {
        if arg == flag {
            args.get(i + 1).map(String::as_str)
        } else {
            arg.strip_prefix(flag)?.strip_prefix('=')
        }
    })
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| {
        a == flag
            || a.strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('='))
    })
}

/// A `--depth` 2–9 értékeinek neve.
const DEPTHS: [&str; 8] = [
    "depth2", "depth3", "depth4", "depth5", "depth6", "depth7", "depth8", "depth9",
];

/// A `--depth` értéke rögzített névként (`depth2` … `depth9`; az 1 az alapérték, más szám `depth`).
fn depth_name(args: &[String]) -> Option<&'static str> {
    let depth = value(args, "--depth")?;
    match depth.trim().parse::<usize>() {
        Ok(1) => None,
        Ok(n @ 2..=9) => Some(DEPTHS[n - 2]),
        _ => Some("depth"),
    }
}

/// A változat-kulcsok (`{parancs}|{változat}`) összes lehetséges szava a parancsnév mellett (a tesztek szótára).
#[cfg(test)]
pub(crate) fn variant_words() -> Vec<&'static str> {
    FORMATS
        .iter()
        .copied()
        .chain(PRIMARY.iter().map(|(_, name)| *name))
        .chain(MODIFIERS.iter().map(|(_, name)| *name))
        .chain(DEPTHS)
        .chain([
            "format_other",
            "depth",
            "trace",
            "field",
            "impact",
            "nudge",
            "session",
            "version",
            "help",
            "hook_admin",
            "setup",
            "set_lang",
            "self_update",
            "telemetry",
            "prune",
            "feedback",
            "error",
            "usage_check",
            "-",
            "more",
        ])
        .collect()
}

/// A hívás változata a parancs argumentumaiból (CLI: a parancsszó utáni lista; MCP: a lekérdezés kapcsolói), csak
/// rögzített nevekből szóközzel (`flow full`, `grep depth2`, `routes`). `sub`: az alparancs neve, ha a parancs
/// több CLI-alakot fed (`trace` / `field` a `framework_view`-nál, `impact` a `find_callers`-nél, a hook fajtája…).
pub(crate) fn variant(
    command: CommandKind,
    sub: Option<&'static str>,
    args: &[String],
) -> Option<String> {
    let mut parts: Vec<&'static str> = sub.into_iter().collect();
    let viewing = matches!(
        command,
        CommandKind::Show
            | CommandKind::Outline
            | CommandKind::MethodBody
            | CommandKind::Search
            | CommandKind::FrameworkView
            | CommandKind::Notes
            | CommandKind::FindCallers
            | CommandKind::Callers
    );
    if viewing {
        let format = value(args, "--format").map(|f| {
            FORMATS
                .iter()
                .find(|known| f.eq_ignore_ascii_case(known))
                .copied()
                .unwrap_or("format_other")
        });
        let primary = PRIMARY
            .iter()
            .find(|(flag, _)| has(args, flag))
            .map(|(_, name)| *name);
        match (format, primary) {
            (Some(format), Some(primary)) => parts.extend([format, primary]),
            (Some(format), None) => parts.push(format),
            (None, Some(primary)) => parts.push(primary),
            // a puszta `show <út>` (és a `show <fájl>::m` metódus-nézete) az outline
            (None, None) if sub.is_none() && command == CommandKind::Show => parts.push("outline"),
            (None, None) if command == CommandKind::MethodBody => parts.push("body"),
            (None, None) => {}
        }
        parts.extend(depth_name(args));
    }
    parts.extend(
        MODIFIERS
            .iter()
            .filter(|(flag, _)| has(args, flag))
            .map(|(_, name)| *name),
    );
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// A felhasználói hiba fajtája (a szöveg soha, csak ez a név).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UserError {
    /// Ismeretlen parancsszó (elütés: `callgraph calers`).
    UnknownCommand,
    /// Ismeretlen projekt / alias.
    UnknownProject,
    /// Nincs ilyen metódus a fájlban.
    NoSuchMethod,
    /// Nincs ilyen fájl / mappa / cél.
    NoSuchFile,
    /// Nem támogatott, generált, bináris vagy kizárt fájl.
    Unsupported,
    /// Hiányzó paraméter vagy érték (`--grep` érték nélkül, hiányzó út, üres minta).
    MissingParam,
    /// Hibás paraméter (ismeretlen kapcsoló / formátum / kategória / réteg, rossz szám).
    BadParam,
    /// Többértelmű név (több csomag / osztály illeszkedik).
    Ambiguous,
    /// A kért sorok kívül esnek a metóduson (a válasz sikeres, de nem az volt, amit kértek).
    LinesOutside,
    /// Más felhasználói hiba.
    Other,
}

impl UserError {
    /// Minden változat a riport sorrendjében.
    pub(crate) const ALL: [Self; 10] = [
        Self::NoSuchMethod,
        Self::NoSuchFile,
        Self::BadParam,
        Self::MissingParam,
        Self::UnknownCommand,
        Self::UnknownProject,
        Self::Ambiguous,
        Self::Unsupported,
        Self::LinesOutside,
        Self::Other,
    ];

    /// A név a riportban.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::UnknownCommand => crate::t!("unknown command", "ismeretlen parancs"),
            Self::UnknownProject => crate::t!("unknown project", "ismeretlen projekt"),
            Self::NoSuchMethod => crate::t!("no such method", "nincs ilyen metódus"),
            Self::NoSuchFile => crate::t!("no such file", "nincs ilyen fájl"),
            Self::Unsupported => crate::t!("unsupported file", "nem támogatott fájl"),
            Self::MissingParam => crate::t!("missing param", "hiányzó paraméter"),
            Self::BadParam => crate::t!("bad param", "hibás paraméter"),
            Self::Ambiguous => crate::t!("ambiguous name", "többértelmű név"),
            Self::LinesOutside => crate::t!(
                "lines outside the method (answered)",
                "a sorok a metóduson kívül (megválaszolva)"
            ),
            Self::Other => crate::t!("other", "egyéb"),
        }
    }

    /// Egy felhasználói hiba fajtája a kategóriából és az üzenetből (mindkét nyelven; csak itt nézi, nem tárolja).
    /// Belső hibára (`Io` / `Failed`) `None`.
    pub(crate) fn of(kind: ErrorKind, message: &str) -> Option<Self> {
        if !kind.is_user_error() {
            return None;
        }
        let first = message.lines().next().unwrap_or_default();
        let text = first
            .trim_start_matches("usage: ")
            .trim_start_matches("használat: ")
            .to_lowercase();
        let any = |needles: &[&str]| needles.iter().any(|n| text.contains(n));
        let found = if any(&["unknown command", "ismeretlen parancs"]) {
            Self::UnknownCommand
        } else if any(&["unknown project", "ismeretlen projekt"]) {
            Self::UnknownProject
        } else if any(&["ambiguous", "többértelmű", "nem egyértelmű"]) {
            Self::Ambiguous
        } else if any(&["no such method", "nincs ilyen metódus"]) {
            Self::NoSuchMethod
        } else if any(&[
            "not found",
            "nem található",
            "no such file",
            "nincs ilyen fájl",
        ]) {
            Self::NoSuchFile
        } else if any(&[
            "no language registered",
            "nincs hozzá regisztrált nyelv",
            "binary file",
            "bináris fájl",
            "generated file",
            "generált fájl",
            ".callgraphignore",
        ]) {
            Self::Unsupported
        } else if any(&[
            "expects a value",
            "értéket vár",
            "expects a target",
            "missing <",
            "hiányzik",
            "must not be empty",
            "nem lehet üres",
            "needs '",
            "-t vár",
            "' kell",
        ]) {
            Self::MissingParam
        } else if any(&[
            "unknown option",
            "ismeretlen kapcsoló",
            "unknown format",
            "ismeretlen formátum",
            "unknown category",
            "ismeretlen kategória",
            "unknown layer",
            "ismeretlen réteg",
            "expects a positive",
            "must be between",
            "között lehet",
        ]) {
            Self::BadParam
        } else {
            match kind {
                ErrorKind::NotFound => Self::NoSuchFile,
                ErrorKind::Unsupported => Self::Unsupported,
                // a többi használati hiba (a parancs saját `usage: …` sora) hibás paraméter
                ErrorKind::Usage => Self::BadParam,
                _ => Self::Other,
            }
        };
        Some(found)
    }

    /// Sikeres válasz, amely mégsem azt adta, amit kértek: a `--lines` sáv kívül esik a metóduson
    /// (`query::format::body`). Csak a kimenet első részét nézi.
    pub(crate) fn of_output(output: &str) -> Option<Self> {
        (output.contains(" are outside ") || output.contains(" sorok kívül esnek "))
            .then_some(Self::LinesOutside)
    }
}

/// A `locate` utáni „nem az első 5 közül” eset kategóriája (csak helyben): a lezáró találat helye (6–10. / 11+.),
/// vagy ha a lista egyik fájlját sem nyitotta meg: az első megnyitott, listán kívüli fájl viszonya.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LocateMiss {
    /// A lista 6–10. fájlja.
    Rank6To10,
    /// A lista 11. vagy későbbi fájlja (`--all`).
    RankOver10,
    /// Listán kívüli tesztfájl.
    TestFile,
    /// Listán kívüli fájl az 1. találat mappájában.
    SameDirAsFirst,
    /// Listán kívüli fájl máshol (a `locate` nem találta meg).
    Unmatched,
    /// Egyetlen fájlt sem nyitott meg (a követési ablakban, vagy új `locate` jött).
    NothingOpened,
}

impl LocateMiss {
    pub(crate) const ALL: [Self; 6] = [
        Self::Rank6To10,
        Self::RankOver10,
        Self::TestFile,
        Self::SameDirAsFirst,
        Self::Unmatched,
        Self::NothingOpened,
    ];

    /// A név a riportban.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Rank6To10 => crate::t!("rank 6-10", "6-10. hely"),
            Self::RankOver10 => crate::t!("rank 11+", "11+. hely"),
            Self::TestFile => crate::t!("test file", "tesztfájl"),
            Self::SameDirAsFirst => crate::t!("same dir as #1", "az 1. mappájában"),
            Self::Unmatched => crate::t!("not matched at all", "nem volt találat"),
            Self::NothingOpened => crate::t!("nothing opened", "nem nyitott meg fájlt"),
        }
    }
}

/// Egy változat számai: hívások, a kimenet-méret sávjai, levágások.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct VariantCounters {
    pub(crate) calls: u64,
    pub(crate) size: [u64; SizeBucket::COUNT],
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) truncated: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl VariantCounters {
    /// A nagy (2k+ token) kimenetek száma.
    pub(crate) fn heavy(&self) -> u64 {
        self.size[SizeBucket::To8K.index()] + self.size[SizeBucket::Over8K.index()]
    }
}

/// Egy nap csak helyi részletei (`MonthFile::local`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct LocalDay {
    /// `{parancs}|{változat}` (változat nélkül `{parancs}|-`) → számok.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) variants: BTreeMap<String, VariantCounters>,
    /// A felhasználói hibák fajtánként.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) user_errors: BTreeMap<UserError, u64>,
    /// A `locate` utáni, nem az első 5-be eső esetek kategóriánként.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) locate_miss: BTreeMap<LocateMiss, u64>,
}

impl LocalDay {
    /// Egy hívás változata és mérete.
    pub(crate) fn add_variant(
        &mut self,
        command: CommandKind,
        variant: Option<&str>,
        size: SizeBucket,
        truncated: bool,
    ) {
        let mut key = format!("{}|{}", command.name(), variant.unwrap_or("-"));
        if !self.variants.contains_key(&key) && self.variants.len() >= MAX_VARIANTS {
            key = format!("{}|more", command.name());
        }
        let entry = self.variants.entry(key).or_default();
        entry.calls += 1;
        entry.size[size.index()] += 1;
        if truncated {
            entry.truncated += 1;
        }
    }

    /// Egy másik nap hozzáadása (időszak összegzése).
    pub(crate) fn merge(&mut self, other: &Self) {
        for (key, counters) in &other.variants {
            let entry = self.variants.entry(key.clone()).or_default();
            entry.calls += counters.calls;
            for (a, b) in entry.size.iter_mut().zip(&counters.size) {
                *a += b;
            }
            entry.truncated += counters.truncated;
        }
        for (kind, n) in &other.user_errors {
            *self.user_errors.entry(*kind).or_default() += n;
        }
        for (kind, n) in &other.locate_miss {
            *self.locate_miss.entry(*kind).or_default() += n;
        }
    }
}

/// Egy mért hívás csak helyi részletei (`target::Call::detail`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Detail {
    /// A változat (`variant`), ha van.
    pub(crate) variant: Option<String>,
    /// A felhasználói hiba fajtája (vagy a sikeres, de kérdéses válasz: `LinesOutside`).
    pub(crate) user_error: Option<UserError>,
    /// A használt kapcsolók / MCP-paraméterek NEVEI a rögzített listából (`options.rs`), érték soha.
    pub(crate) opts: Vec<&'static str>,
    /// Sikeres, de eredmény nélküli hívás (`measure::is_empty_result`).
    pub(crate) empty: bool,
    /// A kimenet karakterszáma (a napi fájlba csak a rekesze kerül).
    pub(crate) chars: usize,
}
