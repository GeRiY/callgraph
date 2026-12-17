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
//! Nem jelölt a szülő-metódust felülíró metódus sem (a törzse `parent::név()`-et hív, vagy projekten kívüli ős ismert
//! alap-metódusa: `Model::save`), és a relation-tulajdonságon át hívott (`$item->product->isInStock()`). Név szerinti
//! hívónak nem számít a más osztályhoz kötött lánc (`Order::where(…)->get()` nem a `Subscription::get` hívója); a
//! név string-literálja nem kétely, ha csak tömbkulcs / összehasonlított érték (a kétely a string helyét is kiírja).
//! A kihagyott belépési pontokat és dinamikusan hívottakat a fejsor név szerint felsorolja, ha legfeljebb tíz van.
//!
//! PHP-forrásra, és PHP nélküli hatókörben Rust-forrásra (`rust.rs`: hívó nélküli privát / `pub(crate)` elem). A többi
//! nyelv belépési pontjai (export, `pub fn`) túl sok álpozitívot adnának: ha a hatókörben nincs PHP- és Rust-forrás, a
//! fejsor ezt mondja (nem `0 high · 0 medium`-ot), vegyes hatókörben a fejsor végén áll a nem vizsgált fájlok száma.
//!
//! A soha nem példányosított megvalósítás (`classes::never_instantiated`): konkrét osztály, amelynek minden őse
//! projektbeli, és semmi sem hivatkozik rá — egy sorban, `fájl:sor`-ral, akkor is, ha a metódusai
//! interfész-megvalósításként kimaradnak.
//!
//! Elérhetőség (`reach`): a hívásgráf egészén a belépési pontokból (bekötés, név, mappa, keretrendszer-, dinamikus
//! és sablon-hívás szerint felismert gyökerek, fájl szintű és nem PHP-kód) bejárva. Az el nem ért, egymást hívó
//! metódusok egy sorba kerülnek (`dead branch (3): A::x → B::y → C::z  app/{A.php:10, B.php:4,7}`), a tagjaik
//! külön sorként nem; a csak `?` (találgatott) hívással elért metódus legfeljebb `medium ?`; a csak tesztből (akár
//! közvetve) elért a „csak tesztből” sorba kerül. A fejsor végén: hány metódus nem érhető el hány belépési pontból.

mod classes;
mod reach;
mod rules;
mod rust;
mod scan;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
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
/// A kiírt halott ágak száma (`--full`: mind), és egy ág kiírt tagjainak száma (`--full`: mind).
const MAX_BRANCHES: usize = 8;
const MAX_BRANCH_NAMES: usize = 6;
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
    /// A metódus csomópontja (az egész osztály sorának nincs).
    id: Option<NodeId>,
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
    /// Az egész osztály sora fedi (a metódus külön nem íródik ki, `--full`-lal sem).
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
#[derive(Debug, Clone, PartialEq, Eq)]
enum Skip {
    /// Belépési pont (a keretrendszer hívja); az indok, ha nem magától értetődő (`overrides parent::save`), különben üres.
    Entry(String),
    /// Dinamikusan hívott; az indok (`$this->$method L74`).
    Dynamic(String),
    /// Relation-tulajdonságon át hívott (`$item->product->isInStock()`): használt, a jelentés nem említi.
    Used,
}

/// A kihagyott jelöltek: (a metódus neve, az indok — üres, ha nincs mit mondani).
type Skipped = Vec<(String, String)>;

/// Ennyi kihagyott jelöltig a fejsor név szerint felsorolja őket.
const MAX_SKIPPED_NAMES: usize = 10;

