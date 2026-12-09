//! Előre-irányú hívásgráf CSR (tömör soros) alakban. Csomópont = definíció (metódus / függvény) vagy
//! feloldatlan / külső cél (`Leaf`: `?::save`, `DB::table`); él = hívás a hívási hellyel és a bizonyossággal.
//!
//! A feloldás a `CallerIndex` útját követi (pontos kulcs → a hierarchia → keretrendszer-bekötés → név szerinti
//! egyetlen családú jelölt), de attól függetlenül, azt nem módosítva épül: a `CallerIndex` a fordított
//! lekérdezésre optimalizált, itt a hívó → hívott irány kell.
//!
//! A nem PHP nyelveknél a cél fájl szerint is feloldódik (`file_target`): a JS / TS / Vue import-cél fájl-kulcsú
//! (`resources/js/api/refunds.ts::requestRefund`), a Python / Go / Swift / Kotlin modul-szintű függvénye pedig az
//! import, a csomag-mappa vagy az egyedi név alapján. A kliens-oldali HTTP-kérés (`axios.post('/api/refunds')`) egy
//! szintetikus útvonal-csomóponton (`POST /api/refunds`, a route sorában) át éri el a controller-akciót (`wire_http`).

use std::collections::{HashMap, HashSet};

use crate::index::{
    DefShapes, Link, LinkKind, Listener, PhpWiring, ReturnTable, TypeHierarchy, UNKNOWN_RECEIVER,
    is_common, normalize_type, plain_name, same_type, split_target, symbol_key,
};
use crate::locate::rank::is_test_path;
use crate::model::{Call, FileGraph, KNOWN_CATEGORIES, category_language};

/// Egy csomópont száma (definíció vagy `Leaf`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct NodeId(pub u32);

impl NodeId {
    fn at(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeKind {
    /// A projektben definiált metódus / függvény.
    Def,
    /// Feloldatlan vagy külső cél (a `name` a cél szövege, a `category` a hívás kategóriája).
    Leaf,
}

/// Az él bizonyossága; a sorrend erősségi (a duplikátumoknál az erősebb marad).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Certainty {
    /// Feloldott cél.
    Certain,
    /// Közvetett: keretrendszer-bekötés (event → figyelő, observer, job, route → akció), vagy interfész / szülő
    /// → megvalósítás.
    Via,
    /// Név szerinti találgatás: a nevet pontosan egy osztálycsalád deklarálja.
    Guess,
}

/// Csomópont-jelzők (`Node::flags`).
pub(crate) const FLAG_ABSTRACT: u8 = 1;
pub(crate) const FLAG_TEST: u8 = 2;
pub(crate) const FLAG_STATIC: u8 = 4;
/// Nincs definíciója: a fájl szintű (`__top__`) hívóhely.
pub(crate) const FLAG_SYNTHETIC: u8 = 8;

#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub kind: NodeKind,
    /// A fájl sorszáma (`CallGraph::file`); `Leaf`-nél `u32::MAX`.
    pub file: u32,
    pub container: Option<Box<str>>,
    /// Definíciónál a (`@L<sor>` nélküli) név, `Leaf`-nél a cél szövege.
    pub name: Box<str>,
    pub line: u32,
    pub end_line: u32,
    pub flags: u8,
    /// `Leaf`-nél a hívás kategóriájának indexe (`category_name`); definíciónál 0, jelentés nélkül.
    pub category: u8,
}

impl Node {
    pub(crate) fn is_leaf(&self) -> bool {
        self.kind == NodeKind::Leaf
    }

    pub(crate) fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// Egy hívás-él (16 bájt): a hívó a `CallGraph::callees` kulcsa, itt a hívott.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Edge {
    pub to: NodeId,
    /// A hívási hely: (fájl sorszáma, sor).
    pub call_site: (u32, u32),
    pub certainty: Certainty,
    /// Kategória-index (`category_name`).
    pub category: u8,
}

/// Egy bekötés-él (event → figyelő) többlet-adata, amely nem fér az `Edge` 16 bájtjába.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WireNote {
    /// String-nevű event kiváltott neve (`order.archived`); osztály-event esetén `None`.
    pub event: Option<Box<str>>,
    /// A figyelő kifejezett regisztrációjának helye: (fájl sorszáma, sor); auto-felismert figyelőnél `None`.
    pub registered: Option<(u32, u32)>,
}

/// A `WireNote` kulcsa: (hívó, hívott, hívási hely).
type WireKey = (NodeId, NodeId, (u32, u32));

/// A bekötés-élek kategóriái a `KNOWN_CATEGORIES` után.
const WIRE_CATEGORIES: [&str; 6] = [
    "wire_event",
    "wire_observer",
    "wire_job",
    "wire_notification",
    "wire_route",
    "wire_http",
];
pub(crate) const FIRST_WIRE: u8 = KNOWN_CATEGORIES.len() as u8;
const OTHER_CATEGORY: u8 = FIRST_WIRE + WIRE_CATEGORIES.len() as u8;

