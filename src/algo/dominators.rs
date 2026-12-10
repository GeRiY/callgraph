//! Kötelező pontok (dominátorok): mely metódusokon megy át a hívásgráfban MINDEN út a kezdő(k)ből a cél(ok)ba — a
//! javítás, ellenőrzés vagy naplózás legjobb helye. A `trace A --to B` és a `trace A --to <hatás-fajta>` záró sora.
//!
//! A gráf a `trace --to` élei ([`super::path::follow`]): definícióra mutató, nem útvonal-bekötés hívások; teszt-metódus
//! közbülső csomópont nem lehet. A részgráf a kezdőkből elérhető ÉS valamelyik célba vezető csomópontok; ezen a
//! Cooper–Harvey–Kennedy iteratív algoritmus adja a dominátor-fát egy virtuális gyökérből (a kezdők közös őse).
//! Több cél közös kötelező pontjai a célok dominátor-fabeli legközelebbi közös ősének láncán állnak.
//!
//! Két menet: csak biztos (`Certain` + `Via`) élekkel, és a név szerinti találgatással (`Guess`) együtt. Ami csak az
//! elsőben kötelező (a találgatott él megkerülheti), az bizonytalan (`?`).

use std::collections::{HashMap, HashSet, VecDeque};

use super::graph::{CallGraph, FLAG_TEST, NodeId};
use super::path::follow;

/// A részgráf csomópont-határa: e fölött nincs válasz (a sor elmarad).
const NODE_CAP: usize = 50_000;
/// A még nem számolt közvetlen dominátor jele.
const UNSET: usize = usize::MAX;

/// Egy kötelező pont: a csomópont, és hogy a találgatott élekkel együtt is kötelező-e.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Must {
    pub node: NodeId,
    pub sure: bool,
}

/// Egy menet eredménye: a kötelező pontok a gyökértől a cél felé (a kezdők nélkül), és hogy minden cél elérhető volt-e.
struct Chain {
    nodes: Vec<NodeId>,
    all: bool,
}

/// A `roots`-ból a `targets` mindegyikébe (az elérhetőkbe) vezető minden úton álló csomópontok, sorrendben, a kezdők
/// nélkül; a célok közül az, amelyik a többit is uralja, benne van (a hívó szűri, ha nem kell). `None`: egyik cél
/// sem érhető el, vagy a részgráf túl nagy.
pub(crate) fn must_pass(
    graph: &CallGraph,
    roots: &[NodeId],
    targets: &[NodeId],
) -> Option<Vec<Must>> {
    let certain = chain(graph, roots, targets, false);
    let guessed = chain(graph, roots, targets, true);
    match (certain, guessed) {
        (Some(certain), guessed) => {
            // a találgatással együtt is kötelező, és minden cél ellenőrzött → biztos
            let kept: HashSet<NodeId> = guessed
                .filter(|g| g.all)
                .map(|g| g.nodes.into_iter().collect())
                .unwrap_or_default();
            Some(
                certain
                    .nodes
                    .into_iter()
                    .map(|node| Must {
                        node,
                        sure: kept.contains(&node),
                    })
                    .collect(),
            )
        }
        // csak találgatással van út: a kötelezőség e gráfon értendő (a hívó fejléce kimondja a találgatást)
        (None, Some(guessed)) => Some(
            guessed
                .nodes
                .into_iter()
                .map(|node| Must {
                    node,
                    sure: guessed.all,
                })
                .collect(),
        ),
        (None, None) => None,
    }
}