/// A kihagyottak felsorolása: ` [A::x, A::y (indok), B::z (más indok)]` — az azonos indokú nevek után egyszer áll
/// az indok; üres vagy `MAX_SKIPPED_NAMES`-nél hosszabb listánál üres szöveg.
fn skipped_names(list: &[(String, String)]) -> String {
    if list.is_empty() || list.len() > MAX_SKIPPED_NAMES {
        return String::new();
    }
    let mut reasons: Vec<&str> = Vec::new();
    for (_, reason) in list {
        if !reasons.contains(&reason.as_str()) {
            reasons.push(reason);
        }
    }
    let groups: Vec<String> = reasons
        .iter()
        .map(|&reason| {
            let names: Vec<&str> = list
                .iter()
                .filter(|(_, other)| other.as_str() == reason)
                .map(|(name, _)| name.as_str())
                .collect();
            if reason.is_empty() {
                names.join(", ")
            } else {
                format!("{} ({reason})", names.join(", "))
            }
        })
        .collect();
    format!(" [{}]", groups.join(", "))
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
    /// A forrásfájlok soronként (a `facts` sorszáma szerint), igény szerint egyszer beolvasva.
    sources: RefCell<HashMap<usize, Option<Vec<String>>>>,
}

impl Judge<'_> {
    fn graph(&self) -> &CallGraph {
        self.project.graph
    }

    /// A `facts` lista `file`. fájljának `line`. sora (1-től); nem olvasható fájlnál `None`.
    fn source_line(&self, file: usize, line: u32) -> Option<String> {
        let mut sources = self.sources.borrow_mut();
        let lines = sources.entry(file).or_insert_with(|| {
            let path = Path::new(self.project.facts[file].0);
            crate::io::read_source_lossy(path)
                .or_else(|_| crate::io::read_source_lossy(&self.project.root().join(path)))
                .ok()
                .map(|text| text.lines().map(str::to_owned).collect())
        });
        lines.as_ref()?.get(line.checked_sub(1)? as usize).cloned()
    }

    /// A név szerinti hívók: (a jelölt osztályára illők száma, a más osztályhoz kötött fogadójúak száma — pl. a
    /// `Subscription::get`-nek nem hívója az `Order::where(…)->get()`).
    fn name_only_for(&self, lower: &str, class: &str) -> (u32, u32) {
        let Some(list) = self.scan.name_only.get(lower) else {
            return (0, 0);
        };
        let elsewhere = list
            .iter()
            .filter(|call| call.typed.as_deref().is_some_and(|typed| typed != class))
            .count() as u32;
        (list.len() as u32 - elsewhere, elsewhere)
    }

    /// Relation-tulajdonságon át hívják-e (`$item->product->isInStock()`, ahol a `product` relation célja a jelölt
    /// osztálya): a név szerinti hívás forrássorából.
    fn via_relation(&self, lower: &str, class: &str) -> bool {
        let Some(list) = self.scan.name_only.get(lower) else {
            return false;
        };
        list.iter().filter(|call| call.typed.is_none()).any(|call| {
            self.source_line(call.file, call.line)
                .and_then(|line| rules::receiver_property(&line, lower))
                .and_then(|property| self.scan.relation_targets.get(&property))
                .is_some_and(|targets| targets.contains(class))
        })
    }

    /// A metódus szülő-metódust ír felül, amelyet a keretrendszer / a szülő polimorf módon hív: a törzse
    /// `parent::név()`-et hív, vagy az osztálynak projekten kívüli őse van és a név ismert alap-metódus
    /// (`Model::save`). Az indok szövege, különben `None`.
    fn overrides(&self, cand: &Candidate<'_>, lang: Lang) -> Option<String> {
        let info = self.graph().node(cand.id);
        let container = info.container.as_deref()?;
        let name: &str = &info.name;
        let facts = self.project.facts[cand.file].1;
        let parent_call = format!("parent::{name}");
        let calls_parent = facts.calls.iter().any(|call| {
            call.container.as_deref().map(plain_name) == Some(container)
                && call.caller.as_deref().map(plain_name) == Some(name)
                && call.target.eq_ignore_ascii_case(&parent_call)
        });
        if calls_parent {
            return Some(crate::tfl!(
                lang,
                "overrides parent::{name}",
                "felülírja: parent::{name}"
            ));
        }
        if !rules::base_method(name) {
            return None;
        }
        let namespace = facts.namespace.as_deref().unwrap_or("");
        let owner = normalize_type(&symbol_key(namespace, None, container));
        let outside = self
            .hierarchy
            .ancestors(&owner)
            .into_iter()
            .find(|(ancestor, _)| {
                let short = ancestor.rsplit("::").next().unwrap_or(ancestor.as_str());
                !self.scan.classes.contains(short)
            })?;
        let parent = outside.1;
        Some(crate::tfl!(
            lang,
            "overrides {parent}::{name}",
            "felülírja: {parent}::{name}"
        ))
    }

    /// A név string-literál előfordulása ártalmatlan-e: tömbkulcs (`'total' =>`, `['total']`), összehasonlítás
    /// (`=== 'open'`), vagy értékadás (`$this->status = 'open';`) olyan osztályban, amelyben nincs dinamikus hívás.
    /// A forrássorból dönt; ha a sor nem olvasható, a kétely marad.
    fn harmless_string(&self, at: &scan::Occurrence, lower: &str) -> bool {
        let Some(line) = self.source_line(at.file, at.line) else {
            return false;
        };
        match rules::string_role(&line, lower) {
            rules::StringRole::Key | rules::StringRole::Compared => true,
            rules::StringRole::Assigned => {
                let class = (at.file, at.container.clone().unwrap_or_default());
                !self.scan.dynamic_classes.contains_key(&class)
            }
            rules::StringRole::Other => false,
        }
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

    fn skip(&self, cand: &Candidate<'_>, lang: Lang) -> Option<Skip> {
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
            return Some(Skip::Entry(String::new()));
        }
        let occurrences = self.scan.strings.get(&lower).map_or(&[][..], Vec::as_slice);
        if occurrences.iter().any(|at| at.place == Place::Route) || self.implements_used(cand) {
            return Some(Skip::Entry(String::new()));
        }
        if let Some(reason) = self.overrides(cand, lang) {
            return Some(Skip::Entry(reason));
        }
        if cand.public && self.via_relation(&lower, &container.to_ascii_lowercase()) {
            return Some(Skip::Used);
        }
        let same_class = occurrences
            .iter()
            .any(|at| at.file == cand.file && at.container.as_deref() == Some(container));
        // a névvel azonos string ugyanabban az osztályban csak akkor dinamikus hívás, ha az osztályban van
        // dinamikus hívás / callable-t váró függvény; egyébként (pl. `return 'forgotten'`) csak kétely
        let dynamic_class = self
            .scan
            .dynamic_classes
            .get(&(cand.file, container.to_owned()));
        // dinamikus hívású osztályban a név elejét adó string (`'export' . ucfirst($t)` → exportCsv) is hivatkozás
        let prefixed = dynamic_class.is_some()
            && self
                .scan
                .class_literals
                .get(&(cand.file, container.to_owned()))
                .is_some_and(|literals| literals.iter().any(|lit| lower.starts_with(lit.as_str())));
        if let Some((what, line)) = dynamic_class
            && (same_class || prefixed)
        {
            return Some(Skip::Dynamic(format!("{what} L{line}")));
        }
        if self
            .scan
            .class_refs
            .contains(&(container.to_ascii_lowercase(), lower.clone()))
        {
            return Some(Skip::Dynamic(crate::tfl!(
                lang,
                "Class@method string",
                "Osztály@metódus string"
            )));
        }
        if self.scan.template_calls.contains(&lower)
            || occurrences.iter().any(|at| at.place == Place::Template)
        {
            return Some(Skip::Dynamic(crate::tfl!(lang, "template", "sablon")));
        }
        None
    }

    /// A bizonyosság, az indok, a kételyek száma és a név szerinti hívók száma.
    fn confidence(&self, cand: &Candidate<'_>, lang: Lang) -> (Confidence, String, u32, u32) {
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
            .contains_key(&(cand.file, container.to_owned()))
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
            return (confidence, notes.join(", "), doubts, 0);
        }
        let (name_only, _elsewhere) = self.name_only_for(&lower, &container.to_ascii_lowercase());
        // a név string-literálként: az első olyan előfordulás, amely nem csak tömbkulcs / összehasonlított érték
        let in_string = self.scan.strings.get(&lower).and_then(|occurrences| {
            occurrences
                .iter()
                .find(|at| !self.harmless_string(at, &lower))
        });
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
        if let Some(at) = in_string {
            strong += 1;
            let place = format!(
                "{}:{}",
                self.project.rel(self.project.facts[at.file].0),
                at.line
            );
            notes.push(crate::tfl!(
                lang,
                "name in a string at {place}",
                "a név string-literál itt: {place}"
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
        // közhelyes név: mindig kétely (a más osztályhoz kötött hívók nem hívói, de mágikus / teszt-hívás így is lehet:
        // a mérőcsomag T19 `Subscription::get`-je)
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
        (confidence, notes.join(", "), doubts, name_only)
    }
}

/// A metódus a fájl gráfjában (sor és név szerint).
fn method_of<'a>(facts: &'a crate::model::FileGraph, line: u32, name: &str) -> Option<&'a Method> {
    facts
        .methods
        .iter()
        .find(|m| m.line == line && plain_name(&m.name) == name)
}

