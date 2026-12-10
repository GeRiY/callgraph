//! A `trace --budget` jelölt-sorai: a cél hívói, hívottai (mélység 1–2), a keretrendszer-kötések és a tesztek.
//! Minden sor rangja a sor csomópontjának a célból indított személyre szabott PageRankja (`near`: mindkét irányú
//! élekkel, `centrality::personalized`) — a több úton is elérhető, szorosabban kötött sor előbbre kerül; azonos
//! rangnál a régi pontszám dönt: `fontosság / (1 + mélység)^1.5`, ahol a fontosság a PageRank (0.6), a belépési
//! pont (0.2) és a biztos él (0.2) súlyozott összege.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::text::{Lines, Owner, clip, owner_kind, signature};
use crate::algo::centrality;
use crate::algo::effects::def_label;
use crate::algo::graph::FIRST_WIRE;
use crate::algo::{CallGraph, Certainty, Edge, FLAG_SYNTHETIC, FLAG_TEST, NodeId, entry_kinds};

/// A kimenet szakaszai, a kiírás sorrendjében.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Section {
    Callers,
    Callees,
    Wiring,
    Tests,
}

/// Egy jelölt sor.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub section: Section,
    pub depth: u8,
    /// A csomópont személyre szabott PageRankja a célból (a sorrend elsődleges kulcsa).
    pub near: f64,
    /// A régi heurisztikus pontszám (holtversenyben dönt).
    pub score: f64,
    pub text: String,
}

impl Item {
    /// A rangsor: előbb a nagyobb `near`, azonosnál a nagyobb `score`.
    pub(super) fn rank(&self, other: &Self) -> Ordering {
        other
            .near
            .total_cmp(&self.near)
            .then(other.score.total_cmp(&self.score))
    }
}

/// A másodrendű (mélység 2) jelöltek száma szülőnként és összesen.
const PER_PARENT: usize = 3;
const MAX_SECOND: usize = 30;
/// Egy sor legfeljebb ennyi karakter (a hívási hely kódja).
const CODE_WIDTH: usize = 90;

pub(super) struct Env<'a> {
    pub graph: &'a CallGraph,
    pub rel: &'a dyn Fn(&str) -> String,
    pub lines: &'a Lines<'a>,
    ranks: HashMap<NodeId, u32>,
    /// A célból indított személyre szabott PageRank.
    near: HashMap<NodeId, f64>,
}

/// Bekötés-él-e (event → figyelő, observer, job, értesítés, route → akció).
fn is_wire(edge: &Edge) -> bool {
    edge.category
        .checked_sub(FIRST_WIRE)
        .is_some_and(|kind| kind < 5)
}

impl<'a> Env<'a> {
    pub(super) fn new(
        graph: &'a CallGraph,
        rel: &'a dyn Fn(&str) -> String,
        lines: &'a Lines<'a>,
        target: NodeId,
    ) -> Self {
        let ranks = centrality::rank(graph)
            .into_iter()
            .map(|ranked| (ranked.node, ranked.score))
            .collect();
        let near = centrality::personalized(graph, &[target]);
        Self {
            graph,
            rel,
            lines,
            ranks,
            near,
        }
    }

    /// A csomópont közelsége a célhoz (személyre szabott PageRank; el nem ért csomópontnál 0).
    fn near(&self, node: NodeId) -> f64 {
        self.near.get(&node).copied().unwrap_or(0.0)
    }

    /// A csomópont fontossága 0–1: PageRank 0.6, belépési pont 0.2, biztos él 0.2.
    fn importance(&self, node: NodeId, certain: bool) -> f64 {
        let rank = f64::from(self.ranks.get(&node).copied().unwrap_or(0)) / 1000.0;
        let entry = !entry_kinds(self.graph, node).is_empty();
        0.6 * rank + if entry { 0.2 } else { 0.0 } + if certain { 0.2 } else { 0.0 }
    }

    fn score(&self, node: NodeId, certain: bool, depth: u8) -> f64 {
        self.importance(node, certain) / (1.0 + f64::from(depth)).powf(1.5)
    }