/// Egy menet: a részgráf felépítése, a dominátor-fa, és a célok közös ősének lánca a gyökérig.
fn chain(graph: &CallGraph, roots: &[NodeId], targets: &[NodeId], guess: bool) -> Option<Chain> {
    let wanted: HashSet<NodeId> = targets.iter().copied().collect();
    // előre: a kezdőkből elérhető csomópontok; a helyi sorszám 1-től (0 a virtuális gyökér)
    let mut index: HashMap<NodeId, usize> = HashMap::new();
    let mut order: Vec<NodeId> = Vec::new();
    let mut queue: VecDeque<NodeId> = VecDeque::new();
    for &root in roots {
        if let std::collections::hash_map::Entry::Vacant(slot) = index.entry(root) {
            order.push(root);
            slot.insert(order.len());
            queue.push_back(root);
        }
    }
    while let Some(node) = queue.pop_front() {
        if order.len() > NODE_CAP {
            return None;
        }
        for edge in graph.callees(node) {
            if !follow(graph, edge, guess)
                || index.contains_key(&edge.to)
                || (graph.node(edge.to).has(FLAG_TEST) && !wanted.contains(&edge.to))
            {
                continue;
            }
            order.push(edge.to);
            index.insert(edge.to, order.len());
            queue.push_back(edge.to);
        }
    }
    let n = order.len() + 1;
    // hátra: az elért célokból a hívókon át, az előre-halmazon belül → a célba vezető („élő”) csomópontok
    let mut live = vec![false; n];
    let mut ends: Vec<usize> = wanted
        .iter()
        .filter_map(|t| index.get(t).copied())
        .collect();
    if ends.is_empty() {
        return None;
    }
    ends.sort_unstable();
    let mut stack = ends.clone();
    for &i in &ends {
        live[i] = true;
    }
    while let Some(i) = stack.pop() {
        for (caller, edge) in graph.callers(order[i - 1]) {
            if !follow(graph, edge, guess) {
                continue;
            }
            if let Some(&j) = index.get(&caller)
                && !live[j]
            {
                live[j] = true;
                stack.push(j);
            }
        }
    }
    // a helyi gráf: a virtuális gyökér → az élő kezdők; élő → élő hívások
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &root in roots {
        let i = index[&root];
        if live[i] && !succ[0].contains(&i) {
            succ[0].push(i);
        }
    }
    for (at, &node) in order.iter().enumerate() {
        let i = at + 1;
        if !live[i] {
            continue;
        }
        for edge in graph.callees(node) {
            if !follow(graph, edge, guess) {
                continue;
            }
            if let Some(&j) = index.get(&edge.to)
                && live[j]
                && !succ[i].contains(&j)
            {
                succ[i].push(j);
            }
        }
    }
    let (idom, post) = dominator_tree(&succ);
    // a célok legközelebbi közös őse a dominátor-fában, majd a lánca a gyökérig
    let mut common = ends[0];
    for &end in &ends[1..] {
        common = intersect(&idom, &post, common, end);
    }
    let root_set: HashSet<NodeId> = roots.iter().copied().collect();
    let mut nodes: Vec<NodeId> = Vec::new();
    let mut at = common;
    while at != 0 {
        let node = order[at - 1];
        if !root_set.contains(&node) {
            nodes.push(node);
        }
        at = idom[at];
    }
    nodes.reverse();
    Some(Chain {
        nodes,
        all: ends.len() == wanted.len(),
    })
}

/// A dominátor-fa (Cooper–Harvey–Kennedy): a közvetlen dominátorok (`idom[0] == 0`) és a csomópontok utósorrendbeli
/// sorszáma. A gyökér a 0; amit a gyökér nem ér el, annak `UNSET` marad.
fn dominator_tree(succ: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let n = succ.len();
    // iteratív mélységi bejárás: utósorrend
    let mut post_order: Vec<usize> = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    seen[0] = true;
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    while let Some(top) = stack.last_mut() {
        let (v, k) = *top;
        match succ[v].get(k) {
            Some(&w) => {
                top.1 += 1;
                if !seen[w] {
                    seen[w] = true;
                    stack.push((w, 0));
                }
            }
            None => {
                post_order.push(v);
                stack.pop();
            }
        }
    }
    let mut post = vec![0; n];
    for (number, &v) in post_order.iter().enumerate() {
        post[v] = number;
    }
    let mut pred: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (v, list) in succ.iter().enumerate() {
        if seen[v] {
            for &w in list {
                pred[w].push(v);
            }
        }
    }
    let mut idom = vec![UNSET; n];
    idom[0] = 0;
    let mut changed = true;
    while changed {
        changed = false;
        // fordított utósorrendben, a gyökér nélkül
        for &v in post_order.iter().rev().skip(1) {
            let mut new = UNSET;
            for &p in &pred[v] {
                if idom[p] == UNSET {
                    continue;
                }
                new = if new == UNSET {
                    p
                } else {
                    intersect(&idom, &post, p, new)
                };
            }
            if new != UNSET && idom[v] != new {
                idom[v] = new;
                changed = true;
            }
        }
    }
    (idom, post)
}

/// Két csomópont legközelebbi közös őse a (részleges) dominátor-fában.
fn intersect(idom: &[usize], post: &[usize], mut a: usize, mut b: usize) -> usize {
    while a != b {
        while post[a] < post[b] {
            a = idom[a];
        }
        while post[b] < post[a] {
            b = idom[b];
        }
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A helyi gráf a széllistából (0 a gyökér).
    fn tree(n: usize, edges: &[(usize, usize)]) -> Vec<usize> {
        let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
        for &(from, to) in edges {
            succ[from].push(to);
        }
        dominator_tree(&succ).0
    }

    #[test]
    fn a_diamond_is_dominated_only_by_its_top() {
        // 0 → 1 → {2, 3} → 4 → 5
        let idom = tree(6, &[(0, 1), (1, 2), (1, 3), (2, 4), (3, 4), (4, 5)]);
        assert_eq!(idom, [0, 0, 1, 1, 1, 4]);
    }

    #[test]
    fn a_loop_back_edge_does_not_break_the_chain() {
        // 0 → 1 → 2 → 3, 3 → 1 (ciklus), 2 → 4
        let idom = tree(5, &[(0, 1), (1, 2), (2, 3), (3, 1), (2, 4)]);
        assert_eq!(idom, [0, 0, 1, 2, 2]);
    }
}
