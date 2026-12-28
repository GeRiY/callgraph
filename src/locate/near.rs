//! A locate gráf-közelségi lépése (több kifejezésnél, a szöveges rangsor után). Kifejezésenként a rangsor első
//! `SEED_FILES` (nem teszt, nem fordítási / deklarációs, nem `demoted`) fájljának erős egyezései (pontos / összefűzött
//! definíció, fájlnév, szerep-név: a metódus maga, az osztály metódusai, a fájl definíciói) a magok; ezekből
//! személyre szabott PageRank fut a hívásgráfon (`algo::centrality::personalized`, mindkét irányú élekkel).
//!
//! 1. Emelés: az a fájl, amely egy (nem széles körben illő) kifejezésre szövegesen illik (azonosítóként vagy útként),
//!    egy MÁSIK kifejezés definícióihoz pedig a gráfban közel áll — pl. a `cancel` által hívott
//!    `StockService::release` a `stock` + `cancel` kérdésben, vagy a két egyező osztályt összekötő metódus —, arra a
//!    kifejezésre legfeljebb egy név-részletnyi pontot kap (`weight(Kind::Graph)` × a ritkaság × a közelség a
//!    kifejezés legközelebbi nem-mag definíciójához mérve), legfeljebb `MAX_NEAR_TERMS` kifejezésre, és csak ha
//!    ennyit a kifejezésre szövegesen még nem ért el. A szöveges egyezés így is dominál, a pontos / nem pontos szint
//!    nem változik. Az indoklás-sor: `StockService::release()  L25-31  ~ "cancel" (called by OrderService::cancel)`.
//! 2. Holtverseny: azonos szinten és pontszámnál a nagyobb összesített gráf-közelségű fájl kerül előbbre (utána az
//!    út, mint eddig).
//!
//! A széles körben illő kifejezés (`rank::wide`) se magot nem ad, se pontot nem hoz. Hívásgráf nélkül (tároló
//! nélküli projekt) a rangsor változatlan.

use crate::cochange::CoChange;
use std::collections::{HashMap, HashSet};

use crate::algo::centrality::personalized;
use crate::algo::effects::def_label;
use crate::algo::{CallGraph, FLAG_SYNTHETIC, FLAG_TEST, NodeId};

use super::matcher::{Hit, Kind, Symbol};
use super::rank::{
    FileMatch, is_declaration_path, is_test_path, is_translation_path, weight, wide,
};

/// Kifejezésenként ennyi (a rangsor elején álló, nem kizárt) fájl erős egyezései a magok.
const SEED_FILES: usize = 8;
/// Kifejezésenként legfeljebb ennyi mag.
const MAX_SEEDS: usize = 40;
/// A közelség (a kifejezés legközelebbi nem-mag definíciójához mért arány) ez alatt nem hoz pontot.
const NEAR_MIN: f64 = 0.25;
/// Egy fájl legfeljebb ennyi kifejezésre kap gráf-közelségi pontot.
const MAX_NEAR_TERMS: usize = 2;
/// A közös-változás (co-change) társ ennyiszer a bizalmát adja a gráf-közelséghez (a holtversenyben); kicsi, hogy
/// a szöveges rangsort ne írja felül.
const TOGETHER_SHARE: f64 = 0.5;
/// A rangsor első ennyi (nem kizárt, szűk kifejezésre erősen illő) fájljának társai számítanak.
const TOGETHER_ANCHORS: usize = 3;

/// Egy fájl gráf-közelségi pontja egy kifejezésre.
struct Near {
    term: usize,
    /// A fájl legközelebbi definíciója.
    node: NodeId,
    gain: u64,
}

/// Kiinduló fájl-e (magot ad, pontot kaphat): nem teszt, nem fordítási, nem deklarációs, nem `demoted`.
fn plain(file: &FileMatch) -> bool {
    !file.demoted
        && !is_test_path(&file.path)
        && !is_translation_path(&file.path)
        && !is_declaration_path(&file.path)
}

/// Az egyezés definíciói a fájl csomópontjai (`nodes`) közül: a metódus maga, a tároló sor-tartományába eső
/// definíciók, a fájl egészére szóló egyezésnél (fájlnév, szerep-név) mind.
fn seeds_of(graph: &CallGraph, hit: &Hit, nodes: &[NodeId]) -> Vec<NodeId> {
    nodes
        .iter()
        .copied()
        .filter(|&node| {
            let line = graph.node(node).line;
            match &hit.symbol {
                Symbol::Method { line: at, .. } => line == *at,
                Symbol::Container {
                    line: from, end, ..
                } => (*from..=*end).contains(&line),
                Symbol::File => true,
                _ => false,
            }
        })
        .collect()
}

