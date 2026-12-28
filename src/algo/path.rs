//! `trace <A> --to <B>`: hívás-út két pont között. A hívásgráfon (`CallGraph`) hátrafelé szélességi bejárás a cél
//! metódus(ok)ból (`dist`: hány hívásnyira van a célhoz), majd mélységi keresés az `A`-ból, amely csak a
//! `dist`-tel még beférő éleken megy: a legrövidebb és (legfeljebb eggyel hosszabb) közel-legrövidebb egyszerű
//! utak, legfeljebb `MAX_PATHS` különböző. Előbb csak biztos (`Certain` + `Via`) élekkel; ha úgy nincs út, a
//! név szerinti találgatással (`Guess`) is, és az ilyen ugrás `?`-es. Ha így sincs út, a „határ”: a bejárás
//! legmélyebb csomópontjai közül a célhoz legközelebbiek.
//!
//! Az út végén egy `⇒` sor mondja meg, mit csinál a cél: a közvetlen mellékhatásait (`⇒ mail Mail::to
//! OrderConfirmationMail :13`). Ha a `--to` egy hatás-fajta (`http`, `mail`, `db write`), a célok a fajta hatásait
//! hordozó metódusok ([`render_kind`]): metódusonként a legrövidebb út, az utolsó lépés helye maga a hatás hívási
//! helye; legfeljebb `MAX_PATHS` út.
//!
//! A végén a kötelező pontok (`must pass: OrderService::place :12`, [`super::dominators`]): amin minden út átmegy a
//! célig (fajtánál a fajta minden elért helyéig) — a javítás, ellenőrzés, naplózás helye. Ha az egyetlen
//! mutatott út minden lépése kötelező, a rövid `must pass: every step` áll (1 ugrásnál semmi).

use std::collections::{HashMap, HashSet, VecDeque};

use super::dominators::{self, Must};
use super::effects::{self, Effect, Entry, def_label, event_label};
use super::graph::{CallGraph, Certainty, Edge, FIRST_WIRE, FLAG_TEST, NodeId};
use crate::i18n::Lang;

/// Az alapértelmezett és a legnagyobb hívásmélység (ugrás).
pub(crate) const DEFAULT_DEPTH: usize = 6;
pub(crate) const MAX_DEPTH: usize = 8;
/// A bejárt csomópontok felső határa (a végtelen szétágazás ellen).
const NODE_CAP: usize = 5000;
/// Legfeljebb ennyi különböző utat mutat.
const MAX_PATHS: usize = 3;
/// A mélységi keresés összes lépés-kerete, és a begyűjtött jelöltek határa a rendezés előtt.
const DFS_BUDGET: usize = 50_000;
const MAX_CANDIDATES: usize = 24;
/// A határ legfeljebb ennyi csomópontja.
const MAX_FRONTIER: usize = 3;
/// A bekötés-kategóriák sorszáma a `FIRST_WIRE` után: event 0, observer 1, job 2, notification 3, route 4.
const WIRE_ROUTE: u8 = 4;
const WIRE_KINDS: u8 = 5;

/// Egy megtalált út: `nodes.len() == edges.len() + 1`, az `edges[i]` a `nodes[i]` → `nodes[i + 1]` hívás.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Found {
    pub nodes: Vec<NodeId>,
    pub edges: Vec<Edge>,
}

impl Found {
    /// Az ugrások száma.
    pub(crate) fn hops(&self) -> usize {
        self.edges.len()
    }

    /// A név szerinti (`Guess`) ugrások száma.
    pub(crate) fn guesses(&self) -> usize {
        self.edges
            .iter()
            .filter(|e| e.certainty == Certainty::Guess)
            .count()
    }
}

#[derive(Debug)]
pub(crate) enum Outcome {
    /// Legalább egy út; a `guess` igaz, ha csak a találgatással együtt lett út. A `must` a kötelező pontok (minden
    /// úton ott állnak; a kezdők és a célok nélkül), ha számolva lett ([`find_with_must`]).
    Paths {
        paths: Vec<Found>,
        guess: bool,
        must: Option<Vec<Must>>,
    },
    /// Nincs út: a határ csomópontjai, és hogy a csomópont-határ miatt állt-e meg a bejárás.
    Missing { frontier: Vec<NodeId>, capped: bool },
}

