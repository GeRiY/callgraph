//! A fájlpárok pontozása. Egy commit a benne módosított `k` fájl párjainak `1/(k-1)` súlyt ad (a nagy commit
//! kevesebbet számít), a súlyt a kor 180 napos felezési idővel csökkenti (a legújabb commithoz mérve, így a
//! kimenet determinisztikus). `conf(a→b) = a két fájlt érintő súlyozott commitok / az `a`-t érintő súlyozott
//! commitok`. Marad a legalább `MIN_COUNT` közös commitú, legalább `MIN_CONF` bizalmú pár; fájlonként a legjobb
//! `TOP_K` társ (bizalom szerint, döntetlennél a közös commitok száma, majd az út).

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use super::store::Commit;

/// Felezési idő napokban.
pub(super) const HALF_LIFE_DAYS: f64 = 180.0;
/// Legalább ennyi közös commit kell egy párhoz.
pub(super) const MIN_COUNT: u32 = 3;
/// Legalább ekkora bizalom kell egy párhoz.
pub(super) const MIN_CONF: f64 = 0.3;
/// Fájlonként ennyi társ marad.
pub(super) const TOP_K: usize = 12;

/// Egy társ: a közös commitok (`together`) és az `a`-t érintő commitok (`of`) nyers száma, és a bizalom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Partner {
    pub path: String,
    pub together: u32,
    pub of: u32,
    pub conf: f32,
}

/// Fájlonként a társak (fájl szerint rendezve). `keep`: a fájl számít-e (követett, nem vendor); a többi a
/// commitból kimarad, mielőtt a méretét számoljuk.
pub(super) fn score(
    commits: &[Commit],
    keep: &dyn Fn(&str) -> bool,
) -> Vec<(String, Vec<Partner>)> {
    let reference = commits.iter().map(|commit| commit.ts).max().unwrap_or(0);
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut names: Vec<&str> = Vec::new();
    // fájlonként: a súlyozott és a nyers commit-szám
    let mut solo: Vec<(f64, u32)> = Vec::new();
    let mut pairs: HashMap<(u32, u32), (f64, u32)> = HashMap::new();
    for commit in commits {
        let files: Vec<&str> = commit
            .files
            .iter()
            .map(String::as_str)
            .filter(|file| keep(file))
            .collect();
        if files.is_empty() {
            continue;
        }
        let age = (reference - commit.ts).max(0) as f64 / 86_400.0;
        let decay = 0.5_f64.powf(age / HALF_LIFE_DAYS);
        let weight = decay / (files.len().saturating_sub(1).max(1)) as f64;
        let mut here: Vec<u32> = Vec::with_capacity(files.len());
        for file in files {
            let id = *ids.entry(file).or_insert_with(|| {
                names.push(file);
                solo.push((0.0, 0));
                (names.len() - 1) as u32
            });
            solo[id as usize].0 += weight;
            solo[id as usize].1 += 1;
            here.push(id);
        }
        here.sort_unstable();
        here.dedup();
        for (at, &a) in here.iter().enumerate() {
            for &b in &here[at + 1..] {
                let entry = pairs.entry((a, b)).or_insert((0.0, 0));
                entry.0 += weight;
                entry.1 += 1;
            }
        }
    }
    let mut table: BTreeMap<&str, Vec<Partner>> = BTreeMap::new();
    for (&(a, b), &(support, count)) in &pairs {
        if count < MIN_COUNT {
            continue;
        }
        for (from, to) in [(a, b), (b, a)] {
            let (weight, of) = solo[from as usize];
            let conf = if weight > 0.0 { support / weight } else { 0.0 };
            if conf >= MIN_CONF {
                table
                    .entry(names[from as usize])
                    .or_default()
                    .push(Partner {
                        path: names[to as usize].to_owned(),
                        together: count,
                        of,
                        conf: conf as f32,
                    });
            }
        }
    }
    table
        .into_iter()
        .map(|(file, mut partners)| {
            partners.sort_by(|a, b| {
                b.conf
                    .total_cmp(&a.conf)
                    .then(b.together.cmp(&a.together))
                    .then_with(|| a.path.cmp(&b.path))
            });
            partners.truncate(TOP_K);
            (file.to_owned(), partners)
        })
        .collect()
}
