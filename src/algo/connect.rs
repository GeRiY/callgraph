//! `trace <A> --to <B> --to <C>`: hogyan függ össze több szimbólum. A hívásgráfból menet közben irányítatlan, súlyozott
//! nézet készül (hívottak ∪ hívók; biztos él 1,0, közvetett 1,2, bekötés 1,0, találgatás csak ha másképp nincs
//! kapcsolat), a csomópont belépési költsége a fokszám logaritmusával nő (a segéd-csomópontok, naplózás, ősosztályok
//! elkerülése). Takahashi–Matsuyama: az első szimbólumtól indulva mindig a fához legközelebbi hátralévő szimbólumot
//! kapcsolja a fához (Dijkstra a teljes fáról). Minden fa-él megőrzi az irányát (`→` hív, `←` hívja).
//!
//! Ha egy szimbólum nem érhető el, a `missing:` sor mondja ki (a legközelebb elért csomóponttal); a hívó által adott
//! fájl-kapcsolat (közös változás a git-történetben) `≈` sorként, nem hívásként pótolja.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use super::effects::def_label;
use super::graph::{CallGraph, Certainty, Edge, FIRST_WIRE, FLAG_TEST, NodeId};
use super::path::{follow, frontier, place, wire_text};
use crate::i18n::Lang;

/// A kimenet sorainak felső határa (`--full` nélkül).
const MAX_LINES: usize = 25;
/// A bejárt csomópontok felső határa egy csatlakoztatásnál.
const NODE_CAP: usize = 20_000;
/// Élköltségek ezredekben (egész szám: a döntetlen platformfüggetlen).
const CERTAIN: u32 = 1000;
const VIA: u32 = 1200;
const GUESS: u32 = 1500;
/// A csomópont belépési költsége: a fokszám bitszélessége (≈ log2) ennyiszer.
const HUB: u32 = 300;

/// Egy fa-él: `from` → `to` a fa irányában (a szülőtől a gyerekig); a `forward` igaz, ha a szülő hívja a gyereket,
/// hamis, ha a gyerek hívja a szülőt.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Step {
    pub from: NodeId,
    pub to: NodeId,
    pub edge: Edge,
    pub forward: bool,
}

/// Az összekötő fa.
#[derive(Debug)]
pub(crate) struct Connected {
    /// Az első szimbólum csomópontja.
    pub root: NodeId,
    /// A fa csomópontjai beszúrási sorrendben (a gyökérrel kezdve).
    pub order: Vec<NodeId>,
    /// Gyerek → a hozzá vezető él.
    pub parent: HashMap<NodeId, Step>,
    /// A fába került szimbólumok: (a szimbólum sorszáma, a csomópontja).
    pub hits: Vec<(usize, NodeId)>,
    /// Az el nem ért szimbólumok sorszáma.
    pub missing: Vec<usize>,
    /// Van-e név szerinti találgatású (`?`) él a fában.
    pub guess: bool,
}

impl Connected {
    /// A fa-élek száma.
    pub(crate) fn hops(&self) -> usize {
        self.order.len().saturating_sub(1)
    }
}

fn edge_cost(edge: &Edge) -> u32 {
    if edge.category >= FIRST_WIRE {
        return CERTAIN;
    }
    match edge.certainty {
        Certainty::Certain => CERTAIN,
        Certainty::Via => VIA,
        Certainty::Guess => GUESS,
    }
}

/// A csomópont belépési felára: a fokszám bitszélessége (a hívó és a hívott élek együtt).
fn penalty(graph: &CallGraph, node: NodeId) -> u32 {
    let degree = graph.callees(node).len() + graph.callers(node).count();
    (usize::BITS - degree.leading_zeros()) * HUB
}