/// Követhető-e a hívás-él: definícióra mutat, nem útvonal-bekötés, és (biztos módban) nem találgatás.
pub(super) fn follow(graph: &CallGraph, edge: &Edge, guess: bool) -> bool {
    !graph.node(edge.to).is_leaf()
        && edge.category != FIRST_WIRE + WIRE_ROUTE
        && (guess || edge.certainty != Certainty::Guess)
}

/// A célokból hátrafelé: minden csomópont legkisebb hívás-távolsága a célhoz (legfeljebb `depth`). Teszt-metódus
/// közbülső csomópont nem lehet (kivéve a kezdők). A második érték: a csomópont-határ miatt állt-e meg.
fn distances_to(
    graph: &CallGraph,
    starts: &HashSet<NodeId>,
    targets: &[NodeId],
    depth: usize,
    guess: bool,
) -> (HashMap<NodeId, usize>, bool) {
    let mut dist: HashMap<NodeId, usize> = targets.iter().map(|&t| (t, 0)).collect();
    let mut queue: VecDeque<NodeId> = targets.iter().copied().collect();
    while let Some(node) = queue.pop_front() {
        let at = dist[&node];
        if at >= depth {
            continue;
        }
        if dist.len() > NODE_CAP {
            return (dist, true);
        }
        for (caller, edge) in graph.callers(node) {
            if !follow(graph, edge, guess)
                || dist.contains_key(&caller)
                || (graph.node(caller).has(FLAG_TEST) && !starts.contains(&caller))
            {
                continue;
            }
            dist.insert(caller, at + 1);
            queue.push_back(caller);
        }
    }
    (dist, false)
}

/// A mélységi keresés állapota.
struct Dfs<'g> {
    graph: &'g CallGraph,
    dist: &'g HashMap<NodeId, usize>,
    targets: &'g HashSet<NodeId>,
    guess: bool,
    /// A megengedett legnagyobb úthossz (ugrás).
    limit: usize,
    budget: usize,
    found: Vec<Found>,
}

impl Dfs<'_> {
    fn walk(&mut self, nodes: &mut Vec<NodeId>, edges: &mut Vec<Edge>) {
        let node = *nodes.last().expect("az út nem üres");
        if self.targets.contains(&node) {
            let path = Found {
                nodes: nodes.clone(),
                edges: edges.clone(),
            };
            if !self.found.contains(&path) {
                self.found.push(path);
            }
            return;
        }
        if edges.len() >= self.limit || self.budget == 0 || self.found.len() >= MAX_CANDIDATES {
            return;
        }
        self.budget -= 1;
        // csomópontonként a legerősebb (legbiztosabb) él; azonos erősségnél a korábbi hívási hely
        let mut best: Vec<Edge> = Vec::new();
        for edge in self.graph.callees(node) {
            if !follow(self.graph, edge, self.guess) {
                continue;
            }
            match best.iter_mut().find(|b| b.to == edge.to) {
                Some(old) if edge.certainty < old.certainty => *old = *edge,
                Some(_) => {}
                None => best.push(*edge),
            }
        }
        for edge in best {
            let Some(&rest) = self.dist.get(&edge.to) else {
                continue;
            };
            if edges.len() + 1 + rest > self.limit || nodes.contains(&edge.to) {
                continue;
            }
            nodes.push(edge.to);
            edges.push(edge);
            self.walk(nodes, edges);
            edges.pop();
            nodes.pop();
        }
    }
}

/// Utak egy módban (biztos / találgatással): a legrövidebb és az eggyel hosszabb egyszerű utak, rendezve.
fn paths_in_mode(
    graph: &CallGraph,
    starts: &[NodeId],
    targets: &[NodeId],
    depth: usize,
    guess: bool,
) -> (Vec<Found>, bool) {
    let start_set: HashSet<NodeId> = starts.iter().copied().collect();
    let (dist, capped) = distances_to(graph, &start_set, targets, depth, guess);
    let Some(shortest) = starts.iter().filter_map(|s| dist.get(s)).min().copied() else {
        return (Vec::new(), capped);
    };
    let target_set: HashSet<NodeId> = targets.iter().copied().collect();
    let mut dfs = Dfs {
        graph,
        dist: &dist,
        targets: &target_set,
        guess,
        limit: shortest,
        budget: DFS_BUDGET,
        found: Vec::new(),
    };
    // előbb a legrövidebbek; ha kevés, az eggyel hosszabbak is (a mélységen belül)
    for limit in shortest..=(shortest + 1).min(depth) {
        dfs.limit = limit;
        for &start in starts {
            if dist.get(&start).is_some_and(|&d| d <= limit) {
                dfs.walk(&mut vec![start], &mut Vec::new());
            }
        }
        if dfs.found.len() >= MAX_PATHS {
            break;
        }
    }
    let mut paths = dfs.found;
    // rövidebb előbb, azon belül a kevesebb találgatás; a rendezés stabil
    paths.sort_by_key(|p| (p.hops(), p.guesses()));
    paths.truncate(MAX_PATHS);
    (paths, capped)
}

