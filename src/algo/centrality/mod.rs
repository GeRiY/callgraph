//! Központiság: PageRank a hívásgráfon. A hívó a hívottnak adja a rangját, így az magas, amit sok (maga is fontos)
//! metódus hív: a projekt közös magja. Élsúly: biztos hívás 1.0, közvetett (`Via`) 0.5, a találgatás kimarad. A
//! tesztek, a feloldatlan / külső (`Leaf`) célok és az önhívások nem számítanak; a kimenő él nélküli csomópont
//! rangja egyenletesen oszlik szét. A számozott testvér-sorozat (`buildSection001` … `buildSection140`: egy osztály
//! azonos hívottakat hívó, csak a záró számban eltérő nevű metódusai — jellemzően generált kód) EGY hívónak számít
//! a rangban és a hívószámban is, különben a közös segédmetódusuk kapná a legnagyobb rangot.
//!
//! A `show <mappa> --format hotspots` a legfontosabb 15 metódust írja ki: `pr` (0–1000, a legnagyobbhoz
//! viszonyítva), a biztos és közvetett (`Via`) hívók (`in`) és hívottak (`out`) száma, hely. `--limit N` (vagy
//! `--full`) után a `size` szakasz: a N (alapból 20) leghosszabb függvény és a mappánkénti függvény-sorösszeg.
//!
//! A személyre szabott változat (`personalized`: véletlen séta visszatéréssel egy mag-halmazba, mindkét irányú
//! élekkel) a `trace --budget` sorainak és a `locate` gráf-közelségének mértéke.

use std::collections::HashMap;

use super::effects::def_label;
use super::graph::{CallGraph, Certainty, FLAG_SYNTHETIC, FLAG_TEST, NodeId};
use super::project::{Project, Scope};
use crate::i18n::Lang;

mod personalized;
mod size;
#[cfg(test)]
mod tests;

pub(crate) use personalized::personalized;

const DAMPING: f64 = 0.85;
const MAX_ITERATIONS: usize = 30;
const EPSILON: f64 = 1e-6;
const VIA_WEIGHT: f64 = 0.5;
/// A kiírt metódusok száma.
const TOP: usize = 15;
/// A `--limit` nélküli leghosszabb-függvények lista hossza.
pub(crate) const DEFAULT_LONGEST: usize = size::DEFAULT;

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
    /// Biztos hívók / hívottak száma (különböző metódusok; egy számozott testvér-sorozat egynek számít).
    pub incoming: u32,
    pub outgoing: u32,
}

