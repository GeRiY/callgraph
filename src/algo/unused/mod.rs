//! `show <mappa> --format unused [--full]`: a nem használt PHP-metódusok a hívásgráfból, legfeljebb ~20 sorban.
//!
//! Jelölt: nem teszt, nem absztrakt metódus, amelynek nincs biztos (`Certain`) vagy közvetett (`Via`) hívója nem teszt
//! kódból, és nem belépési pont. A keretrendszer által hívott metódusokat (route-akció, `__invoke`, listener `handle`,
//! levél / értesítés / form-request metódusok, relation, accessor, scope, policy, observer), az interfész- /
//! szülő-metódus megvalósításait (ha a szülő-metódust hívják), a dinamikusan hívottakat (a névvel azonos string-literál
//! ugyanabban az osztályban, `Osztály@metódus` string, Blade / Vue sablonból hívott név) nem jelenti. A csak tesztből
//! hívottak külön sorba kerülnek.
//!
//! Bizonyosság: `high` — privát / védett, vagy publikus név szerinti hívó, string és `__call` nélkül; `medium` —
//! publikus, és pontosan egy kétely (név szerinti `?` hívó, a név string-literál máshol, `__call`, közhelyes név);
//! `low` — több kétely (csak `--full`).
//!
//! Csak PHP-forrásra (a nem PHP nyelvek belépési pontjai — export, `pub fn` — túl sok álpozitívot adnának): ha a
//! hatókörben nincs PHP-forrás, a fejsor ezt mondja (nem `0 high · 0 medium`-ot), vegyes hatókörben a fejsor végén áll
//! a nem vizsgált, más nyelvű fájlok száma.
//!
//! A soha nem példányosított megvalósítás (`classes::never_instantiated`): konkrét osztály, amelynek minden őse
//! projektbeli, és semmi sem hivatkozik rá — egy sorban, `fájl:sor`-ral, akkor is, ha a metódusai
//! interfész-megvalósításként kimaradnak.

mod classes;
mod rules;
mod scan;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::effects::def_label;
use super::entry::{EntryKind, entry_kinds};
use super::graph::{CallGraph, Certainty, FLAG_ABSTRACT, FLAG_SYNTHETIC, FLAG_TEST, NodeId};
use super::project::{Project, Scope};
use crate::i18n::Lang;
use crate::index::{TypeHierarchy, is_common, normalize_type, plain_name, same_type, symbol_key};
use crate::locate::rank::is_test_path;
use crate::model::Method;
use rules::{framework_entry, is_php_source, relation_type};
use scan::{Place, Scan};

/// A kiírt sorok száma (`--full`: mind).
const MAX_ROWS: usize = 20;
/// Ennyi `medium` sorig mind kiíródik, fölötte csak a legvalószínűbb `SHOWN_MEDIUM`.
const MAX_MEDIUM: usize = 8;
const SHOWN_MEDIUM: usize = 5;
/// A „csak tesztből hívott” sor neveinek száma (`--full`: több).
const MAX_TESTS_ONLY: usize = 6;
const MAX_TESTS_ONLY_FULL: usize = 30;
/// A más nyelvű forrásfájlok kiterjesztései: ezeket a jelentés nem vizsgálja (a fejsor megszámolja őket).
const OTHER_SOURCES: &[&str] = &[
    ".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".vue", ".svelte", ".py", ".go", ".rs", ".swift",
    ".kt", ".kts",
];

/// A hatókör PHP-forrásainak és más nyelvű forrásfájljainak száma.
fn source_counts(project: &Project<'_>, scope: &Scope) -> (usize, usize) {
    let (mut php, mut other) = (0usize, 0usize);
    for (path, _) in project.facts {
        if !scope.contains(&project.rel(path)) {
            continue;
        }
        let lower = path.to_ascii_lowercase();
        if is_php_source(path) {
            php += 1;
        } else if OTHER_SOURCES.iter().any(|ext| lower.ends_with(ext)) {
            other += 1;
        }
    }
    (php, other)
}