/// A jelölt adatai egy metódus-csomópontból; `None`, ha a fájlja nincs a projekt fájl-gráfjai között.
fn candidate<'a>(
    project: &Project<'a>,
    index: &HashMap<&str, usize>,
    id: NodeId,
) -> Option<Candidate<'a>> {
    let graph = project.graph;
    let info = graph.node(id);
    let &file = index.get(graph.file(info.file))?;
    let method = method_of(project.facts[file].1, info.line, &info.name);
    let public = !matches!(
        method.and_then(|m| m.visibility.as_deref()),
        Some("private" | "protected")
    );
    Some(Candidate {
        id,
        file,
        method,
        public,
        tests: inbound(graph, id).tests,
    })
}

/// Egy halott ág: el nem ért, egymást hívó metódusok csoportja.
struct Branch {
    size: usize,
    /// A tagok (`A::x → B::y, C::z`) és a helyük.
    names: String,
    places: String,
    confidence: Confidence,
    /// A legkétesebb tag kételye (`B::y: common name`), `high`-nál üres.
    why: String,
    /// A rendezés kulcsa: az első tag helye.
    first: String,
}

/// A metódus jelentett sora; `note`: a hívó-helyzetből adódó megjegyzés (`callers unreachable`).
fn row_of(
    judge: &Judge<'_>,
    reach: &reach::Reach,
    cand: &Candidate<'_>,
    note: Option<String>,
    lang: Lang,
) -> Row {
    let project = judge.project;
    let graph = project.graph;
    let info = graph.node(cand.id);
    let (mut confidence, mut why, mut doubts, name_only) = judge.confidence(cand, lang);
    if let Some(note) = note {
        why.push_str(&format!(", {note}"));
    }
    // csak `?` (találgatott) hívással elért: legfeljebb `medium`
    if reach.state(cand.id) == reach::State::Maybe {
        why.push_str(&format!(", {}", maybe_note(judge, reach, &[cand.id], lang)));
        doubts += 1;
        if confidence == Confidence::High {
            confidence = Confidence::Medium;
        }
    }
    Row {
        id: Some(cand.id),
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
    }
}

