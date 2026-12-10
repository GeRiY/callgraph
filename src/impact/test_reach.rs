//! Tesztek a hívásgráfban (`crate::algo::CallGraph`): a változott szimbólumot elérő tesztek (fordított bejárás a
//! hívók felé, a legrövidebb ugrásszámmal), és a tesztekből (közvetlenül vagy tranzitívan) elért csomópontok (előre
//! bejárás). A név szerinti találgatás (`Certainty::Guess`) élén át talált eredmény bizonytalan (`?`).
//!
//! A futtatható teszt: tesztfájl `test…` nevű metódusa / függvénye (PHPUnit, pytest, Go, XCTest), a nem tesztfájlban
//! tesztnek jelölt függvény (Rust `#[test]`), a Rust tesztfájl bármely függvénye, és a tesztfájl felső szintje (JS
//! `describe` / `it`, Pest `test()` closure: a fájl a teszt). A tesztfájl többi metódusa segéd (`setUp`, gyártó):
//! a bejárás átmegy rajta a hívóiig.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::algo::{CallGraph, Certainty, FLAG_SYNTHETIC, FLAG_TEST, NodeId};
use crate::locate::rank::is_test_path;

/// Legfeljebb ennyi ugrás a változott szimbólumtól a tesztig.
const MAX_HOPS: u32 = 8;

/// Egy bejárás legfeljebb ennyi csomópontot érint (egy mindenhonnan hívott segédfüggvény se tartson soká).
const MAX_VISITED: usize = 20_000;

/// Egy elért teszt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TestHit {
    pub node: NodeId,
    /// 0: maga a változott teszt, 1: közvetlenül hívja, 2: egy hívón át …
    pub hops: u32,
    /// Csak név szerinti találgatás élén át érhető el.
    pub uncertain: bool,
}

/// A futtatható teszt neve-e (`path` a tesztfájl, `name` a metódus; `__top__`: a fájl felső szintje).
pub(crate) fn runnable_name(path: &str, name: &str) -> bool {
    if !is_test_path(path) {
        // a forrásfájl tesztje (Rust `#[test]`, `mod tests`): a jelölő már eldöntötte
        return true;
    }
    name == "__top__"
        || name.to_ascii_lowercase().starts_with("test")
        || path.to_ascii_lowercase().ends_with(".rs")
}

/// A csomópont teszt-kód-e (teszt vagy segéd): a tesztnek jelölt definíció, vagy a tesztfájl felső szintje.
pub(crate) fn is_test_node(graph: &CallGraph, node: NodeId) -> bool {
    let info = graph.node(node);
    if info.is_leaf() {
        return false;
    }
    info.has(FLAG_TEST) || (info.has(FLAG_SYNTHETIC) && is_test_path(graph.node_file(node)))
}

/// A csomópont futtatható teszt-e.
pub(crate) fn is_runnable(graph: &CallGraph, node: NodeId) -> bool {
    if !is_test_node(graph, node) {
        return false;
    }
    let info = graph.node(node);
    let name = if info.has(FLAG_SYNTHETIC) {
        "__top__"
    } else {
        &*info.name
    };
    runnable_name(graph.node_file(node), name)
}

/// A `sources`-t a hívókon át elérő futtatható tesztek: a legrövidebb ugrásszám, előbb a biztos, aztán az
/// ugrásszám, végül a csomópont szerint rendezve. Egy forrás, ami maga is teszt, 0 ugrással szerepel.
pub(crate) fn tests_reaching(graph: &CallGraph, sources: &[NodeId]) -> Vec<TestHit> {
    let sure = walk_back(graph, sources, false);
    let mut hits: Vec<TestHit> = walk_back(graph, sources, true)
        .into_iter()
        .map(|(node, hops)| match sure.get(&node) {
            Some(&certain) => TestHit {
                node,
                hops: certain,
                uncertain: false,
            },
            None => TestHit {
                node,
                hops,
                uncertain: true,
            },
        })
        .collect();
    hits.sort_by_key(|hit| (hit.hops, hit.uncertain, hit.node));
    hits
}

/// Szélességi bejárás a hívók felé (`guess`: a találgatott éleken át is); a futtatható tesztnél megáll.
fn walk_back(graph: &CallGraph, sources: &[NodeId], guess: bool) -> HashMap<NodeId, u32> {
    let mut seen: HashSet<NodeId> = sources.iter().copied().collect();
    let mut queue: VecDeque<(NodeId, u32)> = sources.iter().map(|&node| (node, 0)).collect();
    let mut found = HashMap::new();
    while let Some((node, hops)) = queue.pop_front() {
        if is_runnable(graph, node) {
            found.entry(node).or_insert(hops);
            continue;
        }
        if hops >= MAX_HOPS || seen.len() >= MAX_VISITED {
            continue;
        }
        for (caller, edge) in graph.callers(node) {
            if !guess && edge.certainty == Certainty::Guess {
                continue;
            }
            if seen.insert(caller) {
                queue.push_back((caller, hops + 1));
            }
        }
    }
    found
}

/// Mennyire érik el a tesztek a csomópontot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reach {
    /// Egy teszt sem éri el.
    None,
    /// Csak találgatott élen át.
    Guess,
    /// Biztos (feloldott vagy keretrendszer-bekötésű) éleken át.
    Sure,
}

/// Minden csomópontra: a teszt-kódból (tesztek és segédeik) előre bejárva elérhető-e, és mennyire biztosan.
pub(crate) fn reached_from_tests(graph: &CallGraph) -> Vec<Reach> {
    let starts: Vec<NodeId> = graph
        .ids()
        .filter(|&node| is_test_node(graph, node))
        .collect();
    let mut reach = vec![Reach::None; graph.len()];
    for (guess, level) in [(true, Reach::Guess), (false, Reach::Sure)] {
        let mut seen = vec![false; graph.len()];
        let mut queue: VecDeque<NodeId> = VecDeque::new();
        for &start in &starts {
            seen[start.0 as usize] = true;
            queue.push_back(start);
        }
        while let Some(node) = queue.pop_front() {
            for edge in graph.callees(node) {
                if !guess && edge.certainty == Certainty::Guess {
                    continue;
                }
                let at = edge.to.0 as usize;
                if !seen[at] {
                    seen[at] = true;
                    reach[at] = reach[at].max(level);
                    queue.push_back(edge.to);
                }
            }
        }
    }
    reach
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_in_test_files_are_not_runnable() {
        assert!(runnable_name("tests/Feature/OrderTest.php", "test_place"));
        assert!(runnable_name("tests/Feature/OrderTest.php", "testPlace"));
        assert!(!runnable_name("tests/Feature/OrderTest.php", "setUp"));
        assert!(!runnable_name("tests/Feature/OrderTest.php", "makeOrder"));
        assert!(runnable_name("tests/cart.test.ts", "__top__"));
        assert!(runnable_name("tests/cart.rs", "totals_add_up"));
        assert!(runnable_name(r"src\cart.rs", "totals_add_up"));
        assert!(runnable_name("pkg/cart_test.go", "TestTotal"));
    }
}
