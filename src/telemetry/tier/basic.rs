//! Az alap-szint (3-as séma): a helyi számlálókból itt, a gépen számolt arányok és sávok — nyers szám, azonosító,
//! kliens, nyelv, név, út soha. A mezőlista kötött (a szerver az ismeretlen kulcsot vagy sávot az egész csomaggal
//! együtt elutasítja). Az összes sávozás a `bands.rs`-ben van.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{Tier, to_json};
use crate::stats::measure::{DayMeasure, has_empty};
use crate::stats::session::Sessions;
use crate::stats::store::Counters;
use crate::stats::{CommandKind, Day, StatsStore};
use crate::telemetry::bands::{
    OutputBand, RankBand, count_band, latency_band, rate_band, session_band,
};
use crate::telemetry::consent::Consent;
use crate::telemetry::payload;

const SCHEMA: u32 = 3;
/// Legfeljebb ennyi kapcsoló-kulcs naponként (a leggyakoribbak).
const MAX_OPTS: usize = 60;
/// A nap ennyi leggyakoribb átmenete.
const MAX_ORDER: usize = 20;

/// A törzs.
#[derive(Debug, Serialize)]
pub(crate) struct Report {
    schema: u32,
    version: String,
    platform: String,
    days: Vec<DayReport>,
}

#[derive(Debug, Serialize)]
struct DayReport {
    day: String,
    /// Véletlen, naponként új; csak a szerveroldali duplikátum-szűréshez.
    batch: String,
    commands: BTreeMap<CommandKind, CommandReport>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    opts: BTreeMap<String, &'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quality: Option<Quality>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    order: BTreeMap<String, &'static str>,
}

#[derive(Debug, Serialize)]
struct CommandReport {
    calls: &'static str,
    err: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    empty: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lat: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<&'static str>,
}

#[derive(Debug, Serialize)]
struct Quality {
    used: &'static str,
    rank: &'static str,
    reask: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<&'static str>,
}

pub(super) struct Basic;

impl Tier for Basic {
    /// A tájékoztatás napja előtti adat nem megy el.
    fn pending(&self, store: &StatsStore, consent: &Consent, today: Day) -> Vec<Day> {
        payload::pending_days(store, consent.last_sent_day.as_deref(), today)
            .into_iter()
            .filter(|day| consent.notice_day.is_some_and(|notice| *day >= notice))
            .filter(|day| store.day_counters(*day).values().any(|c| c.calls > 0))
            .collect()
    }

    fn body(&self, store: &StatsStore, days: &[Day], pretty: bool) -> serde_json::Result<String> {
        let report = build(
            store,
            days,
            crate::update::build_version(),
            &crate::update::Platform::current().dir(),
            &payload::batch_id,
        );
        to_json(&report, pretty)
    }
}

/// A törzs a megadott napokra (tiszta a tárolón és az azonosító-forráson; aranyteszt: `basic_tests.rs`).
pub(super) fn build(
    store: &StatsStore,
    days: &[Day],
    version: &str,
    platform: &str,
    batch: &dyn Fn() -> String,
) -> Report {
    Report {
        schema: SCHEMA,
        version: version.to_owned(),
        platform: platform.to_owned(),
        days: days
            .iter()
            .filter_map(|day| day_report(store, *day, batch))
            .collect(),
    }
}

/// Egy nap; hívás nélkül nincs bejegyzés (a `commands` nem lehet üres).
fn day_report(store: &StatsStore, day: Day, batch: &dyn Fn() -> String) -> Option<DayReport> {
    let mut counters = store.day_counters(day);
    counters.retain(|_, c| c.calls > 0);
    if counters.is_empty() {
        return None;
    }
    let measure = store.day_measure(day);
    let (edges, sessions) = store.day_flow(day);
    Some(DayReport {
        day: day.to_string(),
        batch: batch(),
        commands: counters
            .iter()
            .map(|(kind, c)| (*kind, command(*kind, c, &measure)))
            .collect(),
        opts: opts(&measure),
        quality: quality(&counters, &store.day_uses(day), &measure, sessions.as_ref()),
        order: order(&edges),
    })
}

fn command(kind: CommandKind, counters: &Counters, measure: &DayMeasure) -> CommandReport {
    let succeeded = counters.calls.saturating_sub(counters.error_count());
    let empty = (has_empty(kind) && succeeded > 0)
        .then(|| rate_band(measure.empty.get(&kind).copied().unwrap_or(0), succeeded));
    CommandReport {
        // a hívás nélküli parancs már kimaradt
        calls: count_band(counters.calls).unwrap_or("1-10"),
        err: rate_band(counters.error_count(), counters.calls),
        empty,
        lat: latency_band(&counters.latency),
        size: measure.out.get(&kind).and_then(OutputBand::median),
    }
}

/// A darabszám szerint legnagyobb `max` kulcs, sávozva.
fn top(counts: BTreeMap<String, u64>, max: usize) -> BTreeMap<String, &'static str> {
    let mut counts: Vec<(String, u64)> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts
        .into_iter()
        .take(max)
        .filter_map(|(key, n)| count_band(n).map(|band| (key, band)))
        .collect()
}

fn opts(measure: &DayMeasure) -> BTreeMap<String, &'static str> {
    top(measure.opts.clone(), MAX_OPTS)
}

/// „Melyik parancs után melyik jött”: az élek a viszony, a szünet és a hibajel nélkül összevonva; a munkamenet
/// eleje / vége nem parancs.
fn order(edges: &BTreeMap<String, u64>) -> BTreeMap<String, &'static str> {
    let mut pairs: BTreeMap<String, u64> = BTreeMap::new();
    for (key, n) in edges {
        let Some((from, to)) = key.split('|').next().and_then(|p| p.split_once('>')) else {
            continue;
        };
        let from = from.trim_end_matches('!');
        if from != "start" && to != "end" {
            *pairs.entry(format!("{from}>{to}")).or_default() += n;
        }
    }
    top(pairs, MAX_ORDER)
}

/// Az eredmények minősége. A hookok automatikus hívásai nem számítanak; `used`: a következő hívás célfájlja vagy
/// szimbóluma benne volt az előző kimenetben; `reask`: ugyanaz a parancs jött újra, az előző kimenet felhasználása
/// nélkül.
fn quality(
    counters: &BTreeMap<CommandKind, Counters>,
    uses: &BTreeMap<String, u64>,
    measure: &DayMeasure,
    sessions: Option<&Sessions>,
) -> Option<Quality> {
    let calls: u64 = counters
        .iter()
        .filter(|(kind, _)| **kind != CommandKind::Hook)
        .map(|(_, c)| c.calls)
        .sum();
    if calls == 0 {
        return None;
    }
    let (mut used, mut reask) = (0u64, 0u64);
    for (key, n) in uses {
        let mut parts = key.split('|');
        let (Some((from, to)), Some(file), Some(sym)) = (
            parts.next().and_then(|p| p.split_once('>')),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        if matches!(file, "f:hit1" | "f:hit5" | "f:hit") || sym == "s:hit" {
            used += n;
        } else if from.trim_end_matches('!') == to {
            reask += n;
        }
    }
    Some(Quality {
        used: rate_band(used, calls),
        rank: RankBand::typical(&measure.ranks),
        reask: rate_band(reask, calls),
        session: sessions.and_then(|s| session_band(&s.len)),
    })
}