/// A bizonyosság: a sorrend egyben a kiírás sorrendje.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Confidence {
    High,
    Medium,
    Low,
}

/// Egy nem használt metódus.
struct Row {
    label: String,
    place: String,
    confidence: Confidence,
    why: String,
    /// Privát / védett (a kiírásban előre kerül).
    private: bool,
    /// A kételyek száma és a név szerinti hívók száma (a `medium` sorok rangsorához).
    doubts: u32,
    name_only: u32,
    /// A metódus osztálya: (fájl sorszáma a `facts` listában, osztálynév).
    class: (usize, String),
    /// A fájl projekthez viszonyított útja.
    rel: String,
    /// Az egész osztályt összefoglaló sor: a metódusok száma.
    whole: Option<usize>,
    /// Az egész osztály sora fedi (csak `--full` listázza külön).
    collapsed: bool,
}

/// A hívók: nem teszt kódból (`used`) és tesztből érkező biztos / közvetett hívások.
#[derive(Default, Clone, Copy)]
struct Inbound {
    used: bool,
    tests: u32,
}

fn inbound(graph: &CallGraph, id: NodeId) -> Inbound {
    let mut out = Inbound::default();
    for (caller, edge) in graph.callers(id) {
        if caller == id || !matches!(edge.certainty, Certainty::Certain | Certainty::Via) {
            continue;
        }
        let info = graph.node(caller);
        if info.has(FLAG_TEST) || is_test_path(graph.file(info.file)) {
            out.tests += 1;
        } else {
            out.used = true;
        }
    }
    out
}

/// Miért maradt ki egy jelölt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    Entry,
    Dynamic,
}

/// Egy jelölt: nincs nem teszt hívója.
struct Candidate<'a> {
    id: NodeId,
    /// A fájl sorszáma a `Project::facts` listában.
    file: usize,
    method: Option<&'a Method>,
    public: bool,
    tests: u32,
}

/// A döntések közös adatai.
struct Judge<'a> {
    project: &'a Project<'a>,
    scan: Scan,
    hierarchy: TypeHierarchy,
    /// Kisbetűs név → a jelölt-nevű definíciók és normalizált tulajdonos-típusuk (a felülírás-vizsgálathoz).
    by_name: HashMap<String, Vec<(NodeId, String)>>,
}

