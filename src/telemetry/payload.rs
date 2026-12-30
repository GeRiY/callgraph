//! Minta: Data Transfer Object (és az összeállítója). A beküldött JSON: a meglévő napi összesítők (ugyanazok a
//! sávos számok, mint a `stats`-ban — út, név, szöveg, azonosító nincs bennük), csak LEZÁRT napok (a mai nem),
//! legfeljebb 7 nap visszamenőleg, és mellé a verzió, az os/arch, napónként egy véletlen kötegazonosító (csak a
//! szerveroldali duplikátum-szűrésre; a szerver addig tartja meg, a tervezett szerver-módosítás után kb. 9 napig)
//! és a séma verziója. Ez a 2-es séma (részletes szint); a 3-as alap-szint a `tier/basic.rs`.
//!
//! A 2-es séma naponként a parancs-sorrend számait is hordozza: `edges` (`{előző}[!]>{ez}|{rel}|{szünet}` → darab;
//! csak parancsnevek, a cél-viszony neve és sávok) és `sessions` (a lezárt munkamenetek hossz-, időtartam- és
//! ismétlés-sávjai), és `uses` (`{előző}[!]>{ez}|f:{sáv}|s:{sáv}` → darab: a következő hívás célfájlja / szimbóluma
//! benne volt-e az előző kimenetben, és a fájl hányadikként; csak sávnevek). A helyi eseménynapló és a
//! munkamenet-állapot (a kulcsolt hash-ekkel) SOHA nem megy el.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::stats::session::Sessions;
use crate::stats::store::Counters;
use crate::stats::{CommandKind, Day, StatsStore};

/// A séma verziója (2: `edges` és `sessions` naponként).
const SCHEMA: u32 = 2;
/// Ennyi lezárt napot küld legfeljebb visszamenőleg.
const MAX_DAYS: u32 = 7;

/// A beküldés törzse.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Payload {
    pub(super) schema: u32,
    pub(super) version: String,
    pub(super) platform: String,
    pub(super) days: Vec<DayEntry>,
}

/// Egy lezárt nap.
#[derive(Debug, Clone, Serialize)]
pub(super) struct DayEntry {
    pub(super) day: String,
    /// Véletlen kötegazonosító (UUID v4 alakú), naponként új.
    pub(super) batch: String,
    pub(super) commands: BTreeMap<CommandKind, Counters>,
    /// Az átmenet-élek (melyik parancs után melyik jött) → darab.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) edges: BTreeMap<String, u64>,
    /// A lezárt munkamenetek sávjai.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sessions: Option<Sessions>,
    /// Az előző kimenet felhasználása (`{előző}[!]>{ez}|f:{sáv}|s:{sáv}`) → darab.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) uses: BTreeMap<String, u64>,
}

/// A beküldésre váró lezárt napok (régebbi elöl): a `today` előtti legfeljebb 7 nap, az utolsó beküldött nap után,
/// amelyekre van adat.
pub(super) fn pending_days(store: &StatsStore, last_sent: Option<&str>, today: Day) -> Vec<Day> {
    let last = last_sent.and_then(Day::parse);
    (1..=MAX_DAYS)
        .rev()
        .map(|n| today.minus(n))
        .filter(|day| last.is_none_or(|last| *day > last))
        .filter(|day| !store.day_counters(*day).is_empty())
        .collect()
}

/// A törzs a megadott napokra.
pub(super) fn build(store: &StatsStore, days: &[Day]) -> Payload {
    Payload {
        schema: SCHEMA,
        version: crate::update::build_version().to_owned(),
        platform: crate::update::Platform::current().dir(),
        days: days
            .iter()
            .map(|day| {
                let (edges, sessions) = store.day_flow(*day);
                DayEntry {
                    day: day.to_string(),
                    batch: batch_id(),
                    commands: store.day_counters(*day),
                    edges,
                    sessions,
                    uses: store.day_uses(*day),
                }
            })
            .collect(),
    }
}

/// Véletlen UUID v4 alakú azonosító (a szabványos könyvtár véletlen hash-kulcsaiból).
pub(super) fn batch_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut words = [0u64; 2];
    for (at, word) in words.iter_mut().enumerate() {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_usize(at);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        *word = h.finish();
    }
    let hi = (words[0] & 0xffff_ffff_ffff_0fff) | 0x0000_0000_0000_4000;
    let lo = (words[1] & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        hi >> 32,
        (hi >> 16) & 0xffff,
        hi & 0xffff,
        lo >> 48,
        lo & 0xffff_ffff_ffff
    )
}