    /// `út:sor` a (fájl sorszáma, sor) párból.
    fn place(&self, site: (u32, u32)) -> String {
        format!("{}:{}", (self.rel)(self.graph.file(site.0)), site.1)
    }

    /// A hívási hely kódsora.
    fn code(&self, site: (u32, u32)) -> String {
        clip(
            &self.lines.line(self.graph.file(site.0), site.1),
            CODE_WIDTH,
        )
    }

    /// A csomópont címkéje; a szintetikus (fájl-szintű) hívó a fájl útja.
    fn label(&self, node: NodeId) -> String {
        let info = self.graph.node(node);
        if info.has(FLAG_SYNTHETIC) {
            (self.rel)(self.graph.node_file(node))
        } else {
            def_label(self.graph, node)
        }
    }

    fn is_test(&self, node: NodeId) -> bool {
        let info = self.graph.node(node);
        info.has(FLAG_TEST)
            || (!info.is_leaf() && crate::locate::rank::is_test_path(self.graph.file(info.file)))
    }

    /// A definíció aláírás-sora: `Osztály::név(params): ret  út:sor`.
    pub(super) fn definition(&self, node: NodeId) -> String {
        let info = self.graph.node(node);
        let declaration = self.lines.line(self.graph.node_file(node), info.line);
        let sig = signature(&info.name, &declaration);
        let head = if sig.is_empty() {
            self.label(node)
        } else if sig.starts_with(&*info.name) {
            match &info.container {
                Some(container) => format!("{container}::{sig}"),
                None => sig,
            }
        } else {
            format!("{}  {}", self.label(node), sig)
        };
        format!(
            "{}  {}:{}",
            clip(&head, 120),
            (self.rel)(self.graph.node_file(node)),
            info.line
        )
    }

    /// A metódust tartalmazó típus fajtája (interfész, trait, absztrakt osztály) a forrás deklarációs sorából;
    /// konténer nélküli függvénynél és olvashatatlan forrásnál `Other`.
    fn owner(&self, node: NodeId) -> Owner {
        let info = self.graph.node(node);
        let Some(container) = info.container.as_deref() else {
            return Owner::Other;
        };
        // a névteres / generikus konténernévből a rövid név (`App\X`, `X<T>` → `X`)
        let short = container
            .rsplit(['\\', ':', '.'])
            .next()
            .unwrap_or(container);
        let short = short.split('<').next().unwrap_or(short).trim();
        let above = self.lines.range(self.graph.node_file(node), 1, info.line);
        owner_kind(&above, short)
    }

    /// A hívó sor: `út:sor  Hívó::név  kód`; a fájl-szintű (szintetikus) hívónál a név maga a fájl útja volna, ezért
    /// ott csak `út:sor  kód`.
    fn caller_line(&self, caller: NodeId, edge: &Edge) -> String {
        let code = self.code(edge.call_site);
        let place = self.place(edge.call_site);
        let head = if self.graph.node(caller).has(FLAG_SYNTHETIC) {
            place
        } else {
            format!("{place}  {}", self.label(caller))
        };
        if code.is_empty() {
            head
        } else {
            format!("{head}  {code}")
        }
    }
}

/// A bejövő (hívó) élek: csak a biztos és közvetett, önhívás nélkül.
fn real_callers(graph: &CallGraph, node: NodeId) -> impl Iterator<Item = (NodeId, &Edge)> {
    graph.callers(node).filter(move |(caller, edge)| {
        *caller != node && matches!(edge.certainty, Certainty::Certain | Certainty::Via)
    })
}

/// A kimenő (hívott) élek: csak a biztos és közvetett, projektbeli (nem `Leaf`, nem szintetikus) célra.
fn real_callees(graph: &CallGraph, node: NodeId) -> impl Iterator<Item = &Edge> {
    graph.callees(node).iter().filter(move |edge| {
        let target = graph.node(edge.to);
        edge.to != node
            && matches!(edge.certainty, Certainty::Certain | Certainty::Via)
            && !target.is_leaf()
            && !target.has(FLAG_SYNTHETIC)
    })
}