/// A kezdő metódusokból a célok egyikébe vezető utak `depth` ugrásnyira (1..=`MAX_DEPTH`). A kezdők és a célok
/// nem lehetnek közösek (a hívó kezeli).
pub(crate) fn find(
    graph: &CallGraph,
    starts: &[NodeId],
    targets: &[NodeId],
    depth: usize,
) -> Outcome {
    let depth = depth.clamp(1, MAX_DEPTH);
    let mut capped = false;
    for guess in [false, true] {
        let (paths, hit_cap) = paths_in_mode(graph, starts, targets, depth, guess);
        capped |= hit_cap;
        if !paths.is_empty() {
            return Outcome::Paths {
                paths,
                guess,
                must: None,
            };
        }
    }
    let (frontier, hit_cap) = frontier(graph, starts, targets, depth);
    Outcome::Missing {
        frontier,
        capped: capped || hit_cap,
    }
}

/// Mint a [`find`], és ha van út, a kötelező pontok is: a metódusok, amelyeken a kezdőkből a célba MINDEN út
/// átmegy (mélység-határ nélkül, a kezdők és a célok nélkül), a kezdőtől a cél felé.
pub(crate) fn find_with_must(
    graph: &CallGraph,
    starts: &[NodeId],
    targets: &[NodeId],
    depth: usize,
) -> Outcome {
    let mut outcome = find(graph, starts, targets, depth);
    if let Outcome::Paths { must, .. } = &mut outcome {
        *must = dominators::must_pass(graph, starts, targets).map(|list| {
            list.into_iter()
                .filter(|m| !targets.contains(&m.node))
                .collect()
        });
    }
    outcome
}

/// A kötelező pontok sora: `must pass: OrderService::place :12 · Gateway::charge :30 ?` (a sor a definícióé, a fájl
/// az út lépései között áll; `?` = egy név szerinti találgatás megkerülheti); üresen `must pass: none`.
fn must_line(graph: &CallGraph, must: &[Must], lang: Lang) -> String {
    if must.is_empty() {
        return crate::tfl!(lang, "must pass: none", "minden úton: nincs közös metódus");
    }
    let list = must
        .iter()
        .map(|m| {
            let mark = if m.sure { "" } else { " ?" };
            format!(
                "{} :{}{mark}",
                def_label(graph, m.node),
                graph.node(m.node).line
            )
        })
        .collect::<Vec<_>>()
        .join(" · ");
    crate::tfl!(lang, "must pass: {list}", "minden úton: {list}")
}

/// A kötelező pontok sora, ha mond valamit. Egyetlen mutatott útnál (`single`: az út kezdő utáni lépései, és hogy
/// legalább hány lépésnél érdemes szólni) a pontosan az úttal egyező lista helyett a rövid `must pass: every step`
/// áll, triviális (rövid) útnál semmi.
fn must_text(
    graph: &CallGraph,
    must: &[Must],
    single: Option<(&[NodeId], usize)>,
    lang: Lang,
) -> Option<String> {
    if let Some((steps, min)) = single {
        let same = must.len() == steps.len()
            && must
                .iter()
                .zip(steps)
                .all(|(m, &node)| m.sure && m.node == node);
        if same {
            return (steps.len() >= min).then(|| {
                crate::tfl!(
                    lang,
                    "must pass: every step",
                    "minden úton: az út minden lépése"
                )
            });
        }
    }
    Some(must_line(graph, must, lang))
}

/// A két fájl-út közös, egymás utáni elemeinek száma (a célhoz közelebbi fájl nagyobb).
fn closeness(a: &str, b: &str) -> usize {
    a.split('/')
        .zip(b.split('/'))
        .take_while(|(x, y)| x == y)
        .count()
}