/// A számozott testvér-sorozatok (`query::format::series`): csomópont-sorszám → a sorozata első tagjának sorszáma
/// (sorozaton kívül önmaga). Sorozat: egy fájl egy osztályának legalább öt, csak a záró számban eltérő nevű,
/// hézagmentesen számozott metódusa, amelyek ugyanazokat a (nem találgatott) célokat hívják.
fn series_of(graph: &CallGraph, nodes: &[NodeId]) -> Vec<usize> {
    let mut merged: Vec<usize> = (0..nodes.len()).collect();
    // (fájl, konténer) → a metódusok sorszámai
    let mut owners: HashMap<(u32, &str), Vec<usize>> = HashMap::new();
    for (at, &id) in nodes.iter().enumerate() {
        let info = graph.node(id);
        if let Some(container) = info.container.as_deref() {
            owners.entry((info.file, container)).or_default().push(at);
        }
    }
    for list in owners.values() {
        let members: Vec<(&str, Option<String>)> = list
            .iter()
            .map(|&at| {
                let mut callees: Vec<NodeId> = graph
                    .callees(nodes[at])
                    .iter()
                    .filter(|edge| edge.certainty != Certainty::Guess)
                    .map(|edge| edge.to)
                    .collect();
                callees.sort_unstable();
                callees.dedup();
                (&*graph.node(nodes[at]).name, Some(format!("{callees:?}")))
            })
            .collect();
        for series in crate::query::format::series::find(&members) {
            let Some(&first) = series.alike.first() else {
                continue;
            };
            for &member in &series.alike {
                merged[list[member]] = list[first];
            }
        }
    }
    merged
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
    // a számozott testvér-sorozat egy csomópont a rangszámításban: `slot[at]` a metódus (összevont) helye
    let merged = series_of(graph, &nodes);
    let mut slot = vec![usize::MAX; nodes.len()];
    let mut slots = 0;
    for (at, &first) in merged.iter().enumerate() {
        if first == at {
            slot[at] = slots;
            slots += 1;
        }
    }
    let slot_of = |at: usize| slot[merged[at]];
    let mut in_series = vec![false; slots];
    for (at, &first) in merged.iter().enumerate() {
        if first != at {
            in_series[slot[first]] = true;
        }
    }
    let mut out: Adjacency = vec![Vec::new(); slots];
    let mut callees: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for (from, &id) in nodes.iter().enumerate() {
        for edge in graph.callees(id) {
            let Some(&to) = index.get(&edge.to) else {
                continue;
            };
            let (from_slot, to_slot) = (slot_of(from), slot_of(to));
            // önhívás, vagy a sorozat tagjai egymás közt
            if from_slot == to_slot {
                continue;
            }
            let weight = match edge.certainty {
                Certainty::Certain => 1.0,
                Certainty::Via => VIA_WEIGHT,
                Certainty::Guess => continue,
            };
            // a sorozat tagjainak azonos célú élei egyetlen él (a legerősebb súllyal)
            let seen = if in_series[from_slot] {
                out[from_slot]
                    .iter()
                    .position(|(target, _)| *target == to_slot)
            } else {
                None
            };
            match seen {
                Some(known) => {
                    let kept = &mut out[from_slot][known].1;
                    *kept = kept.max(weight);
                }
                None => out[from_slot].push((to_slot, weight)),
            }
            // a számlálóba a biztos és a közvetett (`Via`, pl. trait-metódus hívása `$this->m()`-ként) él is beleszámít
            callees[from].push(to_slot);
            callers[to].push(from_slot);
        }
    }
    let ranks = pagerank(&out);
    let scores: Vec<f64> = (0..nodes.len()).map(|at| ranks[slot_of(at)]).collect();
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
pub(crate) fn report(
    project: &Project<'_>,
    scope: &Scope,
    lang: Lang,
    longest: Option<usize>,
) -> Option<String> {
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
    let mut sources = Sources::default();
    let lines: Vec<(String, Option<usize>)> = shown
        .iter()
        .take(TOP)
        .map(|ranked| {
            let info = graph.node(ranked.node);
            let cog = cog_of(graph, ranked.node, &mut sources);
            let line = format!(
                "{}  {}:{}-{}  pr:{} in:{} out:{}",
                def_label(graph, ranked.node),
                project.file_rel(info.file),
                info.line,
                info.end_line,
                ranked.score,
                ranked.incoming,
                ranked.outgoing
            );
            (line, cog)
        })
        .collect();
    let legend = if lines.iter().any(|(_, cog)| cog.is_some()) {
        lang.pick("; cog = cognitive", "; cog = kognitív")
    } else {
        ""
    };
    let mut text = crate::tfl!(
        lang,
        "hotspots by PageRank, top {} of {} (pr 0-1000; in/out = callers/callees, certain + via{legend})\n",
        "hotspotok PageRank szerint, a {} legfontosabb a {}-ból (pr 0-1000; in/out = hívók/hívottak, biztos + via{legend})\n",
        shown.len().min(TOP),
        shown.len()
    );
    for (line, cog) in lines {
        text.push_str(&line);
        if let Some(cog) = cog {
            text.push_str(&format!(" cog:{cog}"));
        }
        text.push('\n');
    }
    if let Some(limit) = longest {
        text.push_str(&size::section(project, scope, lang, limit));
    }
    Some(text)
}

/// A fájlok forrása fájlonként egyszer olvasva.
type Sources = HashMap<u32, Option<String>>;

/// A csomópont kognitív bonyolultsága; `None`: nem olvasható forrás / nem támogatott nyelv.
fn cog_of(graph: &CallGraph, node: NodeId, sources: &mut Sources) -> Option<usize> {
    let info = graph.node(node);
    let file = graph.file(info.file);
    let source = sources
        .entry(info.file)
        .or_insert_with(|| std::fs::read_to_string(file).ok())
        .as_deref()?;
    let name = info.name.rsplit("::").next().unwrap_or(&info.name);
    crate::core::cognitive::cognitive(file, source, info.line, info.end_line, name)
}

/// A belépő: a projekt megnyitása és a jelentés.
pub(crate) fn run(
    root: &std::path::Path,
    scope: &Scope,
    lang: Lang,
    longest: Option<usize>,
) -> Option<String> {
    super::project::open(root, &|project| report(project, scope, lang, longest)).flatten()
}