/// A kategória-index neve (`external_call`, `wire_event`, `other`).
pub(crate) fn category_name(index: u8) -> &'static str {
    let at = usize::from(index);
    if at < KNOWN_CATEGORIES.len() {
        KNOWN_CATEGORIES[at]
    } else if let Some(name) = WIRE_CATEGORIES.get(at - KNOWN_CATEGORIES.len()) {
        name
    } else {
        "other"
    }
}

/// A bekötés-kategória indexe a link fajtájából.
fn wire_category(kind: LinkKind) -> u8 {
    FIRST_WIRE
        + match kind {
            LinkKind::Event => 0,
            LinkKind::Observer => 1,
            LinkKind::Job => 2,
            LinkKind::Notification => 3,
            LinkKind::Route => 4,
            LinkKind::Http => 5,
        }
}

/// A fájl nyelv-családja a fájl szerinti feloldáshoz (a kiterjesztéséből).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    /// JS / TS / Vue: az import-cél fájl-kulcsú (`resources/js/api/refunds.ts::requestRefund`).
    Js,
    Python,
    Go,
    Swift,
    Kotlin,
    /// PHP, Rust és minden más: a szimbólum-kulcs útja változatlan.
    Other,
}

fn family_of(path: &str) -> Family {
    let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension.to_ascii_lowercase().as_str() {
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "vue" => Family::Js,
        "py" => Family::Python,
        "go" => Family::Go,
        "swift" => Family::Swift,
        "kt" | "kts" => Family::Kotlin,
        _ => Family::Other,
    }
}

/// A (`/`-es) út mappája; mappa nélkül üres.
fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// A Python-fájl a pontozott modulnév-e (`pkg.util.helpers` ↔ `…/pkg/util/helpers.py` vagy `…/helpers/__init__.py`);
/// a relatív import kezdő pontjai nem számítanak.
fn is_python_module(path: &str, module: &str) -> bool {
    let wanted = module.trim_start_matches('.').replace('.', "/");
    let Some(stem) = path.strip_suffix(".py") else {
        return false;
    };
    let stem = stem.strip_suffix("/__init__").unwrap_or(stem);
    !wanted.is_empty() && (stem == wanted || stem.ends_with(&format!("/{wanted}")))
}

/// A Go-fájl mappája az importált csomag-e (`example.com/app/util` ↔ `…/app/util/x.go`): a mappa és az import-út
/// vége egyezik — domain-es modulnévnél elég az utolsó szegmens, anélkül (a `net/http` is ilyen) kettő kell.
fn is_go_package(path: &str, import: &str) -> bool {
    let dir: Vec<&str> = dir_of(path).split('/').filter(|s| !s.is_empty()).collect();
    let wanted: Vec<&str> = import.split('/').filter(|s| !s.is_empty()).collect();
    let common = dir
        .iter()
        .rev()
        .zip(wanted.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let domain = wanted.first().is_some_and(|first| first.contains('.'));
    let needed = if domain { 1 } else { 2 };
    wanted.len() >= 2 && common >= needed
}

/// Egy interfész / absztrakt hívásnál legfeljebb ennyi megvalósításra (és örökölt ősre) fut ki a gráf.
const MAX_VIA: usize = 6;

/// Az előre-irányú hívásgráf: CSR a hívottakra és a hívókra.
pub(crate) struct CallGraph {
    nodes: Vec<Node>,
    files: Vec<Box<str>>,
    /// Szimbólum-kulcs (`App\X::run`) → a definíció (azonos kulcsnál az első).
    keys: HashMap<String, NodeId>,
    /// `fwd_edges[fwd_offsets[n]..fwd_offsets[n + 1]]` a `n` hívottjai (hívási hely szerint rendezve).
    fwd_offsets: Vec<u32>,
    fwd_edges: Vec<Edge>,
    /// `back[back_offsets[n]..back_offsets[n + 1]]` a `n` hívói: (hívó, az él indexe a `fwd_edges`-ben).
    back_offsets: Vec<u32>,
    back: Vec<(NodeId, u32)>,
    /// A bekötés-élek többlet-adata (csak ahol van: string-nevű event, kifejezett regisztráció helye).
    wire_notes: HashMap<WireKey, WireNote>,
}

impl CallGraph {
    /// A gráf a fájlok gráfjaiból (út, gráf) — ugyanazok a bemenetek, mint a `CallerIndex::build`-é.
    pub(crate) fn build<'a>(graphs: impl IntoIterator<Item = (&'a str, &'a FileGraph)>) -> Self {
        let records: Vec<(&str, &FileGraph)> = graphs.into_iter().collect();
        let mut builder = Builder::new(&records);
        builder.add_definitions(&records);
        builder.add_calls(&records);
        builder.add_wiring(&records);
        builder.add_http(&records);
        builder.finish()
    }

    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub(crate) fn edge_count(&self) -> usize {
        self.fwd_edges.len()
    }

    pub(crate) fn node(&self, node: NodeId) -> &Node {
        &self.nodes[node.at()]
    }

    /// A gráfban szereplő fájlok száma (a `file` sorszámai ezen belül).
    pub(crate) fn file_count(&self) -> usize {
        self.files.len()
    }

    /// A fájl útja a sorszámából (ismeretlen / `Leaf`: üres).
    pub(crate) fn file(&self, index: u32) -> &str {
        self.files.get(index as usize).map_or("", |path| path)
    }

    pub(crate) fn node_file(&self, node: NodeId) -> &str {
        self.file(self.node(node).file)
    }

    /// A definíció csomópontja a szimbólum-kulcsából (`App\Models\User::save`, névtér nélkül `User::save`).
    pub(crate) fn node_of(&self, key: &str) -> Option<NodeId> {
        self.keys.get(key.trim_start_matches('\\')).copied()
    }

    /// Az összes csomópont azonosítója.
    pub(crate) fn ids(&self) -> impl Iterator<Item = NodeId> + use<> {
        let len = self.nodes.len() as u32;
        (0..len).map(NodeId)
    }

    /// A csomópont hívottjai (hívási hely szerint rendezve).
    pub(crate) fn callees(&self, node: NodeId) -> &[Edge] {
        let from = self.fwd_offsets[node.at()] as usize;
        let to = self.fwd_offsets[node.at() + 1] as usize;
        &self.fwd_edges[from..to]
    }

    /// A `from` csomópontból induló bekötés-él többlet-adata (string-nevű event, regisztráció helye), ha van.
    pub(crate) fn wire_note(&self, from: NodeId, edge: &Edge) -> Option<&WireNote> {
        self.wire_notes.get(&(from, edge.to, edge.call_site))
    }

    /// A csomópont hívói: (hívó, az él — `to` a csomópont maga).
    pub(crate) fn callers(&self, node: NodeId) -> impl Iterator<Item = (NodeId, &Edge)> {
        let from = self.back_offsets[node.at()] as usize;
        let to = self.back_offsets[node.at() + 1] as usize;
        self.back[from..to]
            .iter()
            .map(|&(caller, at)| (caller, &self.fwd_edges[at as usize]))
    }
}

