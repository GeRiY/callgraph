//! Elérhetőség a belépési pontokból: a hívásgráf egészén, előre-irányban, a gyökerektől (route-akció, parancs, job,
//! listener, életciklus- és varázs-metódus, keretrendszer által hívott / dinamikusan hívott metódus, fájl szintű kód,
//! nem PHP-kód) bejárva. A biztos (`Certain`) és közvetett (`Via`) élek az elérhetőséget, a találgatott (`Guess`) élek
//! csak a `?`-es elérhetőséget adják; a tesztekből induló bejárás a „csak tesztből” elérhetőket.
//!
//! A „halott ág”: az el nem ért metódusok egymást hívó csoportja (a biztos élek szerinti, irányítatlan összefüggő
//! komponens, legalább két taggal).

use std::collections::{HashMap, HashSet};

use super::rules::is_php_source;
use crate::algo::entry::{EntryKind, entry_kinds};
use crate::algo::graph::{CallGraph, Certainty, FLAG_ABSTRACT, FLAG_SYNTHETIC, FLAG_TEST, NodeId};
use crate::locate::rank::is_test_path;

/// A csomópont szerepe a bejárásban.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Belépési pont (vagy nem megítélhető kód: nem PHP, fájl szintű, konténer nélküli függvény).
    Root,
    /// Teszt-kód: a „csak tesztből” bejárás gyökere.
    Test,
    /// Megítélendő PHP-metódus.
    Method,
    /// Áthaladó csomópont (absztrakt metódus, `Leaf`): nem gyökér, nem jelentett.
    Pass,
}

/// Egy megítélendő metódus elérhetősége.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    /// Biztos élekkel elérhető egy belépési pontból (vagy maga belépési pont / nem megítélendő).
    Live,
    /// Csak tesztből érhető el.
    Tests,
    /// Csak `?` (találgatott) éleken át érhető el.
    Maybe,
    /// Sehonnan nem érhető el.
    Dead,
}

pub(super) struct Reach {
    kinds: Vec<Kind>,
    sure: Vec<bool>,
    any: Vec<bool>,
    tested: Vec<bool>,
    /// A PHP-belépési pontok száma (a fejsorhoz).
    pub entries: usize,
}

/// A csomópont szerepe; `known`: a fájl a projekt fájl-gráfjai között van.
fn kind(graph: &CallGraph, known: &HashMap<&str, usize>, id: NodeId) -> Kind {
    let info = graph.node(id);
    if info.is_leaf() {
        return Kind::Pass;
    }
    let path = graph.file(info.file);
    if info.has(FLAG_TEST) || is_test_path(path) {
        return Kind::Test;
    }
    if !is_php_source(path)
        || info.container.is_none()
        || info.has(FLAG_SYNTHETIC)
        || !known.contains_key(path)
    {
        return Kind::Root;
    }
    if info.has(FLAG_ABSTRACT) {
        return Kind::Pass;
    }
    if entry_kinds(graph, id)
        .iter()
        .any(|kind| *kind != EntryKind::Test)
    {
        return Kind::Root;
    }
    Kind::Method
}

/// Bejárás a `starts`-ból; `sure_only`: a `Guess` élek nélkül. A `seen` jelöli az elért csomópontokat.
fn walk(graph: &CallGraph, starts: &[NodeId], sure_only: bool, seen: &mut [bool]) {
    let mut stack: Vec<NodeId> = Vec::new();
    for &start in starts {
        if !seen[start.0 as usize] {
            seen[start.0 as usize] = true;
            stack.push(start);
        }
    }
    while let Some(node) = stack.pop() {
        for edge in graph.callees(node) {
            if sure_only && edge.certainty == Certainty::Guess {
                continue;
            }
            let at = edge.to.0 as usize;
            if !seen[at] {
                seen[at] = true;
                stack.push(edge.to);
            }
        }
    }
}