/// A gráf-közeli definíció indoklása: a címkéje, a sorai, és a szomszédos mag (ha van), az irány szerint.
fn near_symbol(graph: &CallGraph, node: NodeId, seeds: &[NodeId]) -> Symbol {
    let info = graph.node(node);
    let calls = graph
        .callees(node)
        .iter()
        .find(|edge| seeds.contains(&edge.to))
        .map(|edge| edge.to);
    let called = graph
        .callers(node)
        .find(|(caller, _)| seeds.contains(caller))
        .map(|(caller, _)| caller);
    let (via, calls) = match (calls, called) {
        (Some(to), _) => (Some(def_label(graph, to)), true),
        (None, Some(from)) => (Some(def_label(graph, from)), false),
        (None, None) => (None, false),
    };
    Symbol::Near {
        name: def_label(graph, node),
        line: info.line,
        end: info.end_line,
        via,
        calls,
    }
}

/// A rangsor a gráf-közelséggel: emelés és holtverseny-bontás (a modul leírása szerint). `rel` a gráf fájlútját a
/// rangsor útjának alakjára hozza; `terms` a kifejezések száma (egy kifejezésnél a rangsor változatlan).
/// Ennyi elöl álló fájl nem kap gráf-pontot (már látszik).
const LIFT_FROM: usize = 2;

/// A `lift` a git-történet (`cochange`) nélkül.
#[cfg(test)]
pub(crate) fn lift(
    files: Vec<FileMatch>,
    graph: &CallGraph,
    rel: &dyn Fn(&str) -> String,
    terms: usize,
) -> Vec<FileMatch> {
    lift_with(files, graph, rel, terms, None)
}