/// Az építés közbeni állapot. A `'a` a bemeneti gráfok élettartama (a fájlonkénti hívó-térképek kölcsönzik).
struct Builder<'a> {
    nodes: Vec<Node>,
    /// A csomópontok típusa normalizálva (`app::x`), a `nodes`-szal párhuzamosan (csak az építés alatt él).
    owners: Vec<Option<String>>,
    files: Vec<Box<str>>,
    file_at: HashMap<&'a str, u32>,
    keys: HashMap<String, NodeId>,
    /// A fájlok útja `/`-rel és a nyelv-családjuk, a `files`-szal párhuzamosan (Windowson a gráf útjai `\`-esek).
    unix: Vec<String>,
    families: Vec<Family>,
    /// A fájl kulcsa a fájl-kulcsú célokban: JS-nél a `module` (a projekthez relatív út), különben a `/`-es út.
    file_keys: Vec<String>,
    /// Nem PHP: `fájl-kulcs::név` (modul-szintű függvény) és `fájl-kulcs::Osztály.név` → definíció.
    by_file: HashMap<String, NodeId>,
    /// Python / Go / Swift / Kotlin: név → a modul-szintű függvények (a fájlok közti feloldáshoz).
    module_fns: HashMap<String, Vec<NodeId>>,
    /// Az útvonal-csomópontok: (a route-fájl sorszáma, sor, címke) → csomópont.
    route_nodes: HashMap<(u32, u32, String), NodeId>,
    /// PHP: a kis-/nagybetűre érzéketlen kulcs → definíció.
    lower: HashMap<String, NodeId>,
    /// (normalizált típus, kisbetűs metódusnév) → a definíciók (a hierarchia-keresés célja).
    typed: HashMap<(String, String), Vec<NodeId>>,
    leaves: HashMap<(u8, String), NodeId>,
    /// Fájlonként: (konténer, nyers metódusnév) → definíció (a hívó azonosítása).
    locals: Vec<HashMap<(Option<&'a str>, &'a str), NodeId>>,
    categories: HashMap<&'static str, u8>,
    hierarchy: TypeHierarchy,
    shapes: DefShapes,
    wiring: PhpWiring,
    /// PHP: a metódusok osztály-visszatérései (a láncolt hívások fogadó-típusához).
    returns: ReturnTable,
    /// PHP: a nem publikus metódusok definíciói (`true`: privát, `false`: védett).
    restricted: HashMap<NodeId, bool>,
    raw: Vec<(NodeId, Edge)>,
    wire_notes: HashMap<WireKey, WireNote>,
}

/// PHP-ban a névvel hívott, feloldatlan metódushívás-e (`$order->cancel()`): a fogadó ismeretlen típusú.
fn php_name_only(call: &Call) -> bool {
    call.resolved.is_none()
        && call.on.as_deref().is_some_and(|on| on != "this")
        && matches!(call.kind.as_str(), "method_call" | "nullsafe_method_call")
        && !call.target.is_empty()
        && call.target.chars().all(|c| c.is_alphanumeric() || c == '_')
}