impl Reach {
    /// Az első kör: a név / bekötés szerint felismert belépési pontokból biztos élekkel elérhetők.
    pub(super) fn new(graph: &CallGraph, known: &HashMap<&str, usize>) -> Self {
        let kinds: Vec<Kind> = graph.ids().map(|id| kind(graph, known, id)).collect();
        let mut reach = Self {
            sure: vec![false; kinds.len()],
            any: Vec::new(),
            tested: Vec::new(),
            entries: 0,
            kinds,
        };
        let roots = reach.of(Kind::Root);
        walk(graph, &roots, true, &mut reach.sure);
        reach.entries = roots
            .iter()
            .filter(|&&id| is_php_source(graph.node_file(id)))
            .count();
        reach
    }

    fn of(&self, wanted: Kind) -> Vec<NodeId> {
        (0..self.kinds.len() as u32)
            .map(NodeId)
            .filter(|id| self.kinds[id.0 as usize] == wanted)
            .collect()
    }

    /// Az első körben el nem ért, megítélendő PHP-metódusok (a drágább vizsgálat — string, sablon, felülírás — ezekre
    /// fut).
    pub(super) fn open(&self) -> Vec<NodeId> {
        self.of(Kind::Method)
            .into_iter()
            .filter(|id| !self.sure[id.0 as usize])
            .collect()
    }

    /// A második kör: a vizsgálat szerint keretrendszer által / dinamikusan hívott metódusok (`extra`) is gyökerek;
    /// a biztos, a `?`-es és a tesztekből induló bejárás.
    pub(super) fn finish(&mut self, graph: &CallGraph, extra: &[NodeId]) {
        for &id in extra {
            self.kinds[id.0 as usize] = Kind::Root;
        }
        self.entries += extra.len();
        let roots = self.of(Kind::Root);
        let len = self.kinds.len();
        self.sure = vec![false; len];
        walk(graph, &roots, true, &mut self.sure);
        self.any = vec![false; len];
        walk(graph, &roots, false, &mut self.any);
        self.tested = vec![false; len];
        walk(graph, &self.of(Kind::Test), true, &mut self.tested);
    }

    /// A csomópont elérhetősége (a `finish` után); nem megítélendő csomópontnál `Live`.
    pub(super) fn state(&self, id: NodeId) -> State {
        let at = id.0 as usize;
        if self.kinds[at] != Kind::Method || self.sure[at] {
            State::Live
        } else if self.tested.get(at).copied().unwrap_or(false) {
            State::Tests
        } else if self.any.get(at).copied().unwrap_or(false) {
            State::Maybe
        } else {
            State::Dead
        }
    }

    /// Az első `?` (találgatott) hívás helye, amely egy `?`-esen elért hívóból a csomópontba vezet.
    pub(super) fn guess_site(&self, graph: &CallGraph, id: NodeId) -> Option<(u32, u32)> {
        graph
            .callers(id)
            .find(|(caller, edge)| {
                edge.certainty == Certainty::Guess
                    && self.any.get(caller.0 as usize).copied().unwrap_or(false)
            })
            .map(|(_, edge)| edge.call_site)
    }
}

fn sure_edge(certainty: Certainty) -> bool {
    certainty != Certainty::Guess
}

/// A tagok biztos élek szerinti, irányítatlan összefüggő komponensei (a tagok sorrendjében, determinisztikusan).
pub(super) fn components(graph: &CallGraph, members: &[NodeId]) -> Vec<Vec<NodeId>> {
    let set: HashSet<NodeId> = members.iter().copied().collect();
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut groups = Vec::new();
    for &start in members {
        if !seen.insert(start) {
            continue;
        }
        let mut group = vec![start];
        let mut stack = vec![start];
        while let Some(node) = stack.pop() {
            let forward = graph
                .callees(node)
                .iter()
                .filter(|edge| sure_edge(edge.certainty))
                .map(|edge| edge.to);
            let backward = graph
                .callers(node)
                .filter(|(_, edge)| sure_edge(edge.certainty))
                .map(|(caller, _)| caller);
            let next: Vec<NodeId> = forward.chain(backward).collect();
            for other in next {
                if set.contains(&other) && seen.insert(other) {
                    group.push(other);
                    stack.push(other);
                }
            }
        }
        groups.push(group);
    }
    groups
}

