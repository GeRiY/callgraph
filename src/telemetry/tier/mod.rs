//! Minta: Strategy (a csomag szintje). A `policy::PacketVerdict` választ: az alap-szint (`basic.rs`, 3-as séma)
//! mindenkinek, aki nem mondott nemet, a részletes (`detailed.rs`, 2-es séma) csak a kifejezett `telemetry on`
//! után. A küldés ütemezése (`send.rs`) mindkettőnek ugyanaz.

pub(super) mod basic;
mod detailed;

#[cfg(test)]
mod basic_tests;

use serde::Serialize;

use super::consent::Consent;
use super::payload;
use super::policy::PacketVerdict;
use crate::stats::{Day, StatsStore};

/// Egy csomag-szint.
pub(super) trait Tier: Sync {
    /// A beküldésre váró lezárt napok (régebbi elöl).
    fn pending(&self, store: &StatsStore, consent: &Consent, today: Day) -> Vec<Day> {
        payload::pending_days(store, consent.last_sent_day.as_deref(), today)
    }

    /// A törzs JSON-ja (`pretty`: az előnézethez; küldéskor tömör, a szerver 65 KB-os korlátja miatt).
    fn body(&self, store: &StatsStore, days: &[Day], pretty: bool) -> serde_json::Result<String>;
}

/// A döntéshez tartozó szint; `None`: nem megy csomag.
pub(super) fn of(verdict: PacketVerdict) -> Option<&'static dyn Tier> {
    match verdict {
        PacketVerdict::Basic => Some(&basic::Basic),
        PacketVerdict::Detailed => Some(&detailed::Detailed),
        PacketVerdict::Off(_) | PacketVerdict::NoticePending | PacketVerdict::NoticeToday => None,
    }
}

fn to_json<T: Serialize>(value: &T, pretty: bool) -> serde_json::Result<String> {
    if pretty {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    }
}