impl<'a> Builder<'a> {
    fn new(records: &[(&'a str, &'a FileGraph)]) -> Self {
        Self {
            nodes: Vec::new(),
            owners: Vec::new(),
            files: records.iter().map(|&(path, _)| Box::from(path)).collect(),
            file_at: records
                .iter()
                .enumerate()
                .map(|(at, &(path, _))| (path, at as u32))
                .collect(),
            keys: HashMap::new(),
            unix: records
                .iter()
                .map(|&(path, _)| path.replace('\\', "/"))
                .collect(),
            families: records.iter().map(|&(path, _)| family_of(path)).collect(),
            file_keys: records
                .iter()
                .map(|&(path, graph)| graph.module.as_deref().unwrap_or(path).replace('\\', "/"))
                .collect(),
            by_file: HashMap::new(),
            module_fns: HashMap::new(),
            route_nodes: HashMap::new(),
            lower: HashMap::new(),
            typed: HashMap::new(),
            leaves: HashMap::new(),
            locals: records.iter().map(|_| HashMap::new()).collect(),
            categories: KNOWN_CATEGORIES
                .iter()
                .enumerate()
                .map(|(at, &name)| (name, at as u8))
                .collect(),
            hierarchy: TypeHierarchy::from_graphs(records.iter().map(|(_, graph)| *graph)),
            shapes: DefShapes::from_graphs(records.iter().copied(), None),
            // Laravel-drótozás (event → figyelő, observer, job, route → akció); a `CallerIndex`-szel közös, drága
            // rész: csak a gráf kérésekor épül
            wiring: PhpWiring::build(records),
            returns: ReturnTable::build(records),
            restricted: HashMap::new(),
            raw: Vec::new(),
            wire_notes: HashMap::new(),
        }
    }

    fn category(&self, name: &str) -> u8 {
        self.categories.get(name).copied().unwrap_or(OTHER_CATEGORY)
    }

    fn add_definitions(&mut self, records: &[(&'a str, &'a FileGraph)]) {
        for (fi, &(path, graph)) in records.iter().enumerate() {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            let test_file = is_test_path(path);
            let php = path.ends_with(".php");
            let interfaces: HashSet<&str> = graph
                .containers
                .iter()
                .filter(|c| matches!(c.kind.as_str(), "interface" | "protocol"))
                .map(|c| c.name.as_str())
                .collect();
            // a fájl-szintű konténerek (JS modul, Vue komponens; Python / Go / Swift / Kotlin: a fájl neve)
            let modules: HashSet<&str> = graph
                .containers
                .iter()
                .filter(|c| matches!(c.kind.as_str(), "module" | "component"))
                .map(|c| c.name.as_str())
                .collect();
            let family = self.families[fi];
            for method in &graph.methods {
                let name = plain_name(&method.name);
                let container = method.container.as_deref().map(plain_name);
                let mut flags = 0;
                let abstract_like = method.is_abstract
                    || method
                        .container
                        .as_deref()
                        .is_some_and(|c| interfaces.contains(c));
                if abstract_like {
                    flags |= FLAG_ABSTRACT;
                }
                if test_file || method.kind.as_deref() == Some("test") {
                    flags |= FLAG_TEST;
                }
                if method.is_static {
                    flags |= FLAG_STATIC;
                }
                let id = NodeId(self.nodes.len() as u32);
                match method.visibility.as_deref() {
                    Some("private") if php => {
                        self.restricted.insert(id, true);
                    }
                    Some("protected") if php => {
                        self.restricted.insert(id, false);
                    }
                    _ => {}
                }
                self.nodes.push(Node {
                    kind: NodeKind::Def,
                    file: fi as u32,
                    container: container.map(Box::from),
                    name: Box::from(name),
                    line: method.line,
                    end_line: method.end_line.unwrap_or(method.line),
                    flags,
                    category: 0,
                });
                let key = symbol_key(namespace, container, name);
                if php {
                    self.lower.entry(key.to_ascii_lowercase()).or_insert(id);
                }
                let owner = container.map(|c| normalize_type(&symbol_key(namespace, None, c)));
                if let Some(owner) = &owner {
                    self.typed
                        .entry((owner.clone(), name.to_ascii_lowercase()))
                        .or_default()
                        .push(id);
                }
                self.owners.push(owner);
                self.keys.entry(key).or_insert(id);
                if family != Family::Other {
                    let top = method
                        .container
                        .as_deref()
                        .is_none_or(|c| modules.contains(c));
                    let file_key = &self.file_keys[fi];
                    let key = match container {
                        Some(container) if !top => format!("{file_key}::{container}.{name}"),
                        _ => format!("{file_key}::{name}"),
                    };
                    // az osztály-metódus fájl-kulcsa csak a JS import-céljaihoz kell
                    if top || family == Family::Js {
                        self.by_file.entry(key).or_insert(id);
                    }
                    if top && family != Family::Js {
                        self.module_fns.entry(name.to_owned()).or_default().push(id);
                    }
                }
                self.locals[fi]
                    .entry((method.container.as_deref(), method.name.as_str()))
                    .or_insert(id);
            }
        }
    }

