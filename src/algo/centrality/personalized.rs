//! Személyre szabott PageRank (véletlen séta visszatéréssel a mag-halmazba): mennyire „közel” áll egy csomópont a
//! magokhoz a hívásgráfban. A séta mindkét irányban halad: a hívott felé teljes súllyal (biztos él 1.0, közvetett —
//! `Via`, keretrendszer-bekötés — 0.8, találgatás 0.3), a hívó felé ennek 0.7-szeresével. A `Leaf` (külső /
//! feloldatlan) célok kimaradnak; a teszt és a szintetikus (fájl-szintű, route) csomópont kap rangot, de nem adja
//! tovább (egy sok metódust hívó teszt vagy `__top__` ne kösse össze a projektet), kivéve, ha maga mag.
//!
//! Számítás: lokális „push” közelítés (Andersen–Chung–Lang): csak a magok környékét járja be, a munka a gráf
//! méretétől független (legfeljebb kb. `1 / (RESTART · PUSH_EPSILON)` lépés, és `MAX_WORK` él-látogatás) — ezért
//! nincs gráf-generációnkénti tára: a magonként más eredmény ritkán ismétlődne, a számolás pedig olcsó.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::algo::graph::{
    CallGraph, Certainty, Edge, FIRST_WIRE, FLAG_SYNTHETIC, FLAG_TEST, NodeId,
};

/// A visszatérés valószínűsége lépésenként (minél nagyobb, annál szűkebb a környék).
const RESTART: f64 = 0.25;
/// A hívó felé lépés súlyszorzója.
const REVERSE: f64 = 0.7;
const CERTAIN_WEIGHT: f64 = 1.0;
const VIA_WEIGHT: f64 = 0.8;
const GUESS_WEIGHT: f64 = 0.3;
/// Ennél kisebb maradék tömeg már nem terjed tovább.
const PUSH_EPSILON: f64 = 1e-4;
/// Az él-látogatások felső korlátja (óriási hubok mellett is gyors marad).
const MAX_WORK: usize = 1_000_000;

/// Az él súlya a hívott felé: biztos 1.0, közvetett vagy bekötés 0.8, találgatás 0.3.
fn weight(edge: &Edge) -> f64 {
    match edge.certainty {
        Certainty::Guess => GUESS_WEIGHT,
        Certainty::Via => VIA_WEIGHT,
        Certainty::Certain if edge.category >= FIRST_WIRE => VIA_WEIGHT,
        Certainty::Certain => CERTAIN_WEIGHT,
    }
}

/// A csomópont szomszédai súllyal (a hívottak és a hívók; `Leaf` és önhívás nélkül) az `out`-ba.
fn neighbours(graph: &CallGraph, node: NodeId, out: &mut Vec<(NodeId, f64)>) {
    out.clear();
    for edge in graph.callees(node) {
        if edge.to != node && !graph.node(edge.to).is_leaf() {
            out.push((edge.to, weight(edge)));
        }
    }
    for (caller, edge) in graph.callers(node) {
        if caller != node {
            out.push((caller, weight(edge) * REVERSE));
        }
    }
}

/// A személyre szabott PageRank a `seeds` magokra (egyenlő kezdő tömeggel; a `Leaf` mag kimarad): csomópontonként
/// a közelítő rang (összege legfeljebb 1; a magoké a legnagyobb). Üres vagy csak `Leaf` magnál üres.
pub(crate) fn personalized(graph: &CallGraph, seeds: &[NodeId]) -> HashMap<NodeId, f64> {
    let mut rank: HashMap<NodeId, f64> = HashMap::new();
    let mut starts: Vec<NodeId> = seeds
        .iter()
        .copied()
        .filter(|&seed| !graph.node(seed).is_leaf())
        .collect();
    starts.sort_unstable();
    starts.dedup();
    if starts.is_empty() {
        return rank;
    }
    let share = 1.0 / starts.len() as f64;
    let origin: HashSet<NodeId> = starts.iter().copied().collect();
    let mut residual: HashMap<NodeId, f64> = HashMap::new();
    let mut queue: VecDeque<NodeId> = VecDeque::new();
    let mut queued: HashSet<NodeId> = HashSet::new();
    for &seed in &starts {
        residual.insert(seed, share);
        queue.push_back(seed);
        queued.insert(seed);
    }
    let mut around: Vec<(NodeId, f64)> = Vec::new();
    let mut work = 0usize;
    while let Some(node) = queue.pop_front() {
        queued.remove(&node);
        let mass = residual.remove(&node).unwrap_or(0.0);
        if mass <= 0.0 {
            continue;
        }
        *rank.entry(node).or_default() += RESTART * mass;
        let info = graph.node(node);
        // a teszt és a szintetikus csomópont nem ad tovább (a maradék tömege elvész)
        if !origin.contains(&node) && (info.has(FLAG_TEST) || info.has(FLAG_SYNTHETIC)) {
            continue;
        }
        if work > MAX_WORK {
            continue;
        }
        neighbours(graph, node, &mut around);
        work += around.len() + 1;
        let total: f64 = around.iter().map(|(_, weight)| weight).sum();
        if total <= 0.0 {
            continue;
        }
        let spread = (1.0 - RESTART) * mass / total;
        for &(next, weight) in &around {
            let left = residual.entry(next).or_default();
            *left += spread * weight;
            if *left >= PUSH_EPSILON && queued.insert(next) {
                queue.push_back(next);
            }
        }
    }
    rank
}