/// A határ: az előre-bejárás (találgatással együtt) legmélyebb csomópontjai közül a célhoz fájl-úton legközelebbi
/// legfeljebb `MAX_FRONTIER`; kevés legmélyebb esetén a feljebbi rétegekből egészül ki.
pub(super) fn frontier(
    graph: &CallGraph,
    starts: &[NodeId],
    targets: &[NodeId],
    depth: usize,
) -> (Vec<NodeId>, bool) {
    let mut at: HashMap<NodeId, usize> = starts.iter().map(|&s| (s, 0)).collect();
    let mut queue: VecDeque<NodeId> = starts.iter().copied().collect();
    let mut capped = false;
    while let Some(node) = queue.pop_front() {
        let d = at[&node];
        if d >= depth {
            continue;
        }
        if at.len() > NODE_CAP {
            capped = true;
            break;
        }
        for edge in graph.callees(node) {
            if follow(graph, edge, true)
                && !graph.node(edge.to).has(FLAG_TEST)
                && !at.contains_key(&edge.to)
            {
                at.insert(edge.to, d + 1);
                queue.push_back(edge.to);
            }
        }
    }
    let score = |node: NodeId| {
        targets
            .iter()
            .map(|&t| closeness(graph.node_file(node), graph.node_file(t)))
            .max()
            .unwrap_or(0)
    };
    let mut ranked: Vec<(NodeId, usize)> = at.into_iter().collect();
    // legmélyebb réteg előbb, azon belül a célhoz közelebbi fájl; a végén a sorszám (determinisztikus)
    ranked.sort_by_key(|&(node, d)| (std::cmp::Reverse(d), std::cmp::Reverse(score(node)), node));
    let frontier = ranked
        .into_iter()
        .map(|(node, _)| node)
        .take(MAX_FRONTIER)
        .collect();
    (frontier, capped)
}

/// A hívási hely kiírása: `út:sor`.
pub(super) fn place(graph: &CallGraph, rel: &dyn Fn(&str) -> String, site: (u32, u32)) -> String {
    format!("{}:{}", rel(graph.file(site.0)), site.1)
}

/// A keretrendszer-bekötés ugrásának felirata (`event OrderPlaced →`), ha az él ilyen.
pub(super) fn wire_text(
    graph: &CallGraph,
    rel: &dyn Fn(&str) -> String,
    from: NodeId,
    edge: &Edge,
    lang: Lang,
) -> Option<String> {
    let kind = edge
        .category
        .checked_sub(FIRST_WIRE)
        .filter(|&w| w < WIRE_KINDS);
    Some(match kind {
        Some(0) => {
            let name = event_label(graph, from, edge);
            // a kifejezett regisztráció helye (`$listen`, `Event::listen`); az auto-felismert figyelőnek nincs
            let at = graph
                .wire_note(from, edge)
                .and_then(|note| note.registered)
                .map(|site| format!(" ({})", place(graph, rel, site)))
                .unwrap_or_default();
            crate::tfl!(lang, "event {name} →{at}", "esemény {name} →{at}")
        }
        Some(1) => "observer →".to_owned(),
        Some(2) => "job →".to_owned(),
        Some(3) => crate::tfl!(lang, "notification →", "értesítés →"),
        // interfész / szülő → megvalósítás
        None if edge.certainty == Certainty::Via || graph.binding_runtime(from, edge) != 0 => {
            // a szolgáltató-bekötés szűkítette az interfész-hívást: a bekötés helye a sorban
            let place = graph.binding_text(from, edge);
            let binding = match (place, graph.binding_runtime(from, edge)) {
                (Some(place), 1) => crate::tfl!(
                    lang,
                    " binding: closure {place} (chosen at runtime)",
                    " bekötés: closure {place} (futásidőben választott)"
                ),
                (Some(place), 2) => crate::tfl!(
                    lang,
                    " binding: {place} (chosen at runtime)",
                    " bekötés: {place} (futásidőben választott)"
                ),
                (Some(place), _) => crate::tfl!(lang, " via binding {place}", " bekötés: {place}"),
                (None, _) => String::new(),
            };
            crate::tfl!(lang, "implementation →{binding}", "megvalósítás →{binding}")
        }
        _ => return None,
    })
}