    /// A hívó csomópontja; ha a fájl nem definiálja (`__top__`, ismeretlen), fájlonként egy szintetikus csomópont.
    fn caller(
        &mut self,
        fi: usize,
        container: Option<&'a str>,
        name: &'a str,
        line: u32,
    ) -> NodeId {
        if let Some(&id) = self.locals[fi].get(&(container, name)) {
            return id;
        }
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            kind: NodeKind::Def,
            file: fi as u32,
            container: container.map(|c| Box::from(plain_name(c))),
            name: Box::from(plain_name(name)),
            line,
            end_line: line,
            flags: FLAG_SYNTHETIC,
            category: 0,
        });
        self.owners.push(None);
        self.locals[fi].insert((container, name), id);
        id
    }

    fn leaf(&mut self, category: u8, text: &str) -> NodeId {
        if let Some(&id) = self.leaves.get(&(category, text.to_owned())) {
            return id;
        }
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            kind: NodeKind::Leaf,
            file: u32::MAX,
            container: None,
            name: Box::from(text),
            line: 0,
            end_line: 0,
            flags: 0,
            category,
        });
        self.owners.push(None);
        self.leaves.insert((category, text.to_owned()), id);
        id
    }

    /// Pontos kulcs a definíciókra (PHP: kis-/nagybetű-függetlenül is).
    fn exact(&self, key: &str, php: bool) -> Option<NodeId> {
        let key = key.trim_start_matches('\\');
        self.keys.get(key).copied().or_else(|| {
            php.then(|| self.lower.get(&key.to_ascii_lowercase()).copied())
                .flatten()
        })
    }

    /// Az első definíció a (normalizált típus, kisbetűs metódus) párra.
    fn typed_first(&self, ty: &str, method: &str) -> Option<NodeId> {
        self.typed
            .get(&(ty.to_owned(), method.to_owned()))
            .and_then(|ids| ids.first().copied())
    }

    /// A `ty` (normalizált típus) `method` metódusának megvalósításai a leszármazottakban.
    fn implementers(&self, ty: &str, method: &str) -> Vec<NodeId> {
        self.hierarchy
            .implementers(ty, method)
            .into_iter()
            .filter_map(|key| self.typed_first(&key, method))
            .take(MAX_VIA)
            .collect()
    }

    /// A rokon típusok (ős; nem felülíró leszármazott) azon definíciói, amelyek a metódust adják.
    fn related(&self, ty: &str, method: &str) -> Vec<NodeId> {
        self.hierarchy
            .related(ty, method)
            .into_iter()
            .filter_map(|(key, _)| self.typed_first(&key, method))
            .take(MAX_VIA)
            .collect()
    }

    /// A névvel hívott PHP-metódus jelöltjei: a nevet pontosan egy osztálycsalád deklarálja, a családban nincs
    /// `__call`, és a név nem közhelyes (a `CallerIndex` `≈` előléptetésének megfelelője).
    ///
    /// A `caller` a hívó osztály (normalizált típus): a privát metódust csak a saját osztály (és a trait-et használó),
    /// a védettet csak a család hívhatja — kívülről a név szerinti találgatás nem jelölt.
    fn guess(&self, name: &str, caller: Option<&str>) -> Vec<NodeId> {
        if is_common(name) {
            return Vec::new();
        }
        let declarers: Vec<&str> = self
            .shapes
            .declarers(name)
            .into_iter()
            .filter(|key| self.visible(key, caller))
            .collect();
        let Some((owner, _)) = declarers.first().and_then(|key| split_target(key)) else {
            return Vec::new();
        };
        let family = self.hierarchy.family(&owner);
        let inside = |key: &str| {
            split_target(key)
                .is_some_and(|(ty, _)| family.iter().any(|member| same_type(&ty, member)))
        };
        if declarers.len() > MAX_VIA
            || !declarers.iter().all(|key| inside(key))
            || self.shapes.declarers("__call").into_iter().any(inside)
        {
            return Vec::new();
        }
        declarers
            .iter()
            .filter_map(|key| self.keys.get(*key).copied())
            .collect()
    }

    /// A `key` definíció hívható-e a `caller` osztályból (a nem publikus metódus láthatósága).
    fn visible(&self, key: &str, caller: Option<&str>) -> bool {
        let Some(&id) = self.keys.get(key) else {
            return true;
        };
        let Some(&private) = self.restricted.get(&id) else {
            return true;
        };
        let (Some(owner), Some(caller)) = (self.owners[id.at()].as_deref(), caller) else {
            return false;
        };
        if same_type(owner, caller) {
            return true;
        }
        if private {
            // csak a trait-használat: a trait a hívó őse
            self.hierarchy
                .ancestors(caller)
                .iter()
                .any(|(ancestor, _)| same_type(ancestor, owner))
        } else {
            self.hierarchy
                .family(caller)
                .iter()
                .any(|member| same_type(member, owner))
        }
    }

    /// A pontos találat; absztrakt / interfész metódusnál a megvalósításai is (`Via`).
    fn with_implementers(&self, id: NodeId) -> Vec<(NodeId, Certainty)> {
        let mut out = vec![(id, Certainty::Certain)];
        if self.nodes[id.at()].has(FLAG_ABSTRACT)
            && let Some(owner) = &self.owners[id.at()]
        {
            let method = self.nodes[id.at()].name.to_ascii_lowercase();
            out.extend(
                self.implementers(owner, &method)
                    .into_iter()
                    .filter(|&other| other != id)
                    .map(|other| (other, Certainty::Via)),
            );
        }
        out
    }

    /// Egy hívás feloldott céljai; üres: nincs, a cél `Leaf`.
    fn resolve(
        &self,
        ns: &str,
        call: &Call,
        php: bool,
        fi: usize,
        graph: &FileGraph,
    ) -> Vec<(NodeId, Certainty)> {
        let target = call
            .resolved
            .as_deref()
            .unwrap_or(&call.target)
            .trim_start_matches('\\');
        // Rust `x.név()` ismeretlen fogadóval, PHP `$order->név()`: csak a név ismert
        let bare = target
            .strip_prefix(UNKNOWN_RECEIVER)
            .or_else(|| (php && php_name_only(call)).then_some(target));
        if let Some(name) = bare {
            // a találgatás csak PHP-ban (a `CallerIndex` `≈` szakaszának megfelelője)
            let caller = call
                .container
                .as_deref()
                .map(|container| normalize_type(&symbol_key(ns, None, plain_name(container))));
            return if php {
                self.guess(name, caller.as_deref())
                    .into_iter()
                    .map(|id| (id, Certainty::Guess))
                    .collect()
            } else {
                Vec::new()
            };
        }
        // `$this->m()` (a frontend `on`-ja `this`): a hívó típusának (vagy öröklött ősének) metódusa
        if php
            && call.resolved.is_none()
            && matches!(call.on.as_deref(), None | Some("this"))
            && call.kind == "method_call"
            && let Some(container) = call.container.as_deref()
        {
            let container = plain_name(container);
            if let Some(id) = self.exact(&symbol_key(ns, Some(container), &call.target), php) {
                return self.with_implementers(id);
            }
            let owner = normalize_type(&symbol_key(ns, None, container));
            let method = call.target.to_ascii_lowercase();
            return self
                .related(&owner, &method)
                .into_iter()
                .map(|id| (id, Certainty::Via))
                .collect();
        }
        // a feloldatlan belső segédfüggvény a hívó konténerében
        let mut found = None;
        if call.resolved.is_none() && call.category == "internal_helper" {
            let container = call.container.as_deref().map(plain_name);
            found = self.exact(&symbol_key(ns, container, &call.target), php);
        }
        if let Some(id) = found.or_else(|| self.exact(target, php)) {
            return self.with_implementers(id);
        }
        if let Some(id) = self.file_target(fi, graph, call, target) {
            return vec![(id, Certainty::Certain)];
        }
        let Some((ty, method)) = split_target(target) else {
            return Vec::new();
        };
        if let Some(id) = self.typed_first(&ty, &method) {
            return self.with_implementers(id);
        }
        self.related(&ty, &method)
            .into_iter()
            .map(|id| (id, Certainty::Via))
            .collect()
    }

    /// A nem PHP hívás fájl szerinti célja. Feloldott célnál a JS / TS / Vue fájl-kulcs (`rel/út.ts::név`,
    /// `…::Osztály.név`, a névtér-import `…::ns.név`-je, `new` esetén a konstruktor); feloldatlannál a hívó fájljának
    /// modul-szintű függvénye, majd Pythonban az import modulja, Góban a saját vagy az importált csomag mappája,
    /// Swiftben / Kotlinban az egyetlen ilyen nevű globális függvény. Több jelölt: nincs találat.
    fn file_target(
        &self,
        fi: usize,
        graph: &FileGraph,
        call: &Call,
        target: &str,
    ) -> Option<NodeId> {
        let family = self.families[fi];
        if family == Family::Other {
            return None;
        }
        if call.resolved.is_some() {
            let (file, name) = target.rsplit_once("::")?;
            if family != Family::Js || !file.contains('.') {
                return None;
            }
            let file = file.replace('\\', "/");
            let key = |name: &str| self.by_file.get(&format!("{file}::{name}")).copied();
            if call.kind == "new" {
                return key(&format!("{name}.constructor"));
            }
            return key(name).or_else(|| {
                // `import * as lib` → `lib.sum`; `useStore().send` → a modul `send` függvénye
                let (head, last) = name.rsplit_once('.')?;
                let namespace = graph
                    .imports
                    .get(head)
                    .is_some_and(|full| full.ends_with("::*"));
                (namespace || head.ends_with("()"))
                    .then(|| key(last))
                    .flatten()
            });
        }
        let name = call.target.as_str();
        let here = self.unix[fi].as_str();
        match call.kind.as_str() {
            "func_call" => {
                let own = format!("{}::{name}", self.file_keys[fi]);
                if let Some(&id) = self.by_file.get(&own) {
                    return Some(id);
                }
                match family {
                    Family::Python => {
                        // `from pkg.util.helpers import slug` → `pkg.util.helpers.slug`
                        let (module, function) = graph.imports.get(name)?.rsplit_once('.')?;
                        self.module_fn(function, |path| is_python_module(path, module))
                    }
                    Family::Go => self.module_fn(name, |path| {
                        path.ends_with(".go") && dir_of(path) == dir_of(here)
                    }),
                    Family::Swift => self.module_fn(name, |path| path.ends_with(".swift")),
                    Family::Kotlin => {
                        self.module_fn(name, |path| family_of(path) == Family::Kotlin)
                    }
                    Family::Js | Family::Other => None,
                }
            }
            "method_call" => {
                let (head, function) = name.rsplit_once('.')?;
                let import = graph.imports.get(head)?;
                match family {
                    Family::Python => {
                        self.module_fn(function, |path| is_python_module(path, import))
                    }
                    Family::Go => self.module_fn(function, |path| {
                        path.ends_with(".go") && is_go_package(path, import)
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// A `name` nevű modul-szintű függvény, ha pontosan egy olyan fájlban van, amelyre a `fits` igaz.
    fn module_fn(&self, name: &str, fits: impl Fn(&str) -> bool) -> Option<NodeId> {
        let mut found = None;
        for &id in self.module_fns.get(name)? {
            if fits(self.unix[self.nodes[id.at()].file as usize].as_str()) {
                if found.is_some() {
                    return None;
                }
                found = Some(id);
            }
        }
        found
    }

    /// Az útvonal csomópontja (`POST /api/refunds` a route-fájl sorában): a kliens-oldali kérés ide mutat, innen
    /// megy tovább az él a controller-akcióra. Szintetikus (nincs definíciója), route-onként egy.
    fn route_node(&mut self, fi: u32, line: u32, label: &str) -> NodeId {
        let key = (fi, line, label.to_owned());
        if let Some(&id) = self.route_nodes.get(&key) {
            return id;
        }
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            kind: NodeKind::Def,
            file: fi,
            container: None,
            name: Box::from(label),
            line,
            end_line: line,
            flags: FLAG_SYNTHETIC,
            category: 0,
        });
        self.owners.push(None);
        self.route_nodes.insert(key, id);
        id
    }

    fn push(
        &mut self,
        from: NodeId,
        to: NodeId,
        site: (u32, u32),
        certainty: Certainty,
        category: u8,
    ) {
        self.raw.push((
            from,
            Edge {
                to,
                call_site: site,
                certainty,
                category,
            },
        ));
    }

    fn add_calls(&mut self, records: &[(&'a str, &'a FileGraph)]) {
        for (fi, &(path, graph)) in records.iter().enumerate() {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            let php = path.ends_with(".php");
            for call in &graph.calls {
                // stíluslap / dokumentum hivatkozás, nem hívás
                if category_language(&call.category).is_some() {
                    continue;
                }
                let from = self.caller(
                    fi,
                    call.container.as_deref(),
                    call.caller.as_deref().unwrap_or("__top__"),
                    call.line,
                );
                let category = self.category(&call.category);
                let site = (fi as u32, call.line);
                // PHP: a láncolt hívás (`X::make()->id()->push()`) célja a visszatérési típusokból, mint a `CallerIndex`-ben
                let chained = php
                    .then(|| self.returns.chain_target(&self.hierarchy, call))
                    .flatten();
                // PHP: az Eloquent scope-hívás (`Shelf::query()->stocked()` → `scopeStocked`), mint a `CallerIndex`-ben
                let scope = (php && chained.is_none())
                    .then(|| self.wiring.scope_target(path, call))
                    .flatten()
                    .and_then(|key| self.exact(&key, true));
                let patched;
                let call = match chained {
                    Some(target) => {
                        patched = Call {
                            resolved: Some(target),
                            ..call.clone()
                        };
                        &patched
                    }
                    None => call,
                };
                let found = match scope {
                    Some(id) => vec![(id, Certainty::Certain)],
                    None => self.resolve(namespace, call, php, fi, graph),
                };
                if found.is_empty() {
                    let target = call.resolved.as_deref().unwrap_or(&call.target);
                    let text = if php && php_name_only(call) {
                        format!("{UNKNOWN_RECEIVER}{target}")
                    } else {
                        target.trim_start_matches('\\').to_owned()
                    };
                    let to = self.leaf(category, &text);
                    self.push(from, to, site, Certainty::Certain, category);
                    continue;
                }
                for (to, certainty) in found {
                    self.push(from, to, site, certainty, category);
                }
            }
        }
    }

    /// A keretrendszer által hívott célok: a kiváltó hely `Via` éllel hívja őket.
    fn add_wiring(&mut self, records: &[(&'a str, &'a FileGraph)]) {
        let links = self.wiring.links().to_vec();
        for link in &links {
            // a kliens-oldali kérés az útvonal-csomópontján át köt (`add_http`)
            if link.kind == LinkKind::Http {
                continue;
            }
            let Some((fi, from)) = self.link_caller(records, link) else {
                continue;
            };
            let Some(to) = self.exact(&link.target, true) else {
                continue;
            };
            // az event-figyelő, amelyet csak a `handle(Event $e)` típus-jelzés köt, és nem a `app/Listeners`
            // auto-felismerési mappában van, nem biztos (a Laravel nem veszi fel): találgatás; a `order.*` mintára
            // illesztett string-nevű event is találgatás
            let listener = (link.kind == LinkKind::Event)
                .then(|| self.listener_of(link))
                .flatten()
                .cloned();
            let certainty = if link.kind == LinkKind::Event
                && (link.subject.contains('*')
                    || self.undiscovered_listener(link, listener.as_ref()))
            {
                Certainty::Guess
            } else {
                Certainty::Via
            };
            let site = (fi, link.line);
            let registered = listener
                .as_ref()
                .and_then(|l| l.registered.as_ref())
                .and_then(|(file, line)| Some((*self.file_at.get(file.as_str())?, *line)));
            if registered.is_some() || link.event_name.is_some() {
                self.wire_notes.insert(
                    (from, to, site),
                    WireNote {
                        event: link.event_name.as_deref().map(Box::from),
                        registered,
                    },
                );
            }
            self.push(from, to, site, certainty, wire_category(link.kind));
        }
    }

    /// A link hívó csomópontja és fájljának sorszáma: a hívó metódus, különben a fájl `__top__`-ja.
    fn link_caller(
        &mut self,
        records: &[(&'a str, &'a FileGraph)],
        link: &Link,
    ) -> Option<(u32, NodeId)> {
        let fi = *self.file_at.get(link.file.as_str())?;
        let graph: &'a FileGraph = records[fi as usize].1;
        let found = graph
            .methods
            .iter()
            .find(|m| m.container == link.container && m.name == link.caller);
        let from = match found {
            Some(method) => self.caller(
                fi as usize,
                method.container.as_deref(),
                &method.name,
                link.line,
            ),
            None => self.caller(fi as usize, None, "__top__", link.line),
        };
        Some((fi, from))
    }

    /// A kliens-oldali HTTP-kérések (JS / Vue `axios.post('/api/refunds')`): a kérés függvénye → az útvonal
    /// csomópontja → a controller-akció. A biztos egyezés (ige + teljes URI) biztos él, a többi találgatás (`?`).
    fn add_http(&mut self, records: &[(&'a str, &'a FileGraph)]) {
        let links = self.wiring.http_links().to_vec();
        let category = wire_category(LinkKind::Http);
        for http in &links {
            let Some((fi, from)) = self.link_caller(records, &http.link) else {
                continue;
            };
            let Some(to) = self.exact(&http.link.target, true) else {
                continue;
            };
            let Some(&route_fi) = self.file_at.get(http.route_file.as_str()) else {
                continue;
            };
            let route = self.route_node(route_fi, http.route_line, &http.link.subject);
            let certainty = if http.unsure {
                Certainty::Guess
            } else {
                Certainty::Certain
            };
            self.push(from, route, (fi, http.link.line), certainty, category);
            self.push(
                route,
                to,
                (route_fi, http.route_line),
                Certainty::Certain,
                category,
            );
        }
    }

    /// A link figyelője (azonos event-minta és cél).
    fn listener_of(&self, link: &Link) -> Option<&Listener> {
        self.wiring.listeners().iter().find(|l| {
            l.event == link.subject && format!("{}::{}", l.class, l.method) == link.target
        })
    }

    /// A link célja olyan figyelő-e, amelyet csak a típus-jelzés (`handle(Event $e)`) fedez fel, és a fájlja nem az
    /// `app/Listeners` alatt van (se kifejezett `Event::listen` / `$listen` regisztráció).
    fn undiscovered_listener(&self, link: &Link, listener: Option<&Listener>) -> bool {
        let Some(listener) = listener else {
            return false;
        };
        if !listener.via.ends_with(')') {
            return false;
        }
        let Some(&id) = self.keys.get(link.target.as_str()) else {
            return false;
        };
        let path = self.files[self.nodes[id.at()].file as usize].replace('\\', "/");
        !(path.contains("/app/Listeners/") || path.starts_with("app/Listeners/"))
    }

    fn finish(mut self) -> CallGraph {
        let count = self.nodes.len();
        // hívó, hívási hely, cél szerint; azonos (hívó, cél, hely) közül az erősebb bizonyosság marad
        self.raw
            .sort_by_key(|(from, edge)| (*from, edge.call_site, edge.to, edge.certainty));
        self.raw
            .dedup_by(|b, a| a.0 == b.0 && a.1.to == b.1.to && a.1.call_site == b.1.call_site);
        let mut fwd_offsets = vec![0u32; count + 1];
        for (from, _) in &self.raw {
            fwd_offsets[from.at() + 1] += 1;
        }
        for at in 0..count {
            fwd_offsets[at + 1] += fwd_offsets[at];
        }
        let fwd_edges: Vec<Edge> = self.raw.iter().map(|(_, edge)| *edge).collect();
        let mut back_offsets = vec![0u32; count + 1];
        for edge in &fwd_edges {
            back_offsets[edge.to.at() + 1] += 1;
        }
        for at in 0..count {
            back_offsets[at + 1] += back_offsets[at];
        }
        let mut cursor = back_offsets.clone();
        let mut back = vec![(NodeId(0), 0u32); fwd_edges.len()];
        for (index, (from, edge)) in self.raw.iter().enumerate() {
            let slot = &mut cursor[edge.to.at()];
            back[*slot as usize] = (*from, index as u32);
            *slot += 1;
        }
        CallGraph {
            nodes: self.nodes,
            files: self.files,
            keys: self.keys,
            fwd_offsets,
            fwd_edges,
            back_offsets,
            back,
            wire_notes: self.wire_notes,
        }
    }
}