/// A `?`-es elérés megjegyzése: az első találgatott hívás helye a tagok valamelyikébe.
fn maybe_note(judge: &Judge<'_>, reach: &reach::Reach, members: &[NodeId], lang: Lang) -> String {
    let graph = judge.graph();
    match members.iter().find_map(|&id| reach.guess_site(graph, id)) {
        Some(site) => {
            let place = judge.project.place(site);
            crate::tfl!(
                lang,
                "reached only via ? call at {place}",
                "csak ? hívással elérhető innen: {place}"
            )
        }
        None => crate::tfl!(lang, "reached only via ? calls", "csak ? hívással elérhető"),
    }
}

/// A halott ág sora: a tagok kiírási sorrendben, a legkétesebb tag bizonyossága.
fn branch_of(
    judge: &Judge<'_>,
    reach: &reach::Reach,
    index: &HashMap<&str, usize>,
    group: &[NodeId],
    lang: Lang,
    full: bool,
) -> Branch {
    let project = judge.project;
    let graph = project.graph;
    let order = reach::chain(graph, group);
    let limit = if full { order.len() } else { MAX_BRANCH_NAMES };
    let mut names = String::new();
    let mut sites: Vec<(String, u32)> = Vec::new();
    for (at, &(id, linked)) in order.iter().take(limit).enumerate() {
        if at > 0 {
            names.push_str(if linked { " → " } else { ", " });
        }
        names.push_str(&def_label(graph, id));
        let info = graph.node(id);
        sites.push((project.file_rel(info.file).to_owned(), info.line));
    }
    if order.len() > limit {
        names.push_str(&format!(", +{}", order.len() - limit));
    }
    // a legkétesebb tag: bármely tag dinamikus / név szerinti hívása az egész ágat élővé tenné
    let mut confidence = Confidence::High;
    let mut why = String::new();
    for &(id, _) in &order {
        let Some(cand) = candidate(project, index, id) else {
            continue;
        };
        let (own, text, _, _) = judge.confidence(&cand, lang);
        if own > confidence {
            confidence = own;
            // a láthatóság (első tétel) nélkül
            let doubt = text
                .split_once(", ")
                .map_or(text.as_str(), |(_, rest)| rest);
            why = format!("{}: {doubt}", def_label(graph, id));
        }
    }
    if group
        .iter()
        .any(|&id| reach.state(id) == reach::State::Maybe)
    {
        let note = maybe_note(judge, reach, group, lang);
        why = if why.is_empty() {
            note
        } else {
            format!("{why}; {note}")
        };
        if confidence == Confidence::High {
            confidence = Confidence::Medium;
        }
    }
    Branch {
        size: group.len(),
        names,
        places: reach::places(&sites),
        confidence,
        why,
        first: sites
            .first()
            .map(|(rel, line)| format!("{rel}:{line:08}"))
            .unwrap_or_default(),
    }
}

