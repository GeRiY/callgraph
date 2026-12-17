//! Réteg-fallback: ha a projektben nincs felismert (név / mappa szerinti) réteg, a rétegeket a könyvtárak közti
//! biztos hívásokból vezeti le. Modul = a fájl könyvtára (ha az egész projekt egy könyvtár, maga a fájl); a körök
//! (erősen összefüggő komponensek) egy csomóponttá olvadnak; a szint a leghosszabb út hossza a hívottság nélküli
//! csomópontoktól (`L0` = senki sem hívja), azaz a kondenzált gráf topologikus szintje.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Ctx, MAX_LAYERS, real, scc};
use crate::algo::graph::{Certainty, NodeId};

/// A modulok: név, sorszám és a hatókörbeli metódusok száma.
#[derive(Default)]
struct Modules {
    ids: HashMap<String, usize>,
    names: Vec<String>,
    counts: Vec<usize>,
}

impl Modules {
    fn intern(&mut self, key: &str) -> usize {
        if let Some(&id) = self.ids.get(key) {
            return id;
        }
        let id = self.names.len();
        self.ids.insert(key.to_owned(), id);
        self.names.push(key.to_owned());
        self.counts.push(0);
        id
    }
}

/// Egy sorban legfeljebb ennyi modulnév.
const MAX_NAMES: usize = 4;

/// A szint-sorok; ha nincs modulok közti hívás, a „nincs felismert réteg” sor.
pub(super) fn section(ctx: &Ctx<'_>) -> Vec<String> {
    let lang = ctx.lang;
    let none = || {
        vec![crate::tfl!(
            lang,
            "layers: none recognized in scope",
            "rétegek: a hatókörben nincs felismert réteg"
        )]
    };
    let graph = ctx.graph();
    let dir = |rel: &str| -> String { rel.rsplit_once('/').map_or(".", |(dir, _)| dir).to_owned() };
    let flat = ctx
        .project
        .rels
        .iter()
        .map(|rel| dir(rel))
        .collect::<HashSet<_>>()
        .len()
        <= 1;
    let key = |id: NodeId| -> String {
        let rel = ctx.rel(id);
        if flat { rel.to_owned() } else { dir(rel) }
    };
    let mut modules = Modules::default();
    let mut edges: HashSet<(usize, usize)> = HashSet::new();
    for id in graph.ids() {
        if !real(graph, id) {
            continue;
        }
        let from = modules.intern(&key(id));
        if !ctx.in_scope(id) {
            continue;
        }
        modules.counts[from] += 1;
        for edge in graph.callees(id) {
            if edge.certainty != Certainty::Certain || !real(graph, edge.to) {
                continue;
            }
            let to = modules.intern(&key(edge.to));
            if to != from {
                edges.insert((from, to));
            }
        }
    }
    let n = modules.names.len();
    if edges.is_empty() || modules.counts.iter().all(|&count| count == 0) {
        return none();
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in &edges {
        adj[a].push(b);
    }
    // a körök egy csomóponttá olvadnak: a csoport azonosítója a legkisebb tagja
    let mut group: Vec<usize> = (0..n).collect();
    for component in scc::components(&adj) {
        let rep = component[0];
        for &member in &component {
            group[member] = rep;
        }
    }
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indegree = vec![0usize; n];
    let condensed: HashSet<(usize, usize)> = edges
        .iter()
        .map(|&(a, b)| (group[a], group[b]))
        .filter(|(a, b)| a != b)
        .collect();
    for &(a, b) in &condensed {
        out[a].push(b);
        indegree[b] += 1;
    }
    // szint = a leghosszabb út a hívottság nélküli csoportoktól (Kahn)
    let mut level = vec![0usize; n];
    let mut queue: Vec<usize> = (0..n)
        .filter(|&m| group[m] == m && indegree[m] == 0)
        .collect();
    while let Some(u) = queue.pop() {
        for &v in &out[u] {
            level[v] = level[v].max(level[u] + 1);
            indegree[v] -= 1;
            if indegree[v] == 0 {
                queue.push(v);
            }
        }
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (module, &g) in group.iter().enumerate().take(n) {
        members.entry(g).or_default().push(module);
    }
    // szint → (metódusszám, címke) a hatókörbeli csoportokra
    let mut levels: BTreeMap<usize, Vec<(usize, String)>> = BTreeMap::new();
    for (rep, parts) in &members {
        let count: usize = parts.iter().map(|&m| modules.counts[m]).sum();
        if count == 0 {
            continue;
        }
        let names: Vec<&str> = parts
            .iter()
            .filter(|&&m| modules.counts[m] > 0)
            .map(|&m| modules.names[m].as_str())
            .collect();
        let label = if parts.len() > 1 {
            crate::tfl!(lang, "{} (cycle)", "{} (kör)", names.join(" ↔ "))
        } else {
            names.join("")
        };
        levels.entry(level[*rep]).or_default().push((count, label));
    }
    let total = levels.len();
    let shown = if ctx.full { total } else { MAX_LAYERS };
    let mut lines = vec![crate::tfl!(
        lang,
        "layers by dependency ({}; none named recognized — derived from calls between directories, L0 = called by none, cycles merged):",
        "rétegek függőség szerint ({}; nevesített réteg nincs — a könyvtárak közti hívásokból, L0 = senki sem hívja, a körök összevonva):",
        total
    )];
    for (at, (_, mut items)) in levels.into_iter().enumerate().take(shown) {
        items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let count: usize = items.iter().map(|item| item.0).sum();
        let mut names: Vec<String> = items
            .iter()
            .take(MAX_NAMES)
            .map(|item| item.1.clone())
            .collect();
        if items.len() > MAX_NAMES {
            names.push(format!("+{}", items.len() - MAX_NAMES));
        }
        lines.push(format!(
            "  L{at}  {}  {}",
            names.join(", "),
            if count == 1 {
                crate::tfl!(lang, "1 method", "1 metódus")
            } else {
                crate::tfl!(lang, "{} methods", "{} metódus", count)
            }
        ));
    }
    if total > shown {
        lines.push(crate::tfl!(
            lang,
            "  +{} more (--full)",
            "  +{} további (--full)",
            total - shown
        ));
    }
    lines
}