/// A csomópont szomszédai irányítatlanul: a hívottak (`forward`) és a hívók.
fn neighbors(
    graph: &CallGraph,
    node: NodeId,
    guess: bool,
    keep: &dyn Fn(NodeId) -> bool,
) -> Vec<Step> {
    let mut out = Vec::new();
    for edge in graph.callees(node) {
        if edge.to != node && follow(graph, edge, guess) && keep(edge.to) {
            out.push(Step {
                from: node,
                to: edge.to,
                edge: *edge,
                forward: true,
            });
        }
    }
    for (caller, edge) in graph.callers(node) {
        if caller != node && follow(graph, edge, guess) && keep(caller) {
            out.push(Step {
                from: node,
                to: caller,
                edge: *edge,
                forward: false,
            });
        }
    }
    out
}

/// A fa azon csomópontjai, ahová a fa valamelyik szimbólumától út vezet, amely már hívott felé lépett (hívó → hívott):
/// onnan a fa nem bővülhet hívó felé. Egy kapcsolat előbb hívó felé, aztán hívott felé haladhat (`A ← X → B`: „X mindkettőt
/// hívja"), de hívott után hívó felé nem (`A → Y ← B`: „mindketten hívják Y-t" nem összefüggés).
fn down_nodes(found: &Connected) -> HashSet<NodeId> {
    let mut adjacent: HashMap<NodeId, Vec<(NodeId, bool)>> = HashMap::new();
    for (&child, step) in &found.parent {
        adjacent
            .entry(step.from)
            .or_default()
            .push((child, step.forward));
        adjacent
            .entry(child)
            .or_default()
            .push((step.from, !step.forward));
    }
    let mut down = HashSet::new();
    for &(_, asked) in &found.hits {
        let mut seen: HashSet<NodeId> = HashSet::from([asked]);
        let mut stack = vec![(asked, false)];
        while let Some((node, low)) = stack.pop() {
            if low {
                down.insert(node);
            }
            for &(next, toward_callee) in adjacent.get(&node).into_iter().flatten() {
                if seen.insert(next) {
                    stack.push((next, low || toward_callee));
                }
            }
        }
    }
    down
}

/// A fától a legolcsóbb úton elérhető cél (Dijkstra a fa minden csomópontjából); az út élei a fától a célig. Az
/// irány-szabály (lásd `down_nodes`): hívott felé lépés után nincs lépés hívó felé.
fn attach(
    graph: &CallGraph,
    tree: &[NodeId],
    down: &HashSet<NodeId>,
    targets: &HashSet<NodeId>,
    keep: &dyn Fn(NodeId) -> bool,
    depth: usize,
    guess: bool,
) -> Option<Vec<Step>> {
    // (csomópont, hívott felé léptünk-e már)
    type State = (NodeId, bool);
    type Known = (u32, usize, Option<(Step, bool)>);
    let mut best: HashMap<State, Known> = tree
        .iter()
        .map(|&n| ((n, down.contains(&n)), (0, 0, None)))
        .collect();
    let mut heap: BinaryHeap<Reverse<(u32, NodeId, bool)>> = tree
        .iter()
        .map(|&n| Reverse((0, n, down.contains(&n))))
        .collect();
    while let Some(Reverse((cost, node, low))) = heap.pop() {
        let (known, hops, reached) = best[&(node, low)];
        if cost > known {
            continue;
        }
        if targets.contains(&node) {
            let mut steps = Vec::new();
            let mut at = (node, low);
            while let Some((step, before)) = best[&at].2 {
                steps.push(step);
                at = (step.from, before);
            }
            steps.reverse();
            return Some(steps);
        }
        if hops >= depth {
            continue;
        }
        if best.len() > NODE_CAP {
            break;
        }
        for step in neighbors(graph, node, guess, keep) {
            if low && !step.forward {
                continue;
            }
            // Regisztráló csomóponton (route-/listener-tábla) át nincs út előbb felfelé, aztán lefelé.
            if reached.is_some_and(|(prev, _)| {
                !prev.forward
                    && step.forward
                    && prev.edge.category >= FIRST_WIRE
                    && step.edge.category >= FIRST_WIRE
            }) {
                continue;
            }
            let enter = if targets.contains(&step.to) {
                0
            } else {
                penalty(graph, step.to)
            };
            let next = cost + edge_cost(&step.edge) + enter;
            let state = (step.to, low || step.forward);
            if best.get(&state).is_none_or(|&(c, _, _)| next < c) {
                best.insert(state, (next, hops + 1, Some((step, low))));
                heap.push(Reverse((next, state.0, state.1)));
            }
        }
    }
    None
}