/// Az út lépései soronként: `n. Osztály::metódus  hívási hely`; a bekötés-ugrás (event → figyelő) külön sorban. Az
/// utolsó lépés helye a cél definíciója, vagy az `end` (a hatás hívási helye a célon belül).
fn steps(
    graph: &CallGraph,
    path: &Found,
    end: Option<(u32, u32)>,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
    lines: &mut Vec<String>,
) {
    let labels: Vec<String> = path.nodes.iter().map(|&n| def_label(graph, n)).collect();
    let width = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    for (i, &node) in path.nodes.iter().enumerate() {
        let label = &labels[i];
        let n = i + 1;
        if let Some(edge) = path.edges.get(i) {
            let mark = if edge.certainty == Certainty::Guess {
                " ?"
            } else {
                ""
            };
            let site = place(graph, rel, edge.call_site);
            lines.push(format!("{n}. {label:<width$} {site}{mark}"));
            if let Some(text) = wire_text(graph, rel, node, edge, lang) {
                lines.push(format!("   {text}"));
            }
        } else {
            let site = match end {
                Some(site) => place(graph, rel, site),
                None => format!("{}:{}", rel(graph.node_file(node)), graph.node(node).line),
            };
            lines.push(format!("{n}. {label:<width$} {site}"));
        }
    }
}

/// Az ugrások száma szövegként (`1 hop`, `3 hops`).
fn hops_text(hops: usize, lang: Lang) -> String {
    if hops == 1 {
        crate::tfl!(lang, "{hops} hop", "{hops} ugrás")
    } else {
        crate::tfl!(lang, "{hops} hops", "{hops} ugrás")
    }
}

/// A legrövidebb út a kezdőkből a hatást hordozó metódusba; a kezdő maga is lehet a hordozó (0 ugrás). A második
/// érték: csak találgatással lett-e út.
fn path_to_holder(
    graph: &CallGraph,
    starts: &[NodeId],
    holder: NodeId,
    depth: usize,
) -> Option<(Found, bool)> {
    if starts.contains(&holder) {
        let own = Found {
            nodes: vec![holder],
            edges: Vec::new(),
        };
        return Some((own, false));
    }
    match find(graph, starts, &[holder], depth) {
        Outcome::Paths {
            mut paths, guess, ..
        } => {
            paths.truncate(1);
            paths.pop().map(|path| (path, guess))
        }
        Outcome::Missing { .. } => None,
    }
}

/// `trace A --to <hatás-fajta>`: a kezdőkből elérhető, a fajtába sorolt hatások (levél-hívások) metódusonként, a
/// legrövidebb úttal a hívási helyükig; legfeljebb `MAX_PATHS` út, a többi egy `… +N` sorban. Az `a` a megadott
/// kezdő neve, ahogy a hívó írta.
pub(crate) fn render_kind(
    graph: &CallGraph,
    starts: &[NodeId],
    effect: Effect,
    a: &str,
    depth: usize,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    let depth = depth.clamp(1, MAX_DEPTH);
    let kind = effect.label();
    // a hordozó `depth` ugrásnyira lehet: a levél-hívása a hatás-bejárásban eggyel mélyebbnek számít
    let holders: Vec<(NodeId, Vec<Entry>)> = effects::holders(graph, starts, depth + 1, effect);
    let mut lines: Vec<String> = Vec::new();
    let mut shown = 0;
    // az első mutatott út csomópontjai a kezdő után (a kötelező pontok sorához)
    let mut first_rest: Vec<NodeId> = Vec::new();
    for (holder, entries) in &holders {
        if shown >= MAX_PATHS {
            break;
        }
        let Some((path, guess)) = path_to_holder(graph, starts, *holder, depth) else {
            continue;
        };
        if shown == 0 {
            first_rest = path.nodes[1..].to_vec();
        }
        shown += 1;
        let from = def_label(graph, path.nodes[0]);
        let count = hops_text(path.hops(), lang);
        let note = if guess {
            crate::tfl!(
                lang,
                "; ? = name-only guess",
                "; ? = név szerinti találgatás"
            )
        } else {
            String::new()
        };
        lines.push(format!("path {from} → {kind}  ({count}{note})"));
        steps(
            graph,
            &path,
            entries.first().map(|entry| entry.site),
            rel,
            lang,
            &mut lines,
        );
        lines.push(format!("   ⇒ {}", effects::kind_text(effect, entries)));
    }
    if shown > 0 {
        // a fajta minden elért hívási helyének közös kötelező pontjai (hol lehet mindet egy helyen őrizni); a
        // hordozó maga is lehet, ha a többit is uralja. A `… +N` sor elé: az a lista folytatása.
        let targets: Vec<NodeId> = holders.iter().map(|(holder, _)| *holder).collect();
        if let Some(must) = dominators::must_pass(graph, starts, &targets) {
            // egyetlen hordozó: az út lépései a hordozóval együtt; az 1 ugrásos út magától értetődő
            let single = (holders.len() == 1).then_some((first_rest.as_slice(), 2));
            lines.extend(must_text(graph, &must, single, lang));
        }
    }
    if shown == 0 {
        // a „nincs” csak a követett hívásokra igaz: a vendor-hívások mögé a bejárás nem lát be
        let open = effects::unfollowed_note(graph, starts, depth + 1, rel, lang)
            .map(|note| format!("; {note}"))
            .unwrap_or_default();
        lines.push(crate::tfl!(
            lang,
            "? no {kind} effect reachable from {a} within depth {depth}{open}  (trace {a} --effects)",
            "? nincs elérhető {kind} hatás innen: {a}, {depth} mélységen belül{open}  (trace {a} --effects)"
        ));
    } else if holders.len() > shown {
        let more = holders.len() - shown;
        lines.push(crate::tfl!(
            lang,
            "… +{more} more with {kind}  (trace {a} --effects)",
            "… +{more} további {kind} hely  (trace {a} --effects)"
        ));
    }
    format!("{}\n", lines.join("\n"))
}

