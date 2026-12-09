//! Központiság: PageRank a hívásgráfon. A hívó a hívottnak adja a rangját, így az magas, amit sok (maga is fontos)
//! metódus hív: a projekt közös magja. Élsúly: biztos hívás 1.0, közvetett (`Via`) 0.5, a találgatás kimarad. A
//! tesztek, a feloldatlan / külső (`Leaf`) célok és az önhívások nem számítanak; a kimenő él nélküli csomópont
//! rangja egyenletesen oszlik szét.
//!
//! A `show <mappa> --format hotspots` a legfontosabb 15 metódust írja ki: `pr` (0–1000, a legnagyobbhoz
//! viszonyítva), a biztos és közvetett (`Via`) hívók (`in`) és hívottak (`out`) száma, hely.

use std::collections::HashMap;

use super::effects::def_label;
use super::graph::{CallGraph, Certainty, FLAG_SYNTHETIC, FLAG_TEST, NodeId};
use super::project::{Project, Scope};
use crate::i18n::Lang;

#[cfg(test)]
mod tests;

const DAMPING: f64 = 0.85;
const MAX_ITERATIONS: usize = 30;
const EPSILON: f64 = 1e-6;
const VIA_WEIGHT: f64 = 0.5;
/// A kiírt metódusok száma.
const TOP: usize = 15;

/// Súlyozott szomszédsági lista: `out[v]` a `v`-ből induló élek (cél, súly).
pub(crate) type Adjacency = Vec<Vec<(usize, f64)>>;

/// PageRank; az eredmény összege 1. A kimenő él nélküli csomópont rangját egyenletesen osztja szét.
pub(crate) fn pagerank(out: &[Vec<(usize, f64)>]) -> Vec<f64> {
    let count = out.len();
    if count == 0 {
        return Vec::new();
    }
    let base = 1.0 / count as f64;
    let totals: Vec<f64> = out
        .iter()
        .map(|edges| edges.iter().map(|(_, weight)| weight).sum())
        .collect();
    let mut rank = vec![base; count];
    for _ in 0..MAX_ITERATIONS {
        let dangling: f64 = (0..count)
            .filter(|&at| totals[at] <= 0.0)
            .map(|at| rank[at])
            .sum();
        let teleport = (1.0 - DAMPING) * base + DAMPING * dangling * base;
        let mut next = vec![teleport; count];
        for (at, edges) in out.iter().enumerate() {
            if totals[at] <= 0.0 {
                continue;
            }
            let share = DAMPING * rank[at] / totals[at];
            for &(to, weight) in edges {
                next[to] += share * weight;
            }
        }
        let delta: f64 = next.iter().zip(&rank).map(|(a, b)| (a - b).abs()).sum();
        rank = next;
        if delta < EPSILON {
            break;
        }
    }
    rank
}

/// Egy metódus rangja.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ranked {
    pub node: NodeId,
    /// 0–1000, a legnagyobb rangú csomóponthoz viszonyítva.
    pub score: u32,
    /// Biztos hívók / hívottak száma (különböző metódusok).
    pub incoming: u32,
    pub outgoing: u32,
}

/// A hívásgráf definíciói (nem teszt, nem `Leaf`) PageRank szerint csökkenő sorrendben (holtversenynél a
/// csomópont sorszáma).
pub(crate) fn rank(graph: &CallGraph) -> Vec<Ranked> {
    let nodes: Vec<NodeId> = graph
        .ids()
        .filter(|&id| {
            let info = graph.node(id);
            !info.is_leaf() && !info.has(FLAG_TEST)
        })
        .collect();
    let index: HashMap<NodeId, usize> =
        nodes.iter().enumerate().map(|(at, &id)| (id, at)).collect();
    let mut out: Adjacency = vec![Vec::new(); nodes.len()];
    let mut callees: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for (from, &id) in nodes.iter().enumerate() {
        for edge in graph.callees(id) {
            let Some(&to) = index.get(&edge.to) else {
                continue;
            };
            if to == from {
                continue;
            }
            let weight = match edge.certainty {
                Certainty::Certain => 1.0,
                Certainty::Via => VIA_WEIGHT,
                Certainty::Guess => continue,
            };
            out[from].push((to, weight));
            // a számlálóba a biztos és a közvetett (`Via`, pl. trait-metódus hívása `$this->m()`-ként) él is beleszámít
            callees[from].push(to);
            callers[to].push(from);
        }
    }
    let scores = pagerank(&out);
    let top = scores.iter().copied().fold(0.0_f64, f64::max);
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
    let distinct = |list: &mut Vec<usize>| {
        list.sort_unstable();
        list.dedup();
        list.len() as u32
    };
    order
        .into_iter()
        .map(|at| Ranked {
            node: nodes[at],
            score: if top > 0.0 {
                (1000.0 * scores[at] / top).round() as u32
            } else {
                0
            },
            incoming: distinct(&mut callers[at]),
            outgoing: distinct(&mut callees[at]),
        })
        .collect()
}

/// A mappa legfontosabb metódusai; `None`, ha nincs egyetlen kapcsolt metódus sem (a hívó a fájl-szintű
/// kimenetre esik vissza).
pub(crate) fn report(project: &Project<'_>, scope: &Scope, lang: Lang) -> Option<String> {
    let graph = project.graph;
    // a rangsor csak a gráftól függ: a tárolt gráfnál egyszer számolódik (`Derived`), a hatókör-szűrés hívásonként
    let timed = || {
        let _timing = crate::timing::span("pagerank");
        rank(graph)
    };
    let computed;
    let ranks: &[Ranked] = match project.cache() {
        Some(cache) => cache.ranks(timed),
        None => {
            computed = timed();
            &computed
        }
    };
    let shown: Vec<Ranked> = ranks
        .iter()
        .copied()
        .filter(|ranked| {
            let info = graph.node(ranked.node);
            !info.has(FLAG_SYNTHETIC)
                && ranked.incoming + ranked.outgoing > 0
                && scope.contains(project.file_rel(info.file))
        })
        .collect();
    if shown.is_empty() {
        return None;
    }
    let mut text = crate::tfl!(
        lang,
        "hotspots by PageRank, top {} of {} (pr 0-1000; in/out = callers/callees, certain + via)\n",
        "hotspotok PageRank szerint, a {} legfontosabb a {}-ból (pr 0-1000; in/out = hívók/hívottak, biztos + via)\n",
        shown.len().min(TOP),
        shown.len()
    );
    for ranked in shown.iter().take(TOP) {
        let info = graph.node(ranked.node);
        text.push_str(&format!(
            "{}  {}:{}-{}  pr:{} in:{} out:{}\n",
            def_label(graph, ranked.node),
            project.file_rel(info.file),
            info.line,
            info.end_line,
            ranked.score,
            ranked.incoming,
            ranked.outgoing
        ));
    }
    Some(text)
}

/// A belépő: a projekt megnyitása és a jelentés.
pub(crate) fn run(root: &std::path::Path, scope: &Scope, lang: Lang) -> Option<String> {
    super::project::open(root, &|project| report(project, scope, lang)).flatten()
}