impl Judge<'_> {
    fn graph(&self) -> &CallGraph {
        self.project.graph
    }

    /// A szülő- / interfész-metódus, amelyet ez a metódus megvalósít, használt-e (hívják, vagy belépési pont).
    fn implements_used(&self, cand: &Candidate<'_>) -> bool {
        let graph = self.graph();
        let info = graph.node(cand.id);
        let Some(container) = info.container.as_deref() else {
            return false;
        };
        let namespace = self.project.facts[cand.file]
            .1
            .namespace
            .as_deref()
            .unwrap_or("");
        let owner = normalize_type(&symbol_key(namespace, None, container));
        let lower = info.name.to_ascii_lowercase();
        let Some(others) = self.by_name.get(&lower) else {
            return false;
        };
        for (ancestor, _) in self.hierarchy.ancestors(&owner) {
            for (other, other_owner) in others {
                if *other == cand.id || !same_type(other_owner, &ancestor) {
                    continue;
                }
                let node = graph.node(*other);
                let rel = self.project.file_rel(node.file);
                if inbound(graph, *other).used
                    || framework_entry(&node.name, rel, true, self.scan.resource_routes)
                    || entry_kinds(graph, *other)
                        .iter()
                        .any(|kind| *kind != EntryKind::Test)
                {
                    return true;
                }
            }
        }
        false
    }

    fn skip(&self, cand: &Candidate<'_>) -> Option<Skip> {
        let graph = self.graph();
        let info = graph.node(cand.id);
        let rel = self.project.file_rel(info.file);
        let lower = info.name.to_ascii_lowercase();
        let container = info.container.as_deref().unwrap_or("");
        if entry_kinds(graph, cand.id)
            .iter()
            .any(|kind| *kind != EntryKind::Test)
            || framework_entry(&info.name, rel, cand.public, self.scan.resource_routes)
            || relation_type(cand.method.and_then(|m| m.return_type.as_deref()))
            || self.scan.relations.contains(&(
                cand.file,
                container.to_owned(),
                info.name.to_string(),
            ))
        {
            return Some(Skip::Entry);
        }
        let occurrences = self.scan.strings.get(&lower).map_or(&[][..], Vec::as_slice);
        if occurrences.iter().any(|at| at.place == Place::Route) || self.implements_used(cand) {
            return Some(Skip::Entry);
        }
        let same_class = occurrences
            .iter()
            .any(|at| at.file == cand.file && at.container.as_deref() == Some(container));
        // a névvel azonos string ugyanabban az osztályban csak akkor dinamikus hívás, ha az osztályban van
        // dinamikus hívás / callable-t váró függvény; egyébként (pl. `return 'forgotten'`) csak kétely
        let dynamic_class = self
            .scan
            .dynamic_classes
            .contains(&(cand.file, container.to_owned()));
        // dinamikus hívású osztályban a név elejét adó string (`'export' . ucfirst($t)` → exportCsv) is hivatkozás
        let prefixed = dynamic_class
            && self
                .scan
                .class_literals
                .get(&(cand.file, container.to_owned()))
                .is_some_and(|literals| literals.iter().any(|lit| lower.starts_with(lit.as_str())));
        if (dynamic_class && same_class)
            || prefixed
            || self
                .scan
                .class_refs
                .contains(&(container.to_ascii_lowercase(), lower.clone()))
            || self.scan.template_calls.contains(&lower)
            || occurrences.iter().any(|at| at.place == Place::Template)
        {
            return Some(Skip::Dynamic);
        }
        None
    }

    /// A bizonyosság és az indok a kételyekből.
    fn confidence(&self, cand: &Candidate<'_>, lang: Lang) -> (Confidence, String, u32) {
        let graph = self.graph();
        let info = graph.node(cand.id);
        let lower = info.name.to_ascii_lowercase();
        let facts = self.project.facts[cand.file].1;
        let magic_call = facts.methods.iter().any(|m| {
            m.container.as_deref().map(plain_name) == info.container.as_deref()
                && matches!(
                    plain_name(&m.name).to_ascii_lowercase().as_str(),
                    "__call" | "__callstatic"
                )
        });
        let visibility = match cand.method.and_then(|m| m.visibility.as_deref()) {
            Some("private") => crate::tfl!(lang, "private", "privát"),
            Some("protected") => crate::tfl!(lang, "protected", "védett"),
            _ => crate::tfl!(lang, "public", "publikus"),
        };
        let call_note = crate::tfl!(lang, "class has __call", "az osztálynak van __call-ja");
        let container = info.container.as_deref().unwrap_or("");
        // dinamikus hívású osztály, amelyben egyetlen string-literál sincs: a célok nem látszanak
        let blind = self
            .scan
            .dynamic_classes
            .contains(&(cand.file, container.to_owned()))
            && !self
                .scan
                .class_literals
                .contains_key(&(cand.file, container.to_owned()));
        let blind_note = crate::tfl!(
            lang,
            "dynamic calls in class",
            "dinamikus hívás az osztályban"
        );
        if !cand.public {
            let mut notes = vec![visibility];
            if magic_call {
                notes.push(call_note);
            }
            if blind {
                notes.push(blind_note);
            }
            let doubts = notes.len() as u32 - 1;
            let confidence = if doubts == 0 {
                Confidence::High
            } else {
                Confidence::Medium
            };
            return (confidence, notes.join(", "), doubts);
        }
        let name_only = self.scan.name_only.get(&lower).copied().unwrap_or(0);
        let in_string = self.scan.strings.contains_key(&lower);
        let mut notes: Vec<String> = Vec::new();
        let mut strong = 0;
        if name_only > 0 {
            strong += 1;
            notes.push(if name_only == 1 {
                crate::tfl!(lang, "1 name-only caller", "1 név szerinti hívó")
            } else {
                crate::tfl!(
                    lang,
                    "{} name-only callers",
                    "{} név szerinti hívó",
                    name_only
                )
            });
        }
        if in_string {
            strong += 1;
            notes.push(crate::tfl!(
                lang,
                "name in a string",
                "a név string-literál"
            ));
        }
        if magic_call {
            strong += 1;
            notes.push(call_note);
        }
        if blind {
            strong += 1;
            notes.push(blind_note);
        }
        let common = is_common(&info.name);
        if common {
            notes.push(crate::tfl!(lang, "common name", "közhelyes név"));
        }
        let confidence = match (strong, common) {
            (0, false) => Confidence::High,
            (0 | 1, _) => Confidence::Medium,
            _ => Confidence::Low,
        };
        notes.insert(0, visibility);
        if confidence == Confidence::High {
            notes.truncate(1);
        }
        let doubts = notes.len() as u32;
        (confidence, notes.join(", "), doubts)
    }
}