fn build(graph: &CallGraph, terminals: &[Vec<NodeId>], depth: usize, guess: bool) -> Connected {
    let all: HashSet<NodeId> = terminals.iter().flatten().copied().collect();
    let keep = |node: NodeId| {
        let n = graph.node(node);
        all.contains(&node) || (!n.has(FLAG_TEST) && &*n.name != "__top__")
    };
    let root = terminals[0][0];
    let mut found = Connected {
        root,
        order: vec![root],
        parent: HashMap::new(),
        hits: vec![(0, root)],
        missing: Vec::new(),
        guess: false,
    };
    let mut in_tree: HashSet<NodeId> = HashSet::from([root]);
    let mut remaining: Vec<usize> = (1..terminals.len()).collect();
    loop {
        remaining.retain(
            |&i| match terminals[i].iter().find(|n| in_tree.contains(n)) {
                Some(&node) => {
                    found.hits.push((i, node));
                    false
                }
                None => true,
            },
        );
        if remaining.is_empty() {
            break;
        }
        let targets: HashSet<NodeId> = remaining
            .iter()
            .flat_map(|&i| terminals[i].iter().copied())
            .collect();
        let down = down_nodes(&found);
        let Some(steps) = attach(graph, &found.order, &down, &targets, &keep, depth, guess) else {
            break;
        };
        for step in steps {
            if in_tree.insert(step.to) {
                found.guess |= step.edge.certainty == Certainty::Guess;
                found.order.push(step.to);
                found.parent.insert(step.to, step);
            }
        }
    }
    found.missing = remaining;
    found
}

/// Az `terminals` (szimbólumonként a lehetséges csomópontok, nem üresek) összekötése `depth` ugrásnyi szakaszokkal.
/// Előbb csak biztos élekkel; ha így marad el nem ért szimbólum, a találgatással is, és az jobb, ha többet elér.
pub(crate) fn connect(graph: &CallGraph, terminals: &[Vec<NodeId>], depth: usize) -> Connected {
    let depth = depth.clamp(1, super::path::MAX_DEPTH);
    let strict = build(graph, terminals, depth, false);
    if strict.missing.is_empty() {
        return strict;
    }
    let loose = build(graph, terminals, depth, true);
    if loose.missing.len() < strict.missing.len() {
        loose
    } else {
        strict
    }
}

/// A fa soronként: a csomópont, az oda vezető hívás helye (`→` hív, `←` hívja), a kért szimbólum `*`-gal.
struct Lines<'a> {
    graph: &'a CallGraph,
    found: &'a Connected,
    kids: HashMap<NodeId, Vec<NodeId>>,
    asked: HashSet<NodeId>,
    rel: &'a dyn Fn(&str) -> String,
    lang: Lang,
}

impl Lines<'_> {
    fn walk(&self, node: NodeId, level: usize, out: &mut Vec<String>) {
        let graph = self.graph;
        let indent = "  ".repeat(level);
        let label = def_label(graph, node);
        let star = if self.asked.contains(&node) { " *" } else { "" };
        match self.found.parent.get(&node) {
            None => {
                let file = (self.rel)(graph.node_file(node));
                let at = format!("{file}:{}", graph.node(node).line);
                out.push(format!("{label}  {at}{star}"));
            }
            Some(step) => {
                let arrow = if step.forward { "→" } else { "←" };
                let mark = if step.edge.certainty == Certainty::Guess {
                    " ?"
                } else {
                    ""
                };
                let site = place(graph, self.rel, step.edge.call_site);
                // a bekötés-ugrás (event → figyelő) a hívó és a hívott között áll, mint az `út` lépéseinél
                let caller = if step.forward { step.from } else { step.to };
                let wire = wire_text(graph, self.rel, caller, &step.edge, self.lang)
                    .map(|text| format!("{indent}  {text}"));
                let line = format!("{indent}{arrow} {label}  {site}{mark}{star}");
                if step.forward {
                    out.extend(wire);
                    out.push(line);
                } else {
                    out.push(line);
                    out.extend(wire);
                }
            }
        }
        for &kid in self.kids.get(&node).into_iter().flatten() {
            self.walk(kid, level + 1, out);
        }
    }
}