/// A kimenő bekötés-élek (event → figyelő, job …): a biztos (`Via`) mellett a találgatott (`Guess`: csak a
/// `handle(Event $e)` típus-jelzés köti, regisztráció nélkül) is — az utóbbi sora `?`-t kap.
fn wire_callees(graph: &CallGraph, node: NodeId) -> impl Iterator<Item = &Edge> {
    graph.callees(node).iter().filter(move |edge| {
        let target = graph.node(edge.to);
        edge.to != node
            && is_wire(edge)
            && matches!(edge.certainty, Certainty::Via | Certainty::Guess)
            && !target.is_leaf()
            && !target.has(FLAG_SYNTHETIC)
    })
}

/// Az összes jelölt sor a célhoz.
pub(super) fn collect(env: &Env<'_>, target: NodeId) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |items: &mut Vec<Item>, item: Item| {
        if seen.insert(format!("{:?}{}", item.section, item.text)) {
            items.push(item);
        }
    };
    let graph = env.graph;
    // hívók (1. mélység) és tesztek
    let mut first_callers: Vec<NodeId> = Vec::new();
    for (caller, edge) in real_callers(graph, target) {
        let certain = edge.certainty == Certainty::Certain;
        if env.is_test(caller) {
            push(
                &mut items,
                Item {
                    section: Section::Tests,
                    depth: 1,
                    near: env.near(caller),
                    score: env.score(caller, certain, 1),
                    text: env.caller_line(caller, edge),
                },
            );
            continue;
        }
        if !first_callers.contains(&caller) {
            first_callers.push(caller);
        }
        push(
            &mut items,
            Item {
                section: Section::Callers,
                depth: 1,
                near: env.near(caller),
                score: env.score(caller, certain, 1),
                text: env.caller_line(caller, edge),
            },
        );
    }
    // hívók (2. mélység)
    let mut second = 0;
    for &parent in &first_callers {
        let mut found: Vec<Item> = real_callers(graph, parent)
            .filter(|(caller, _)| {
                *caller != target && !first_callers.contains(caller) && !env.is_test(*caller)
            })
            .map(|(caller, edge)| Item {
                section: Section::Callers,
                depth: 2,
                near: env.near(caller),
                score: env.score(caller, edge.certainty == Certainty::Certain, 2),
                text: format!("  {}", env.caller_line(caller, edge)),
            })
            .collect();
        found.sort_by(Item::rank);
        for item in found.into_iter().take(PER_PARENT) {
            if second >= MAX_SECOND {
                break;
            }
            second += 1;
            push(&mut items, item);
        }
    }
    // hívottak és bekötések (1. mélység)
    let mut first_callees: Vec<NodeId> = Vec::new();
    for edge in real_callees(graph, target) {
        let certain = edge.certainty == Certainty::Certain;
        if is_wire(edge) {
            continue;
        }
        if first_callees.contains(&edge.to) {
            continue;
        }
        first_callees.push(edge.to);
        push(
            &mut items,
            Item {
                section: Section::Callees,
                depth: 1,
                near: env.near(edge.to),
                score: env.score(edge.to, certain, 1),
                text: callee_text(env, edge, false),
            },
        );
    }
    // bekötések (1. mélység), és alattuk még egy lépés: a figyelő által indított job / event célja
    let mut wired: HashSet<NodeId> = HashSet::new();
    for edge in wire_callees(graph, target) {
        push(&mut items, wiring_item(env, target, edge, 1, false));
        if !wired.insert(edge.to) {
            continue;
        }
        let unsure = edge.certainty == Certainty::Guess;
        for next in wire_callees(graph, edge.to)
            .filter(|next| next.to != target)
            .take(PER_PARENT)
        {
            push(&mut items, wiring_hop(env, next, unsure));
        }
    }
    // hívottak és bekötések (2. mélység)
    let mut second = 0;
    for &parent in &first_callees {
        let mut found: Vec<Item> = Vec::new();
        let mut taken: HashSet<NodeId> = HashSet::new();
        for edge in real_callees(graph, parent) {
            if edge.to == target || first_callees.contains(&edge.to) {
                continue;
            }
            if is_wire(edge) {
                continue;
            }
            if taken.insert(edge.to) {
                found.push(Item {
                    section: Section::Callees,
                    depth: 2,
                    near: env.near(edge.to),
                    score: env.score(edge.to, edge.certainty == Certainty::Certain, 2),
                    text: callee_text(env, edge, true),
                });
            }
        }
        found.extend(
            wire_callees(graph, parent)
                .filter(|edge| edge.to != target)
                .map(|edge| wiring_item(env, parent, edge, 2, true)),
        );
        found.sort_by(Item::rank);
        for item in found.into_iter().take(PER_PARENT) {
            if second >= MAX_SECOND {
                break;
            }
            second += 1;
            push(&mut items, item);
        }
    }
    items
}