/// A metódus a fájl gráfjában (sor és név szerint).
fn method_of<'a>(facts: &'a crate::model::FileGraph, line: u32, name: &str) -> Option<&'a Method> {
    facts
        .methods
        .iter()
        .find(|m| m.line == line && plain_name(&m.name) == name)
}

/// A jelentés a megnyitott projektről.
pub(crate) fn report(project: &Project<'_>, scope: &Scope, lang: Lang, full: bool) -> String {
    let graph = project.graph;
    let (php, other) = source_counts(project, scope);
    if php == 0 {
        let label = scope.label();
        return if other == 0 {
            crate::tfl!(
                lang,
                "unused in {label}: no PHP source here — unused checks PHP only\n",
                "nem használt itt: {label}: itt nincs PHP-forrás — az unused csak PHP-t vizsgál\n"
            )
        } else {
            crate::tfl!(
                lang,
                "unused in {label}: no PHP source here — unused checks PHP only (other-language source files not checked: {other})\n",
                "nem használt itt: {label}: itt nincs PHP-forrás — az unused csak PHP-t vizsgál (nem vizsgált, más nyelvű forrásfájl: {other})\n"
            )
        };
    }
    let index: HashMap<&str, usize> = project
        .facts
        .iter()
        .enumerate()
        .map(|(at, (path, _))| (*path, at))
        .collect();
    let mut candidates: Vec<Candidate<'_>> = Vec::new();
    for id in graph.ids() {
        let info = graph.node(id);
        if info.is_leaf()
            || info.container.is_none()
            || info.flags & (FLAG_SYNTHETIC | FLAG_TEST | FLAG_ABSTRACT) != 0
        {
            continue;
        }
        let path = graph.file(info.file);
        if !is_php_source(path) || !scope.contains(project.file_rel(info.file)) {
            continue;
        }
        let Some(&file) = index.get(path) else {
            continue;
        };
        let counts = inbound(graph, id);
        if counts.used {
            continue;
        }
        let method = method_of(project.facts[file].1, info.line, &info.name);
        let public = !matches!(
            method.and_then(|m| m.visibility.as_deref()),
            Some("private" | "protected")
        );
        candidates.push(Candidate {
            id,
            file,
            method,
            public,
            tests: counts.tests,
        });
    }
    let wanted: HashSet<String> = candidates
        .iter()
        .map(|cand| graph.node(cand.id).name.to_ascii_lowercase())
        .collect();
    let mut by_name: HashMap<String, Vec<(NodeId, String)>> = HashMap::new();
    for id in graph.ids() {
        let info = graph.node(id);
        let lower = info.name.to_ascii_lowercase();
        if info.is_leaf() || !wanted.contains(&lower) {
            continue;
        }
        let (Some(container), Some(&file)) =
            (info.container.as_deref(), index.get(graph.file(info.file)))
        else {
            continue;
        };
        let namespace = project.facts[file].1.namespace.as_deref().unwrap_or("");
        by_name
            .entry(lower)
            .or_default()
            .push((id, normalize_type(&symbol_key(namespace, None, container))));
    }
    let judge = Judge {
        project,
        scan: Scan::build(project, &wanted),
        hierarchy: TypeHierarchy::from_graphs(project.facts.iter().map(|(_, graph)| *graph)),
        by_name,
    };
    let (mut entry, mut dynamic) = (0usize, 0usize);
    let mut rows: Vec<Row> = Vec::new();
    let mut tests_only: Vec<String> = Vec::new();
    for cand in &candidates {
        match judge.skip(cand) {
            Some(Skip::Entry) => {
                entry += 1;
                continue;
            }
            Some(Skip::Dynamic) => {
                dynamic += 1;
                continue;
            }
            None => {}
        }
        if cand.tests > 0 {
            tests_only.push(def_label(graph, cand.id));
            continue;
        }
        let info = graph.node(cand.id);
        let (confidence, why, doubts) = judge.confidence(cand, lang);
        let name_only = judge
            .scan
            .name_only
            .get(&info.name.to_ascii_lowercase())
            .copied()
            .unwrap_or(0);
        rows.push(Row {
            class: (
                cand.file,
                info.container.as_deref().unwrap_or("").to_owned(),
            ),
            rel: project.file_rel(info.file).to_owned(),
            whole: None,
            collapsed: false,
            private: !cand.public,
            doubts,
            name_only,
            label: def_label(graph, cand.id),
            place: format!("{}:{}", project.file_rel(info.file), info.line),
            confidence,
            why,
        });
    }
    collapse_classes(project, &mut rows, lang);
    for orphan in classes::never_instantiated(project, scope) {
        let parents = orphan.parents.join(", ");
        rows.push(Row {
            label: orphan.class.clone(),
            place: format!("{}:{}", orphan.rel, orphan.line),
            confidence: Confidence::High,
            why: crate::tfl!(
                lang,
                "never instantiated: no new / ::class / config / type-hint reference; parents: {parents}",
                "soha nem példányosított: nincs new / ::class / konfig / típusjelzés hivatkozás; szülők: {parents}"
            ),
            private: false,
            doubts: 0,
            name_only: 0,
            class: (orphan.file, orphan.class),
            rel: orphan.rel,
            whole: Some(orphan.methods),
            collapsed: false,
        });
    }
    // high: privát / védett elöl, fájl szerint; medium: kevesebb kétely, privát, kevesebb név szerinti hívó
    rows.sort_by(|a, b| {
        a.confidence.cmp(&b.confidence).then_with(|| {
            if a.confidence == Confidence::High {
                // az egész osztály sorai elöl
                a.whole
                    .is_none()
                    .cmp(&b.whole.is_none())
                    .then((!a.private).cmp(&!b.private))
                    .then_with(|| a.place.cmp(&b.place))
            } else {
                a.doubts
                    .cmp(&b.doubts)
                    .then((!a.private).cmp(&!b.private))
                    .then(a.name_only.cmp(&b.name_only))
                    .then_with(|| a.place.cmp(&b.place))
            }
        })
    });
    tests_only.sort();
    tests_only.dedup();
    let mut text = render(
        &scope.label(),
        &rows,
        &tests_only,
        (entry, dynamic),
        lang,
        full,
    );
    // vegyes hatókör: a fejsor végén a nem vizsgált, más nyelvű fájlok
    if other > 0
        && let Some(end) = text.find('\n')
    {
        text.insert_str(
            end,
            &crate::tfl!(
                lang,
                " · PHP only (other-language source files not checked: {other})",
                " · csak PHP (nem vizsgált, más nyelvű forrásfájl: {other})"
            ),
        );
    }
    text
}