/// A válasz szövege. A `names` a szimbólumok megadott nevei (a `terminals` sorrendjében); a `links` két fájl (a
/// projekthez viszonyított út) hívás nélküli kapcsolatát adja szövegként (pl. közös változás), ha van.
pub(crate) fn render(
    graph: &CallGraph,
    found: &Connected,
    symbols: &[(&str, Vec<NodeId>)],
    request: (usize, bool),
    links: &dyn Fn(&str, &str) -> Option<String>,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    let (depth, full) = request;
    let depth = depth.clamp(1, super::path::MAX_DEPTH);
    let mut kids: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for node in found.order.iter().skip(1) {
        kids.entry(found.parent[node].from).or_default().push(*node);
    }
    let lines = Lines {
        graph,
        found,
        kids,
        asked: found.hits.iter().map(|&(_, node)| node).collect(),
        rel,
        lang,
    };
    let mut tree = Vec::new();
    lines.walk(found.root, 0, &mut tree);
    let mut tail = Vec::new();
    let reached: Vec<NodeId> = found.hits.iter().map(|&(_, node)| node).collect();
    for &i in &found.missing {
        let name = symbols[i].0;
        let file_of = |node: NodeId| rel(graph.node_file(node));
        // nincs hívás-kapcsolat: a fájlok hívás nélküli kapcsolata (a git-történetből), `≈`-sel jelölve
        let link = symbols[i].1.first().and_then(|&mine| {
            found.hits.iter().find_map(|&(j, node)| {
                links(&file_of(mine), &file_of(node)).map(|text| (symbols[j].0, text))
            })
        });
        if let Some((other, text)) = link {
            tail.push(format!("≈ {name} ~ {other}: {text}"));
            continue;
        }
        let near = frontier(graph, &reached, &symbols[i].1, depth)
            .0
            .first()
            .map(|&node| {
                let at = format!("{}:{}", file_of(node), graph.node(node).line);
                format!("; nearest: {} {at}", def_label(graph, node))
            })
            .unwrap_or_default();
        tail.push(crate::tfl!(
            lang,
            "missing: {name} (no link within {depth} hops{near})",
            "hiányzik: {name} (nincs kapcsolat {depth} ugrásnyin belül{near})"
        ));
    }
    let (symbols, nodes, hops) = (symbols.len(), found.order.len(), found.hops());
    let note = if found.guess {
        crate::tfl!(
            lang,
            " (? = name-only guess)",
            " (? = név szerinti találgatás)"
        )
    } else {
        String::new()
    };
    let head = crate::tfl!(
        lang,
        "connect {symbols} symbols · {nodes} nodes · {hops} hops{note}",
        "összekötés {symbols} szimbólum · {nodes} csomópont · {hops} ugrás{note}"
    );
    let room = MAX_LINES.saturating_sub(1 + tail.len()).max(3);
    if !full && tree.len() > room {
        let more = tree.len() - (room - 1);
        tree.truncate(room - 1);
        tree.push(crate::tfl!(
            lang,
            "… +{more} more (--full)",
            "… +{more} további (--full)"
        ));
    }
    let mut out = vec![head];
    out.extend(tree);
    out.extend(tail);
    format!("{}\n", out.join("\n"))
}

#[cfg(test)]
mod tests;