/// A csoport tagjai kiírási sorrendben: (tag, az előtte kiírt tag hívja-e). A csoporton belül hívó nélküli tagoktól
/// (fájl és sor szerint) mélységi bejárással; kör esetén a legelső helyű tagtól.
pub(super) fn chain(graph: &CallGraph, group: &[NodeId]) -> Vec<(NodeId, bool)> {
    let set: HashSet<NodeId> = group.iter().copied().collect();
    let key = |id: &NodeId| {
        let info = graph.node(*id);
        (graph.file(info.file).to_owned(), info.line)
    };
    let calls = |from: NodeId, to: NodeId| {
        graph
            .callees(from)
            .iter()
            .any(|edge| edge.to == to && sure_edge(edge.certainty))
    };
    let mut sorted = group.to_vec();
    sorted.sort_by_key(key);
    let mut starts: Vec<NodeId> = sorted
        .iter()
        .copied()
        .filter(|&id| {
            !graph.callers(id).any(|(caller, edge)| {
                caller != id && set.contains(&caller) && sure_edge(edge.certainty)
            })
        })
        .collect();
    starts.extend(sorted.iter().copied());
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut out: Vec<(NodeId, bool)> = Vec::new();
    for start in starts {
        let mut stack = vec![start];
        while let Some(node) = stack.pop() {
            if !seen.insert(node) {
                continue;
            }
            let linked = out.last().is_some_and(|&(prev, _)| calls(prev, node));
            out.push((node, linked));
            let next: Vec<NodeId> = graph
                .callees(node)
                .iter()
                .filter(|edge| {
                    sure_edge(edge.certainty) && set.contains(&edge.to) && !seen.contains(&edge.to)
                })
                .map(|edge| edge.to)
                .collect();
            stack.extend(next.into_iter().rev());
        }
    }
    out
}

/// A helyek (`út`, sor) fájlonként összevonva, a közös mappa kiemelésével: `app/Reporting/RegionReport.php:10,28`,
/// `app/Flow/{A.php:20, B.php:14}`; közös mappa nélkül vesszővel felsorolva.
pub(super) fn places(sites: &[(String, u32)]) -> String {
    let mut files: Vec<(&str, Vec<u32>)> = Vec::new();
    for (rel, line) in sites {
        match files.iter_mut().find(|(file, _)| *file == rel.as_str()) {
            Some((_, lines)) => lines.push(*line),
            None => files.push((rel.as_str(), vec![*line])),
        }
    }
    let joined = |file: &str, lines: &[u32]| {
        let lines: Vec<String> = lines.iter().map(u32::to_string).collect();
        format!("{file}:{}", lines.join(","))
    };
    if files.len() == 1 {
        return joined(files[0].0, &files[0].1);
    }
    let dirs: Vec<Vec<&str>> = files
        .iter()
        .map(|(file, _)| {
            let mut parts: Vec<&str> = file.split('/').collect();
            parts.pop();
            parts
        })
        .collect();
    let shortest = dirs.iter().map(Vec::len).min().unwrap_or(0);
    let common = (0..shortest)
        .take_while(|&i| dirs.iter().all(|dir| dir[i] == dirs[0][i]))
        .count();
    if common == 0 {
        let all: Vec<String> = files
            .iter()
            .map(|(file, lines)| joined(file, lines))
            .collect();
        return all.join(", ");
    }
    let prefix = dirs[0][..common].join("/");
    let rest: Vec<String> = files
        .iter()
        .map(|(file, lines)| joined(&file[prefix.len() + 1..], lines))
        .collect();
    format!("{prefix}/{{{}}}", rest.join(", "))
}