/// Az olyan osztály metódusai, amelyre sehonnan nincs hivatkozás, egyetlen sorba vonódnak (legalább 3 jelentett metódus).
fn collapse_classes(project: &Project<'_>, rows: &mut Vec<Row>, lang: Lang) {
    let mut groups: HashMap<(usize, String), usize> = HashMap::new();
    for row in rows.iter() {
        *groups.entry(row.class.clone()).or_default() += 1;
    }
    groups.retain(|_, count| *count >= 3);
    if groups.is_empty() {
        return;
    }
    let graph = project.graph;
    let index: HashMap<&str, usize> = project
        .facts
        .iter()
        .enumerate()
        .map(|(at, (path, _))| (*path, at))
        .collect();
    // az osztály valamelyik metódusát hívják (nem teszt vagy teszt kódból)
    let mut used: HashSet<(usize, String)> = HashSet::new();
    for id in graph.ids() {
        let info = graph.node(id);
        let (Some(container), false) = (info.container.as_deref(), info.is_leaf()) else {
            continue;
        };
        let Some(&file) = index.get(graph.file(info.file)) else {
            continue;
        };
        let key = (file, container.to_owned());
        if groups.contains_key(&key) && !used.contains(&key) {
            // csak az osztályon kívüli hívó tartja életben az osztályt (a saját metódusai egymást hívhatják)
            let outside = graph.callers(id).any(|(from, edge)| {
                let caller = graph.node(from);
                edge.certainty != Certainty::Guess
                    && !(caller.file == info.file && caller.container.as_deref() == Some(container))
            });
            if outside {
                used.insert(key);
            }
        }
    }
    let classes: HashSet<String> = groups
        .keys()
        .map(|(_, class)| class.to_ascii_lowercase())
        .collect();
    let refs = classes::references(project, &classes);
    let mut whole: Vec<Row> = Vec::new();
    for (key, count) in &groups {
        let (file, class) = key;
        let referenced = refs
            .get(&class.to_ascii_lowercase())
            .is_some_and(|files| files.iter().any(|other| other != file));
        let rel = rows
            .iter()
            .find(|row| row.class == *key)
            .map(|row| row.rel.clone())
            .unwrap_or_default();
        let parents = project.facts[*file].1.containers.iter().any(|c| {
            plain_name(&c.name) == class
                && [&c.extends, &c.implements]
                    .iter()
                    .any(|list| list.as_ref().is_some_and(|names| !names.is_empty()))
        });
        if used.contains(key) || referenced || parents || rules::framework_folder(&rel) {
            continue;
        }
        whole.push(Row {
            label: class.clone(),
            place: rel.clone(),
            confidence: Confidence::High,
            why: crate::tfl!(
                lang,
                "whole class unused: {} methods",
                "az egész osztály nem használt: {} metódus",
                count
            ),
            private: false,
            doubts: 0,
            name_only: 0,
            class: key.clone(),
            rel,
            whole: Some(*count),
            collapsed: false,
        });
    }
    for row in rows.iter_mut() {
        if whole.iter().any(|w| w.class == row.class) {
            row.collapsed = true;
        }
    }
    rows.extend(whole);
}

