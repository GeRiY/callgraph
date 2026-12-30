//! Minta: Value Object + táblázat. A 3-as sémájú alap-csomag (`telemetry::tier::basic`) helyi számlálói, naponként:
//! eredmény nélküli hívások, a használt kapcsolók NEVEI, a kimenet-méret rekeszei és a felhasznált elem helye.
//! Mind zárt név vagy darabszám; a régi (2-es sémájú) `commands` mezőkbe semmi nem kerül belőle.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::detail::Detail;
use super::event::CommandKind;
use crate::telemetry::{OutputBand, RankBand};

/// Legfeljebb ennyi nem üres sornál számít egy kimenet „eredmény nélkülinek” (hosszú kimenet idézheti a jelzőt).
const MAX_EMPTY_LINES: usize = 12;

/// Az EGYETLEN táblázat arról, mit jelent parancsonként az „üres eredmény”: a kimenet egy sorának jelzői (mindkét
/// nyelven). Ami nincs benne (törzs, generálás, módosítás, profil…), annál az üresnek nincs értelme.
const EMPTY_RESULTS: [(CommandKind, &[&str]); 9] = [
    (
        CommandKind::Locate,
        &[
            "no match in the project map",
            "nincs találat a projekt-térképen",
        ],
    ),
    (CommandKind::Show, SEARCH_MARKERS),
    (CommandKind::Outline, SEARCH_MARKERS),
    (CommandKind::Search, SEARCH_MARKERS),
    (CommandKind::Callers, CALLER_MARKERS),
    (CommandKind::FindCallers, CALLER_MARKERS),
    (
        CommandKind::FrameworkView,
        &["(no ", "(nincs ", "no access found", "nincs hozzáférés"],
    ),
    (
        CommandKind::Notes,
        &[
            "(no notes)",
            "(nincs jegyzet)",
            "(no matching notes)",
            "(nincs illeszkedő jegyzet)",
        ],
    ),
    (
        CommandKind::PackageUsage,
        &["no use of ", "nincs használat: "],
    ),
];

const SEARCH_MARKERS: &[&str] = &[
    "(no matches)",
    "(nincs találat)",
    "no call target matches",
    "hívás-cél sem illeszkedik",
    "no hits for config key",
];

const CALLER_MARKERS: &[&str] = &[
    "no call target matches",
    "hívás-cél sem illeszkedik",
    "mintára nincs hívás-cél",
];

/// Van-e a parancsnak értelmes „üres eredménye” (különben a csomagban nincs `empty` mező).
pub(crate) fn has_empty(command: CommandKind) -> bool {
    EMPTY_RESULTS.iter().any(|(kind, _)| *kind == command)
}

/// Egy SIKERES hívás nem adott-e eredményt. A `callers` nulla találatnál a stdout-ra semmit nem ír.
pub(crate) fn is_empty_result(command: CommandKind, stdout: &str, stderr: &str) -> bool {
    let Some((_, markers)) = EMPTY_RESULTS.iter().find(|(kind, _)| *kind == command) else {
        return false;
    };
    if command == CommandKind::Callers && stdout.trim().is_empty() {
        return true;
    }
    let lines: Vec<&str> = stdout
        .lines()
        .chain(stderr.lines())
        .filter(|line| !line.trim().is_empty())
        .take(MAX_EMPTY_LINES + 1)
        .collect();
    lines.len() <= MAX_EMPTY_LINES
        && lines
            .iter()
            .any(|line| markers.iter().any(|marker| line.contains(marker)))
}

/// Egy nap alap-csomag számlálói.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DayMeasure {
    /// Parancsonként az eredmény nélküli sikeres hívások.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) empty: BTreeMap<CommandKind, u64>,
    /// `{parancs}.{kapcsoló}` → hívások.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) opts: BTreeMap<String, u64>,
    /// Parancsonként a kimenet-méret rekeszei (`OutputBand`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) out: BTreeMap<CommandKind, [u64; OutputBand::COUNT]>,
    /// A következő hívás által használt elem helyének rekeszei (`RankBand`).
    pub(crate) ranks: [u64; RankBand::COUNT],
}

impl DayMeasure {
    /// Egy hívás hozzáadása.
    pub(crate) fn add(&mut self, command: CommandKind, detail: &Detail) {
        if detail.empty {
            *self.empty.entry(command).or_default() += 1;
        }
        for name in &detail.opts {
            *self
                .opts
                .entry(format!("{}.{name}", command.name()))
                .or_default() += 1;
        }
        self.out.entry(command).or_default()[OutputBand::from_chars(detail.chars).index()] += 1;
    }

    /// A felhasznált elem 0-tól számolt helye az előző kimenetben.
    pub(crate) fn add_rank(&mut self, position: usize) {
        self.ranks[RankBand::from_position(position).index()] += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_results_come_from_one_table() {
        use CommandKind as K;
        for (kind, stdout, stderr, empty) in [
            (
                K::Locate,
                "locate: 2 terms · no match in the project map\n💡 x\n",
                "",
                true,
            ),
            (
                K::Locate,
                "locate: 2 terms · 3 matches in 1 files\n1. a\n",
                "",
                false,
            ),
            (K::Callers, "", "no call target matches 'x'\n", true),
            (K::Callers, "a.php  1 call\n", "", false),
            (K::Search, "(no matches)\n", "", true),
            (K::Show, "root: /p\nℹ no call target matches x\n", "", true),
            (K::Show, "FILE a.php\n  cancel L1-2\n", "", false),
            (K::FrameworkView, "(no route matches)\n", "", true),
            (K::Notes, "(no notes)\n", "", true),
            (K::PackageUsage, "no use of guzzle\n", "", true),
            (K::MethodBody, "(no matches)\n", "", false),
            (K::Modify, "", "", false),
        ] {
            assert_eq!(
                is_empty_result(kind, stdout, stderr),
                empty,
                "{kind:?} {stdout:?}"
            );
        }
        let long = format!("(no matches)\n{}", "x\n".repeat(MAX_EMPTY_LINES));
        assert!(!is_empty_result(K::Show, &long, ""));
    }

    #[test]
    fn a_day_counts_names_and_slots_only() {
        let mut day = DayMeasure::default();
        day.add(
            CommandKind::Locate,
            &Detail {
                opts: vec!["all"],
                empty: true,
                chars: 5_000,
                ..Detail::default()
            },
        );
        day.add_rank(4);
        assert_eq!(day.empty[&CommandKind::Locate], 1);
        assert_eq!(day.opts["locate.all"], 1);
        assert_eq!(day.out[&CommandKind::Locate], [0, 0, 1, 0]);
        assert_eq!(day.ranks, [0, 0, 1, 0]);
    }
}