/// A válasz szövege. A `names` a megadott két cél neve (a „nincs út” sorhoz), a `rel` a fájl útját a projekthez
/// viszonyítja.
pub(crate) fn render(
    graph: &CallGraph,
    outcome: &Outcome,
    names: (&str, &str),
    depth: usize,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    let (a, b) = names;
    let depth = depth.clamp(1, MAX_DEPTH);
    let mut lines: Vec<String> = Vec::new();
    match outcome {
        Outcome::Paths { paths, guess, must } => {
            let first = &paths[0];
            let from = def_label(graph, first.nodes[0]);
            let to = def_label(graph, first.nodes[first.nodes.len() - 1]);
            let count = hops_text(first.hops(), lang);
            let note = if *guess {
                crate::tfl!(
                    lang,
                    "; ? = name-only guess",
                    "; ? = név szerinti találgatás"
                )
            } else {
                String::new()
            };
            lines.push(format!("path {from} → {to}  ({count}{note})"));
            steps(graph, first, None, rel, lang, &mut lines);
            // mit csinál a cél: a közvetlen hatásai egy sorban
            if let Some(tail) = effects::direct_line(graph, first.nodes[first.nodes.len() - 1]) {
                lines.push(format!("   ⇒ {tail}"));
            }
            for other in &paths[1..] {
                let chain: Vec<String> = other.nodes.iter().map(|&n| def_label(graph, n)).collect();
                let mark = if other.guesses() > 0 { " ?" } else { "" };
                lines.push(format!("alt: {}{mark}", chain.join(" → ")));
            }
            // a kötelező pontok: több út esetén ez a lényeg; egy útnál rövid alak, ha az út maga
            if let Some(must) = must {
                let inner = &first.nodes[1..first.nodes.len() - 1];
                let single = (paths.len() == 1).then_some((inner, 1));
                lines.extend(must_text(graph, must, single, lang));
            }
        }
        Outcome::Missing { frontier, capped } => {
            let stop = if *capped {
                crate::tfl!(
                    lang,
                    ", stopped at {NODE_CAP} methods",
                    ", {NODE_CAP} metódusnál megállt"
                )
            } else {
                String::new()
            };
            lines.push(crate::tfl!(
                lang,
                "? no path {a} → {b} within depth {depth}{stop}",
                "? nincs út {a} → {b} között {depth} mélységen belül{stop}"
            ));
            let hint = if depth < MAX_DEPTH {
                format!("--depth {MAX_DEPTH} / callers {b}")
            } else {
                format!("callers {b}")
            };
            if frontier.is_empty() {
                lines.push(format!("({hint})"));
            } else {
                let reached: Vec<String> = frontier
                    .iter()
                    .map(|&node| {
                        format!(
                            "{} {}:{}",
                            def_label(graph, node),
                            rel(graph.node_file(node)),
                            graph.node(node).line
                        )
                    })
                    .collect();
                let reached = reached.join(" · ");
                lines.push(crate::tfl!(
                    lang,
                    "reached: {reached}  ({hint})",
                    "eddig jutott: {reached}  ({hint})"
                ));
            }
        }
    }
    format!("{}\n", lines.join("\n"))
}

#[cfg(test)]
mod tests;