/// A rangsor a gráf-közelséggel és (ha van) a git-története szerint együtt változó társakkal.
pub(crate) fn lift_with(
    mut files: Vec<FileMatch>,
    graph: &CallGraph,
    rel: &dyn Fn(&str) -> String,
    terms: usize,
    together: Option<&CoChange>,
) -> Vec<FileMatch> {
    if terms < 2 || files.len() < 2 || graph.is_empty() {
        return files;
    }
    // a gráf fájl-sorszáma → a rangsor indexe
    let slot_of: Vec<Option<usize>> = {
        let slots: HashMap<&str, usize> = files
            .iter()
            .enumerate()
            .map(|(at, file)| (file.path.as_str(), at))
            .collect();
        (0..graph.file_count() as u32)
            .map(|at| slots.get(rel(graph.file(at)).as_str()).copied())
            .collect()
    };
    // rangsor-indexenként a fájl (nem szintetikus) definíciói
    let mut nodes_of: Vec<Vec<NodeId>> = vec![Vec::new(); files.len()];
    for node in graph.ids() {
        let info = graph.node(node);
        if info.is_leaf() || info.has(FLAG_SYNTHETIC) {
            continue;
        }
        if let Some(Some(at)) = slot_of.get(info.file as usize) {
            nodes_of[*at].push(node);
        }
    }
    // a ritkaság (mint a `rank`-ban): kifejezésenként az egyező fájlok száma
    let total = files.len();
    let mut df: HashMap<usize, usize> = HashMap::new();
    for file in &files {
        for term in file.terms() {
            *df.entry(term).or_default() += 1;
        }
    }
    let narrow = |term: usize| df.get(&term).is_some_and(|&matched| !wide(matched, total));
    let idf = |term: usize| {
        let matched = df.get(&term).copied().unwrap_or(1).max(1) as f64;
        1.0 + (total as f64 / matched).ln()
    };
    // kifejezésenként a magok
    let mut seeds: HashMap<usize, Vec<NodeId>> = HashMap::new();
    for (at, file) in files
        .iter()
        .enumerate()
        .filter(|(_, file)| plain(file))
        .take(SEED_FILES)
    {
        for hit in &file.hits {
            if hit.kind > Kind::RoleName || !narrow(hit.term) {
                continue;
            }
            let list = seeds.entry(hit.term).or_default();
            for node in seeds_of(graph, hit, &nodes_of[at]) {
                if list.len() < MAX_SEEDS && !list.contains(&node) {
                    list.push(node);
                }
            }
        }
    }
    let mut ordered: Vec<usize> = seeds.keys().copied().collect();
    ordered.sort_unstable();
    let mut found: Vec<Vec<Near>> = (0..files.len()).map(|_| Vec::new()).collect();
    let mut closeness: Vec<f64> = vec![0.0; files.len()];
    for term in ordered {
        let Some(origin) = seeds.get(&term).filter(|list| !list.is_empty()) else {
            continue;
        };
        let ranks = personalized(graph, origin);
        let own: HashSet<NodeId> = origin.iter().copied().collect();
        // a mérce: a kifejezés legközelebbi nem-mag, nem teszt, nem szintetikus definíciója
        let counts = |node: NodeId| {
            let info = graph.node(node);
            !own.contains(&node)
                && !info.is_leaf()
                && !info.has(FLAG_SYNTHETIC)
                && !info.has(FLAG_TEST)
        };
        let top = ranks
            .iter()
            .filter(|(node, _)| counts(**node))
            .map(|(_, value)| *value)
            .fold(0.0_f64, f64::max);
        if top <= 0.0 {
            continue;
        }
        let rarity = idf(term);
        for (at, file) in files.iter().enumerate() {
            let best = nodes_of[at]
                .iter()
                .copied()
                .filter(|&node| counts(node))
                .filter_map(|node| ranks.get(&node).map(|value| (node, *value)))
                .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)));
            let Some((node, value)) = best else {
                continue;
            };
            let near = value / top;
            closeness[at] += near;
            // az első két fájl már elöl van, a kifejezésre szövegesen illő fájlnak a gráf-sor csak zaj (token)
            if at < LIFT_FROM || near < NEAR_MIN || !plain(file) {
                continue;
            }
            if file.hits.iter().any(|hit| hit.term == term) {
                continue;
            }
            let gain = weight(Kind::Graph) as f64 * rarity * near;
            if gain >= 1.0 {
                found[at].push(Near {
                    term,
                    node,
                    gain: gain.round() as u64,
                });
            }
        }
    }
    // a git-történet szerint együtt változó társak: a legjobb fájlok társai a bizalmukkal (kis súllyal) a
    // holtversenyben, az elöl nem álló fájlnál indoklás-sorral; a szöveges pontszámot nem érintik
    let mut together_hits: Vec<(usize, Hit)> = Vec::new();
    if let Some(table) = together {
        let slots: HashMap<&str, usize> = files
            .iter()
            .enumerate()
            .map(|(at, file)| (file.path.as_str(), at))
            .collect();
        let anchors: Vec<(usize, usize)> = files
            .iter()
            .enumerate()
            .filter(|(_, file)| plain(file))
            .take(TOGETHER_ANCHORS)
            .filter_map(|(at, file)| {
                file.hits
                    .iter()
                    .find(|hit| hit.kind <= Kind::RoleName && narrow(hit.term))
                    .map(|hit| (at, hit.term))
            })
            .collect();
        let mut best: Vec<Option<(f64, usize, usize)>> = vec![None; files.len()];
        for (anchor, term) in anchors {
            for partner in table.partners(&files[anchor].path) {
                let conf = f64::from(partner.conf);
                if conf < NEAR_MIN {
                    continue;
                }
                let Some(&at) = slots.get(partner.path.as_str()) else {
                    continue;
                };
                if at == anchor || !plain(&files[at]) {
                    continue;
                }
                closeness[at] += conf * TOGETHER_SHARE;
                if best[at].is_none_or(|(old, ..)| conf > old) {
                    best[at] = Some((conf, anchor, term));
                }
            }
        }
        for (at, found) in best.iter().enumerate() {
            if let Some((_, anchor, term)) = found
                && at >= LIFT_FROM
            {
                together_hits.push((
                    at,
                    Hit {
                        term: *term,
                        kind: Kind::Graph,
                        symbol: Symbol::Together {
                            seed: files[*anchor].path.clone(),
                        },
                    },
                ));
            }
        }
    }
    for (at, file) in files.iter_mut().enumerate() {
        let mut near = std::mem::take(&mut found[at]);
        // a fájl egy MÁSIK (pontos) kifejezésre szövegesen is illik: azonosítóként vagy útként
        near.retain(|candidate| {
            file.hits.iter().any(|hit| {
                hit.term != candidate.term && hit.kind <= Kind::NamePart && narrow(hit.term)
            })
        });
        near.sort_by(|a, b| b.gain.cmp(&a.gain).then(a.term.cmp(&b.term)));
        near.truncate(MAX_NEAR_TERMS);
        for candidate in near {
            file.score += candidate.gain;
            let origin = seeds.get(&candidate.term).map_or(&[][..], Vec::as_slice);
            file.hits.push(Hit {
                term: candidate.term,
                kind: Kind::Graph,
                symbol: near_symbol(graph, candidate.node, origin),
            });
        }
    }
    for (at, hit) in together_hits {
        files[at].hits.push(hit);
    }
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by(|&a, &b| {
        files[b]
            .exact
            .cmp(&files[a].exact)
            .then(files[b].score.cmp(&files[a].score))
            .then(closeness[b].total_cmp(&closeness[a]))
            .then_with(|| files[a].path.cmp(&files[b].path))
    });
    let mut slots: Vec<Option<FileMatch>> = files.into_iter().map(Some).collect();
    order
        .into_iter()
        .filter_map(|at| slots[at].take())
        .collect()
}