/// A hívott definíció sora a típusa szerinti jelöléssel: interfész metódusa `(interface)`, trait metódusa `(trait)`,
/// más absztrakt (törzs nélküli) metódus `(abstract)`, az interfész- / szülő-híváson át elért megvalósítás `(impl)`.
fn callee_text(env: &Env<'_>, edge: &Edge, nested: bool) -> String {
    let mut text = env.definition(edge.to);
    let is_abstract = env
        .graph
        .node(edge.to)
        .has(crate::algo::graph::FLAG_ABSTRACT);
    let mark = match env.owner(edge.to) {
        Owner::Interface => " (interface)",
        Owner::Trait => " (trait)",
        Owner::Abstract | Owner::Other if is_abstract => " (abstract)",
        _ if edge.certainty == Certainty::Via => " (impl)",
        _ => "",
    };
    text.push_str(mark);
    if nested { format!("  {text}") } else { text }
}

/// A bekötés-sor: `út:sor  kód  -> Figyelő::handle  fájl:sor`; a kifejezett regisztráció helyével, ha ismert.
fn wiring_item(env: &Env<'_>, from: NodeId, edge: &Edge, depth: u8, nested: bool) -> Item {
    let mut text = format!(
        "{}  {}  -> {}",
        env.place(edge.call_site),
        env.code(edge.call_site),
        env.definition(edge.to)
    );
    if let Some(registered) = env
        .graph
        .wire_note(from, edge)
        .and_then(|note| note.registered)
    {
        text.push_str(&format!(" (reg {})", env.place(registered)));
    }
    // regisztráció nélküli, csak típus-jelzésből felismert figyelő: bizonytalan (mint az `--effects` sorában)
    let certain = edge.certainty != Certainty::Guess;
    if !certain {
        text.push_str(" ?");
    }
    if nested {
        text.insert_str(0, "  ");
    }
    Item {
        section: Section::Wiring,
        depth,
        near: env.near(edge.to),
        score: env.score(edge.to, certain, depth),
        text,
    }
}

/// A bekötött figyelő alatti következő lépés (a figyelő jobot / eventet indít): `  út:sor  → Job::handle  út:sor`;
/// kód és aláírás nélkül (a sor a figyelő fájljával mutat a szülőjére). Bizonytalan szülő alatt ez is `?`.
fn wiring_hop(env: &Env<'_>, edge: &Edge, unsure: bool) -> Item {
    let to = env.graph.node(edge.to);
    let certain = !unsure && edge.certainty != Certainty::Guess;
    let mut text = format!(
        "  {}  → {}  {}:{}",
        env.place(edge.call_site),
        env.label(edge.to),
        (env.rel)(env.graph.node_file(edge.to)),
        to.line
    );
    if !certain {
        text.push_str(" ?");
    }
    Item {
        section: Section::Wiring,
        depth: 2,
        near: env.near(edge.to),
        score: env.score(edge.to, certain, 2),
        text,
    }
}

/// A cél törzsének sorai (a deklarációtól a végéig) a fájlbeli sorszámukkal, behúzás nélkül, az üres sorok nélkül.
pub(super) fn body(env: &Env<'_>, target: NodeId) -> Vec<String> {
    let info = env.graph.node(target);
    let lines = env
        .lines
        .range(env.graph.node_file(target), info.line, info.end_line);
    super::text::numbered(&lines, info.line)
}