fn render(
    label: &str,
    rows: &[Row],
    tests_only: &[String],
    skipped: (usize, usize),
    lang: Lang,
    full: bool,
) -> String {
    let count = |wanted: Confidence| {
        rows.iter()
            .filter(|row| row.confidence == wanted && row.whole.is_none())
            .count()
    };
    let wholes = rows.iter().filter(|row| row.whole.is_some()).count();
    let high_count = count(Confidence::High);
    let high = match (wholes, high_count) {
        (0, _) => crate::tfl!(lang, "{} high", "{} magas", high_count),
        (1, _) => crate::tfl!(
            lang,
            "{} high (1 whole class)",
            "{} magas (1 teljes osztály)",
            high_count
        ),
        (_, _) => crate::tfl!(
            lang,
            "{} high ({} whole classes)",
            "{} magas ({} teljes osztály)",
            high_count,
            wholes
        ),
    };
    let (medium, low) = (count(Confidence::Medium), count(Confidence::Low));
    let (entry, dynamic) = skipped;
    let mut text = if full {
        crate::tfl!(
            lang,
            "unused in {}: {} · {} medium · {} low (tests-only {}) — skipped: entry points {}, dynamic {}\n",
            "nem használt itt: {}: {} · {} közepes · {} alacsony (csak tesztből {}) — kihagyva: belépési pontok {}, dinamikus {}\n",
            label,
            high,
            medium,
            low,
            tests_only.len(),
            entry,
            dynamic
        )
    } else {
        crate::tfl!(
            lang,
            "unused in {}: {} · {} medium (tests-only {}) — skipped: entry points {}, dynamic {}\n",
            "nem használt itt: {}: {} · {} közepes (csak tesztből {}) — kihagyva: belépési pontok {}, dinamikus {}\n",
            label,
            high,
            medium,
            tests_only.len(),
            entry,
            dynamic
        )
    };
    let line = |row: &Row| {
        if row.whole.is_some() {
            return format!("{}  {}  ({})\n", row.label, row.place, row.why);
        }
        let name = match row.confidence {
            Confidence::High => crate::tfl!(lang, "high", "magas"),
            Confidence::Medium => crate::tfl!(lang, "medium", "közepes"),
            Confidence::Low => crate::tfl!(lang, "low", "alacsony"),
        };
        // a bizonytalan (nem `high`) sorok végén `?`
        let mark = if row.confidence == Confidence::High {
            ""
        } else {
            " ?"
        };
        format!(
            "{}  {}  ({}: {}){}\n",
            row.label, row.place, name, row.why, mark
        )
    };
    let of = |wanted: Confidence| -> Vec<&Row> {
        rows.iter()
            .filter(|row| row.confidence == wanted && (full || !row.collapsed))
            .collect()
    };
    let (highs, mediums, lows) = (
        of(Confidence::High),
        of(Confidence::Medium),
        of(Confidence::Low),
    );
    let cap = if full { highs.len() } else { MAX_ROWS };
    for row in highs.iter().take(cap) {
        text.push_str(&line(row));
    }
    if highs.len() > cap {
        text.push_str(&crate::tfl!(
            lang,
            "+{} more (--full lists all)\n",
            "+{} további (--full: mind)\n",
            highs.len() - cap
        ));
    }
    let medium_cap = if full || mediums.len() <= MAX_MEDIUM {
        mediums.len()
    } else {
        SHOWN_MEDIUM
    };
    for row in mediums.iter().take(medium_cap) {
        text.push_str(&line(row));
    }
    if mediums.len() > medium_cap {
        text.push_str(&crate::tfl!(
            lang,
            "+{} medium (--full)\n",
            "+{} közepes (--full)\n",
            mediums.len() - medium_cap
        ));
    }
    if full {
        for row in &lows {
            text.push_str(&line(row));
        }
    }
    if !tests_only.is_empty() {
        let limit = if full {
            MAX_TESTS_ONLY_FULL
        } else {
            MAX_TESTS_ONLY
        };
        let mut names = tests_only
            .iter()
            .take(limit)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if tests_only.len() > limit {
            names.push_str(&format!(", +{}", tests_only.len() - limit));
        }
        text.push_str(&crate::tfl!(
            lang,
            "tests only ({}): {}\n",
            "csak tesztből ({}): {}\n",
            tests_only.len(),
            names
        ));
    }
    text
}

/// A belépő: a projekt megnyitása és a jelentés; `None`, ha a projekt nem olvasható.
pub(crate) fn run(root: &Path, scope: &Scope, lang: Lang, full: bool) -> Option<String> {
    super::project::open(root, &|project| report(project, scope, lang, full))
}