/// A jelentés a megnyitott projektről.
pub(crate) fn report(project: &Project<'_>, scope: &Scope, lang: Lang, full: bool) -> String {
    let graph = project.graph;
    let (php, other) = source_counts(project, scope);
    if php == 0 && rust::has_source(project, scope) {
        return rust::report(project, scope, lang, full);
    }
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
    let in_scope = |id: NodeId| scope.contains(project.file_rel(graph.node(id).file));
    let mut candidates: Vec<Candidate<'_>> = Vec::new();
    for id in graph.ids() {
        let info = graph.node(id);
        if info.is_leaf()
            || info.container.is_none()
            || info.flags & (FLAG_SYNTHETIC | FLAG_TEST | FLAG_ABSTRACT) != 0
        {
            continue;
        }
        if !is_php_source(graph.file(info.file)) || !in_scope(id) || inbound(graph, id).used {
            continue;
        }
        if let Some(cand) = candidate(project, &index, id) {
            candidates.push(cand);
        }
    }
    // elérhetőség, első kör: a bekötés / név szerint felismert belépési pontokból
    let mut reach = reach::Reach::new(graph, &index);
    let open = reach.open();
    let mut wanted: HashSet<String> = candidates
        .iter()
        .map(|cand| graph.node(cand.id).name.to_ascii_lowercase())
        .collect();
    wanted.extend(
        open.iter()
            .map(|&id| graph.node(id).name.to_ascii_lowercase()),
    );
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
        sources: RefCell::new(HashMap::new()),
    };
    // második kör: a keretrendszer által / dinamikusan hívott (kihagyott) metódusok is belépési pontok
    let mut skips: HashMap<NodeId, Option<Skip>> = HashMap::new();
    let mut extra: Vec<NodeId> = Vec::new();
    for &id in &open {
        let Some(cand) = candidate(project, &index, id) else {
            continue;
        };
        let skip = judge.skip(&cand, lang);
        if skip.is_some() {
            extra.push(id);
        }
        skips.insert(id, skip);
    }
    reach.finish(graph, &extra);
    let candidate_ids: HashSet<NodeId> = candidates.iter().map(|cand| cand.id).collect();
    let (mut entry, mut dynamic): (Skipped, Skipped) = (Vec::new(), Vec::new());
    let mut rows: Vec<Row> = Vec::new();
    let mut tests_only: Vec<String> = Vec::new();
    for cand in &candidates {
        let skip = skips
            .get(&cand.id)
            .cloned()
            .unwrap_or_else(|| judge.skip(cand, lang));
        match skip {
            Some(Skip::Entry(reason)) => {
                entry.push((def_label(graph, cand.id), reason));
                continue;
            }
            Some(Skip::Dynamic(reason)) => {
                dynamic.push((def_label(graph, cand.id), reason));
                continue;
            }
            Some(Skip::Used) => continue,
            None => {}
        }
        if cand.tests > 0 {
            tests_only.push(def_label(graph, cand.id));
            continue;
        }
        rows.push(row_of(&judge, &reach, cand, None, lang));
    }
    // a nem jelölt (hívott, de csak el nem ért kódból hívott) metódusok: csak tesztből elért, vagy el nem ért
    let mut unreachable: Vec<NodeId> = Vec::new();
    let mut dead = 0usize;
    for &id in &open {
        match reach.state(id) {
            reach::State::Tests if !candidate_ids.contains(&id) && in_scope(id) => {
                tests_only.push(def_label(graph, id));
            }
            reach::State::Maybe => unreachable.push(id),
            reach::State::Dead => {
                unreachable.push(id);
                if in_scope(id) {
                    dead += 1;
                }
            }
            _ => {}
        }
    }
    collapse_classes(project, &mut rows, lang);
    for orphan in classes::never_instantiated(project, scope) {
        let parents = orphan.parents.join(", ");
        rows.push(Row {
            id: None,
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
    // halott ágak: az egész osztály sora által fedett metódusok nélkül
    let whole: HashSet<(usize, String)> = rows
        .iter()
        .filter(|row| row.whole.is_some())
        .map(|row| row.class.clone())
        .collect();
    unreachable.retain(|&id| {
        let info = graph.node(id);
        let key = index
            .get(graph.file(info.file))
            .map(|&file| (file, info.container.as_deref().unwrap_or("").to_owned()));
        !key.is_some_and(|key| whole.contains(&key))
    });
    let mut branches: Vec<Branch> = Vec::new();
    let mut in_branch: HashSet<NodeId> = HashSet::new();
    for group in reach::components(graph, &unreachable) {
        if !group.iter().any(|&id| in_scope(id)) {
            continue;
        }
        if let [id] = group[..] {
            // magányos, hívott metódus: minden hívója el nem ért kód (pl. egy egész osztály sora fedi)
            if !candidate_ids.contains(&id)
                && let Some(cand) = candidate(project, &index, id)
            {
                let note = crate::tfl!(lang, "callers unreachable", "a hívói nem érhetők el");
                rows.push(row_of(&judge, &reach, &cand, Some(note), lang));
            }
            continue;
        }
        in_branch.extend(group.iter().copied());
        branches.push(branch_of(&judge, &reach, &index, &group, lang, full));
    }
    rows.retain(|row| row.id.is_none_or(|id| !in_branch.contains(&id)));
    branches.sort_by(|a, b| {
        a.confidence
            .cmp(&b.confidence)
            .then(b.size.cmp(&a.size))
            .then_with(|| a.first.cmp(&b.first))
    });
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
        (entry.as_slice(), dynamic.as_slice()),
        &branches,
        lang,
        full,
    );
    // a fejsor végén: hány metódus nem érhető el hány belépési pontból
    if let Some(end) = text.find('\n') {
        text.insert_str(
            end,
            &crate::tfl!(
                lang,
                " · {} unreachable from {} entry points",
                " · {} nem érhető el {} belépési pontból",
                dead,
                reach.entries
            ),
        );
    }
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
            id: None,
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

/// Kihagyott jelöltek: (név, ok) párok.
type SkippedRef<'a> = &'a [(String, String)];

fn render(
    label: &str,
    rows: &[Row],
    tests_only: &[String],
    skipped: (SkippedRef<'_>, SkippedRef<'_>),
    branches: &[Branch],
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
    // a kihagyottak száma, és ha kevés van belőlük, név szerint: `dynamic 2 [A::x, A::y ($this->$method L74)]`
    let entry = format!("{}{}", skipped.0.len(), skipped_names(skipped.0));
    let dynamic = format!("{}{}", skipped.1.len(), skipped_names(skipped.1));
    // a halott ágak száma a bizonyosság-számok után (ha van)
    let dead = match branches.len() {
        0 => String::new(),
        1 => crate::tfl!(lang, " · 1 dead branch", " · 1 halott ág"),
        n => crate::tfl!(lang, " · {} dead branches", " · {} halott ág", n),
    };
    let mut text = if full {
        crate::tfl!(
            lang,
            "unused in {}: {} · {} medium · {} low{} (tests-only {}) — skipped: entry points {}, dynamic {}\n",
            "nem használt itt: {}: {} · {} közepes · {} alacsony{} (csak tesztből {}) — kihagyva: belépési pontok {}, dinamikus {}\n",
            label,
            high,
            medium,
            low,
            dead,
            tests_only.len(),
            entry,
            dynamic
        )
    } else {
        crate::tfl!(
            lang,
            "unused in {}: {} · {} medium{} (tests-only {}) — skipped: entry points {}, dynamic {}\n",
            "nem használt itt: {}: {} · {} közepes{} (csak tesztből {}) — kihagyva: belépési pontok {}, dinamikus {}\n",
            label,
            high,
            medium,
            dead,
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
    // az egész osztály sora által fedett metódusok `--full`-lal sem íródnak ki külön (141 sor lenne)
    let of = |wanted: Confidence| -> Vec<&Row> {
        rows.iter()
            .filter(|row| row.confidence == wanted && !row.collapsed)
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
    // a halott ágak: a `low` csak `--full`-lal
    let shown: Vec<&Branch> = branches
        .iter()
        .filter(|branch| full || branch.confidence != Confidence::Low)
        .collect();
    let branch_cap = if full { shown.len() } else { MAX_BRANCHES };
    for branch in shown.iter().take(branch_cap) {
        text.push_str(&crate::tfl!(
            lang,
            "dead branch ({}): {}  {}",
            "halott ág ({}): {}  {}",
            branch.size,
            branch.names,
            branch.places
        ));
        if branch.confidence != Confidence::High {
            let name = if branch.confidence == Confidence::Medium {
                crate::tfl!(lang, "medium", "közepes")
            } else {
                crate::tfl!(lang, "low", "alacsony")
            };
            text.push_str(&format!("  ({name}: {}) ?", branch.why));
        }
        text.push('\n');
    }
    if branches.len() > branch_cap.min(shown.len()) {
        text.push_str(&crate::tfl!(
            lang,
            "+{} dead branches (--full)\n",
            "+{} halott ág (--full)\n",
            branches.len() - branch_cap.min(shown.len())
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
