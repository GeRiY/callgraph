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

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use crate::index::{
    DefShapes, Link, LinkKind, Listener, PhpWiring, ReturnTable, TypeHierarchy, UNKNOWN_RECEIVER,
    is_common, normalize_type, plain_name, same_type, split_target, symbol_key,
};
use crate::locate::rank::is_test_path;
use crate::model::{Call, FileGraph, KNOWN_CATEGORIES, category_language};
use crate::uses::config::ConfigFile;

/// Egy csomópont száma (definíció vagy `Leaf`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub(crate) struct NodeId(pub u32);

impl NodeId {
    fn at(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum NodeKind {
    /// A projektben definiált metódus / függvény.
    Def,
    /// Feloldatlan vagy külső cél (a `name` a cél szövege, a `category` a hívás kategóriája).
    Leaf,
}

/// Az él bizonyossága; a sorrend erősségi (a duplikátumoknál az erősebb marad).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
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
/// Futtatható teszt a neve ellenére: `#[Test]` attribútumú PHP-metódus (a név nem `test…`-tel kezdődik).
pub(crate) const FLAG_ATTR_TEST: u8 = 16;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Edge {
    pub to: NodeId,
    /// A hívási hely: (fájl sorszáma, sor).
    pub call_site: (u32, u32),
    pub certainty: Certainty,
    /// Kategória-index (`category_name`).
    pub category: u8,
    /// A hívás ciklus törzsében áll (`Call::in_loop`): iterációnként fut. A 16 bájtba belefér.
    pub in_loop: bool,
    /// A ciklus bizonytalan (`LoopFact::unsure`: ismeretlen metódus soronkénti closure-je): a jel `×loop?`. Csak
    /// `in_loop` mellett igaz. Ez is belefér a 16 bájtba.
    pub loop_guess: bool,
    /// Hivatkozás, nem hívás (`Call::is_reference`: `Foo::bar(...)`, `[Foo::class, 'bar']`): a hívó nem feltétlenül
    /// hívja meg; az `impact` a tesztet `via reference`-ként jelöli.
    pub reference: bool,
}

/// Egy bekötés-él (event → figyelő) többlet-adata, amely nem fér az `Edge` 16 bájtjába.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct WireNote {
    /// String-nevű event kiváltott neve (`order.archived`); osztály-event esetén `None`.
    pub event: Option<Box<str>>,
    /// A figyelő kifejezett regisztrációjának helye: (fájl sorszáma, sor); auto-felismert figyelőnél `None`.
    pub registered: Option<(u32, u32)>,
    /// A szolgáltató bekötése, amely az interfész-hívást erre az élre szűkítette: (fájl sorszáma, sor).
    pub binding: Option<(u32, u32)>,
    /// A bekötés futásidőben választ (closure / több szolgáltató): 0 nem, 1 closure, 2 egyéb.
    pub runtime: u8,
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

/// Egy dinamikus hívásból legfeljebb ennyi találgatott él indul (konfig-térkép, metódusnév-előtag).
const MAX_DYNAMIC: usize = 12;

/// A dinamikus metódusnév szöveges előtagja: `$this->{'on' . ucfirst($e)}` → `on` (a `"on{$e}"` alak is); más
/// fogadónál, előtag nélkül `None`.
fn this_prefix(target: &str) -> Option<&str> {
    let rest = target.strip_prefix("$this->{")?.trim_start();
    let quote = rest.chars().next().filter(|&c| matches!(c, '\'' | '"'))?;
    let rest = &rest[1..];
    let end = rest.find([quote, '{', '$'])?;
    let prefix = &rest[..end];
    let named = !prefix.is_empty()
        && prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    named.then_some(prefix)
}

/// Pontozott konfig-kulcs a string-literálból: `workflow.actions.` → (`workflow`, [`actions`]); a záró pont (a
/// `'a.b.' . $x` összefűzés bal oldala) nem számít. Nem kulcs-alak: `None`.
fn config_key(text: &str) -> Option<(&str, Vec<String>)> {
    let mut parts = text.trim_end_matches('.').split('.');
    let name = parts.next()?;
    let path: Vec<String> = parts.map(str::to_owned).collect();
    let segment = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    (segment(name) && path.iter().all(|part| segment(part.as_str()))).then_some((name, path))
}

/// Konfig-olvasás-e a hívás: `config('a.b')`, `Config::get('a.b')`, `config()->get(..)`.
pub(crate) fn is_config_read(call: &Call) -> bool {
    match call.kind.as_str() {
        "func_call" => call.target.eq_ignore_ascii_case("config"),
        "static_call" => call
            .target
            .rsplit_once("::")
            .is_some_and(|(class, _)| class.rsplit('\\').next() == Some("Config")),
        _ => false,
    }
}

/// A konstans-érték szövegében álló osztály-célok: `X::class` (→ `handle` / `__invoke`) és `'Osztály@metódus'`.
/// Az osztálynév nyersen (ahogy a forrásban áll); a metódus `None`, ha a szöveg nem nevezi meg.
fn class_targets(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let class_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '\\';
    // `X::class`
    for (at, _) in text.match_indices("::class") {
        let head = &text[..at];
        let start = head
            .char_indices()
            .rev()
            .take_while(|&(_, c)| class_char(c))
            .last()
            .map_or(at, |(index, _)| index);
        let class = &head[start..];
        if !class.is_empty() && !matches!(class, "self" | "static" | "parent") {
            out.push((class.to_owned(), None));
        }
    }
    // `'App\\X@run'`
    for literal in text.split(['\'', '"']) {
        if let Some((class, method)) = literal.split_once('@')
            && !class.is_empty()
            && class.chars().all(class_char)
            && !method.is_empty()
            && method
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            out.push((class.replace("\\\\", "\\"), Some(method.to_owned())));
        }
    }
    out
}

/// Az előre-irányú hívásgráf: CSR a hívottakra és a hívókra. A serde-alakja a `.callgraph/calls.bin` tartalma
/// (`crate::graph::persist`): a mezők változása új buildet jelent, ami a tárolt gráfot érvényteleníti.
#[derive(serde::Serialize, serde::Deserialize)]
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
    /// A bekötés-élek többlet-adata (csak ahol van: string-nevű event, kifejezett regisztráció helye, a szolgáltató-
    /// bekötés, amely az interfész-hívást szűkítette).
    wire_notes: HashMap<WireKey, WireNote>,
    /// Reláción át írt modell az élen (`HasMany::create` → `App\Models\User`), a hatás-címkéhez.
    write_models: HashMap<WireKey, String>,
}

impl CallGraph {
    /// A gráf a fájlok gráfjaiból (út, gráf) — ugyanazok a bemenetek, mint a `CallerIndex::build`-é.
    pub(crate) fn build<'a>(graphs: impl IntoIterator<Item = (&'a str, &'a FileGraph)>) -> Self {
        let records: Vec<(&str, &FileGraph)> = graphs.into_iter().collect();
        let mut builder = Builder::new(&records);
        builder.add_definitions(&records);
        builder.add_calls(&records);
        builder.add_lazy_reads(&records);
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
    /// A reláció-lekérdezésen hívott író él célmodellje (`write_models`).
    pub(crate) fn write_model(&self, from: NodeId, edge: &Edge) -> Option<&str> {
        self.write_models
            .get(&(from, edge.to, edge.call_site))
            .map(String::as_str)
    }

    /// A szolgáltató-bekötés helye az élen: `AppServiceProvider L23`, ha az interfész-hívás a bekötés miatt szűkült.
    pub(crate) fn binding_text(&self, from: NodeId, edge: &Edge) -> Option<String> {
        let (file, line) = self.wire_note(from, edge)?.binding?;
        Some(crate::index::provider_label(self.file(file), line))
    }

    /// A bekötés futásidőben választ-e (`WireNote::runtime`): 0 nem, 1 closure, 2 egyéb.
    pub(crate) fn binding_runtime(&self, from: NodeId, edge: &Edge) -> u8 {
        self.wire_note(from, edge).map_or(0, |note| note.runtime)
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
    /// JS / TS / Vue composable: `fájl-kulcs::useX.alias` → `fájl-kulcs::useX.belső` (a `return { alias: belső }`).
    member_aliases: HashMap<String, String>,
    /// JS / TS / Vue: a fájl-kulcs kiterjesztés nélküli utolsó szegmense → (kiterjesztés nélküli kulcs, fájl-kulcs);
    /// a feloldatlan alias-os import (`@/composables/useX`) egyetlen fájljához.
    js_stems: HashMap<String, Vec<(String, String)>>,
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
    write_models: HashMap<WireKey, String>,
    /// Az éppen felvett hívás ciklusban áll-e: a `push` ezt írja az élre.
    in_loop: bool,
    /// Az éppen felvett hívás ciklusa bizonytalan-e (`Edge::loop_guess`).
    loop_guess: bool,
    /// Az éppen felvett hívás hivatkozás-e (`Edge::reference`).
    reference: bool,
    /// A `config/<név>.php` fájlok a rekordok közt: név → a fájlok sorszámai (az első dinamikus hívásnál épül).
    config_index: Option<HashMap<String, Vec<usize>>>,
    /// A beolvasott konfig-fájlok a fájl sorszáma szerint (`None`: nem olvasható).
    configs: HashMap<usize, Option<ConfigFile>>,
    /// Az éppen feloldott hívás interfész-hívása a szolgáltató-bekötés szerint egyetlen megvalósításra szűkült:
    /// (a megvalósítás, a bekötés sorszáma a `wiring.bindings()`-ben). A `resolve` állítja, az `add_calls` olvassa.
    bound: Cell<Option<(NodeId, usize)>>,
    /// Az éppen feloldott hívás futásidőben választott bekötés szerinti (`?`) megvalósításai:
    /// (a megvalósítás, a bekötés sorszáma, a `WireNote::runtime` értéke).
    runtime: RefCell<Vec<(NodeId, usize, u8)>>,
}

/// A fájlban nyersen álló osztálynév teljes neve: a vezető `\\` globális, különben az import (az első szegmens
/// szerint), végül a fájl névtere.
fn resolve_class(graph: &FileGraph, namespace: &str, class: &str) -> String {
    if let Some(global) = class.strip_prefix('\\') {
        return global.to_owned();
    }
    let (head, rest) = class.split_once('\\').unwrap_or((class, ""));
    match graph.imports.get(head) {
        Some(full) if rest.is_empty() => full.trim_start_matches('\\').to_owned(),
        Some(full) => format!("{}\\{rest}", full.trim_start_matches('\\')),
        None if namespace.is_empty() => class.to_owned(),
        None => format!("{namespace}\\{class}"),
    }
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
            member_aliases: HashMap::new(),
            js_stems: HashMap::new(),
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
            write_models: HashMap::new(),
            in_loop: false,
            loop_guess: false,
            reference: false,
            config_index: None,
            configs: HashMap::new(),
            bound: Cell::new(None),
            runtime: RefCell::new(Vec::new()),
        }
    }

    fn category(&self, name: &str) -> u8 {
        self.categories.get(name).copied().unwrap_or(OTHER_CATEGORY)
    }

    fn add_definitions(&mut self, records: &[(&'a str, &'a FileGraph)]) {
        for (fi, &(path, graph)) in records.iter().enumerate() {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            let test_file = is_test_path(path);
            let php = crate::lang::filetype::is_php_path(path);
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
            if family == Family::Js {
                self.add_js_file(fi);
                self.add_member_aliases(fi, graph);
            }
            // `#[Test]` attribútumú metódusok (container, név, sor): a tesztfájlban a név nélkül is futtathatók
            let attr_tests: HashSet<(Option<&str>, &str, u32)> = graph
                .attributes
                .iter()
                .filter(|s| {
                    s.kind == "method" && s.attributes.iter().any(crate::model::is_test_attribute)
                })
                .map(|s| (s.container.as_deref(), s.name.as_str(), s.line))
                .collect();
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
                // a closure csak Pest-tesztként (`test()` / `it()`) teszt: a segéd, a tároló és a sima closure a befoglalóján át érhető el
                let plain_closure = graph
                    .closure_of(method.container.as_deref(), &method.name)
                    .is_some_and(|c| c.role.as_deref() != Some("test"));
                if (test_file && !plain_closure) || method.kind.as_deref() == Some("test") {
                    flags |= FLAG_TEST;
                }
                if test_file
                    && attr_tests.contains(&(
                        method.container.as_deref(),
                        method.name.as_str(),
                        method.line,
                    ))
                {
                    flags |= FLAG_ATTR_TEST;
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

    /// A JS fájl a feloldatlan alias-os importhoz: a kiterjesztés nélküli kulcs utolsó szegmense szerint.
    fn add_js_file(&mut self, fi: usize) {
        let key = self.file_keys[fi].clone();
        let stem = key.rsplit_once('.').map_or(key.as_str(), |(stem, _)| stem);
        let last = stem.rsplit('/').next().unwrap_or(stem).to_owned();
        self.js_stems
            .entry(last)
            .or_default()
            .push((stem.to_owned(), key));
    }

    /// A composable visszaadott, eltérő nevű tagja (`return { refresh: load }`): a frontend a hivatkozás-hívás
    /// `args`-ában viszi a kulcsot, a hívó a composable függvénye.
    fn add_member_aliases(&mut self, fi: usize, graph: &FileGraph) {
        let file = &self.file_keys[fi];
        for call in &graph.calls {
            let (Some(owner), Some(alias)) = (
                call.caller.as_deref(),
                call.args.as_deref().and_then(<[String]>::first),
            ) else {
                continue;
            };
            if call.handler != Some(true) || call.kind != "func_call" || call.target.contains('.') {
                continue;
            }
            self.member_aliases.insert(
                format!("{file}::{owner}.{alias}"),
                format!("{file}::{owner}.{}", call.target),
            );
        }
    }

    /// A feloldott import-út (`C:/p/src/useX.js`, `../x/useX.js`) a fájl kulcsára: ha nem pontosan kulcs (Windowson
    /// az előtag eltérhet), az egyetlen, útvonal-végződéssel egyező JS fájl kulcsa.
    fn known_file(&self, file: &str) -> Option<String> {
        // a kiterjesztés csak az utolsó szakaszban lehet; nélküle a teljes út a törzs
        let stem = match file.rsplit_once('.') {
            Some((stem, ext)) if !ext.contains('/') => stem,
            _ => file,
        };
        let last = stem.rsplit('/').next()?;
        let candidates = self.js_stems.get(last)?;
        if candidates.iter().any(|(_, key)| key == file) {
            return Some(file.to_owned());
        }
        let mut found = None;
        for (own, key) in candidates {
            if own == stem
                || stem.ends_with(&format!("/{own}"))
                || own.ends_with(&format!("/{stem}"))
            {
                if found.is_some() {
                    return None;
                }
                found = Some(key.clone());
            }
        }
        found
    }
    /// A feloldatlan alias-os import (`@/composables/useX`, `~/lib/x`) egyetlen fájl-kulcsa: a fájl kiterjesztés
    /// nélküli kulcsa a megadott úttal végződik. Több jelölt: nincs találat.
    fn alias_file(&self, spec: &str) -> Option<&str> {
        let rest = spec
            .strip_prefix("@/")
            .or_else(|| spec.strip_prefix("~/"))?;
        let rest = rest.trim_end_matches('/');
        let last = rest.rsplit('/').next()?;
        let mut found = None;
        for (stem, key) in self.js_stems.get(last)? {
            let fits = stem == rest || stem.ends_with(&format!("/{rest}"));
            if fits {
                if found.is_some() {
                    return None;
                }
                found = Some(key.as_str());
            }
        }
        found
    }

    /// A composable `useX().tag` tagjának definíciója a `file` fájlban: a belső függvény (`useX.tag`), vagy a
    /// visszaadott alias szerinti belső függvény.
    fn composable_member(&self, file: &str, base: &str, member: &str) -> Option<NodeId> {
        let inner = format!("{file}::{base}.{member}");
        self.by_file.get(&inner).copied().or_else(|| {
            let real = self.member_aliases.get(&inner)?;
            self.by_file.get(real).copied()
        })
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

    /// A pontos találat; absztrakt / interfész metódusnál a megvalósításai is. Ha a szolgáltatók egyetlen,
    /// nem dinamikus bekötése megmondja a konkrét osztályt (`bind(A::class, B::class)`), csak annak megvalósítása
    /// `Via`, a többi megvalósítás `Guess` (a hívó mégis elérheti őket, ha a bekötés máshol más); dinamikus,
    /// kétértelmű vagy hiányzó bekötésnél minden megvalósítás `Via`.
    fn with_implementers(&self, id: NodeId) -> Vec<(NodeId, Certainty)> {
        let mut out = vec![(id, Certainty::Certain)];
        if self.nodes[id.at()].has(FLAG_ABSTRACT)
            && let Some(owner) = &self.owners[id.at()]
        {
            let method = self.nodes[id.at()].name.to_ascii_lowercase();
            let others: Vec<NodeId> = self
                .implementers(owner, &method)
                .into_iter()
                .filter(|&other| other != id)
                .collect();
            let bound = self.bound_implementation(owner, &method, id);
            if let Some((target, at)) = bound {
                self.bound.set(Some((target, at)));
                out.push((target, Certainty::Via));
            }
            let runtime = if bound.is_none() {
                self.runtime_binding(owner)
            } else {
                None
            };
            out.extend(
                others
                    .into_iter()
                    .filter(|&other| Some(other) != bound.map(|(target, _)| target))
                    .filter_map(|other| {
                        let Some((at, kind, names, complete)) = &runtime else {
                            let certainty = if bound.is_some() {
                                Certainty::Guess
                            } else {
                                Certainty::Via
                            };
                            return Some((other, certainty));
                        };
                        // a closure által megnevezett osztályok közül választ; teljes listánál a többi kiesik
                        let named = self.owners[other.at()]
                            .as_deref()
                            .is_some_and(|class| names.contains(&normalize_type(class)));
                        if !names.is_empty() && !named && *complete {
                            return None;
                        }
                        self.runtime.borrow_mut().push((other, *at, *kind));
                        Some((other, Certainty::Guess))
                    }),
            );
        }
        out
    }

    /// Az absztrakció futásidőben választott bekötése (closure, több szolgáltató): (a bekötés sorszáma, 1 closure /
    /// 2 egyéb, a megnevezett konkrét osztályok, a lista teljes-e).
    fn runtime_binding(&self, owner: &str) -> Option<(usize, u8, HashSet<String>, bool)> {
        let rt = self.wiring.runtime_binding(owner)?;
        Some((
            rt.at,
            if rt.closure { 1 } else { 2 },
            rt.names.into_iter().collect(),
            rt.complete,
        ))
    }
    /// A szolgáltató-bekötés által kijelölt megvalósítás: az `owner` absztrakció egyetlen, nem dinamikus
    /// bekötésének konkrét osztálya `method` metódusának definíciója (maga az osztály, vagy a legközelebbi őse,
    /// amelyik megadja). (megvalósítás, a bekötés sorszáma); nincs bekötés, vagy a konkrét osztály nem ad
    /// megvalósítást: `None`.
    fn bound_implementation(
        &self,
        owner: &str,
        method: &str,
        interface: NodeId,
    ) -> Option<(NodeId, usize)> {
        let (at, binding) = self.wiring.bound(owner)?;
        let concrete = normalize_type(binding.concrete_key.as_deref()?);
        let defines = |key: &str| {
            self.typed_first(key, method)
                .filter(|&id| id != interface && !self.nodes[id.at()].has(FLAG_ABSTRACT))
        };
        let target = defines(&concrete).or_else(|| {
            self.hierarchy
                .related(&concrete, method)
                .into_iter()
                .find_map(|(key, _)| defines(&key))
        })?;
        Some((target, at))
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
        // a feloldatlan belső segédfüggvény a hívó konténerében: előbb a hívó saját fájljában — az azonos nevű
        // komponensek (`Contacts/Edit.vue`, `Users/Edit.vue`) közös `Edit::update` kulcsa az elsőként beolvasotté,
        // így a többi template-je egy idegen fájl metódusát „hívná” biztosan
        let mut found = None;
        if call.resolved.is_none() && call.category == "internal_helper" {
            found = self.locals[fi]
                .get(&(call.container.as_deref(), call.target.as_str()))
                .copied()
                .filter(|id| !self.nodes[id.at()].has(FLAG_SYNTHETIC));
            if found.is_none() {
                let container = call.container.as_deref().map(plain_name);
                found = self.exact(&symbol_key(ns, container, &call.target), php);
            }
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
            // a saját fájl composable-ja (`useX().tag`, `::` nélkül)
            if family == Family::Js
                && !target.contains("::")
                && let Some((head, member)) = target.rsplit_once('.')
                && let Some(base) = head.strip_suffix("()")
            {
                return self.composable_member(&self.file_keys[fi], base, member);
            }
            let (file, name) = target.rsplit_once("::")?;
            if family != Family::Js {
                return None;
            }
            // `@/…` / `~/…` alias, különben fájl-út: kiterjesztéssel vagy anélkül (`a/b/useX`), `\` és `/` vegyesen
            let file = if file.starts_with("@/") || file.starts_with("~/") {
                self.alias_file(file)?.to_owned()
            } else {
                let file = file.replace('\\', "/");
                self.known_file(&file).unwrap_or(file)
            };
            let key = |name: &str| self.by_file.get(&format!("{file}::{name}")).copied();
            if call.kind == "new" {
                return key(&format!("{name}.constructor"));
            }
            return key(name).or_else(|| {
                // `import * as lib` → `lib.sum`; `useStore().send` → a composable belső `useStore.send` (vagy a
                // visszaadott alias szerinti) függvénye, különben a modul `send` függvénye
                let (head, last) = name.rsplit_once('.')?;
                if let Some(base) = head.strip_suffix("()")
                    && let Some(id) = self.composable_member(&file, base, last)
                {
                    return Some(id);
                }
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
                in_loop: self.in_loop,
                loop_guess: self.in_loop && self.loop_guess,
                reference: self.reference,
            },
        ));
    }

    fn add_calls(&mut self, records: &[(&'a str, &'a FileGraph)]) {
        for (fi, &(path, graph)) in records.iter().enumerate() {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            let php = crate::lang::filetype::is_php_path(path);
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
                self.in_loop = call.in_loop;
                self.loop_guess = crate::model::loop_guess(&graph.loops, call);
                self.reference = call.is_reference();
                // PHP: a dinamikus hívás (`app($class)->{$method}()`) találgatott céljai: a metódus által olvasott
                // konfig-kulcs / konstans-térkép osztályai, vagy a saját osztály előtag szerinti metódusai; a
                // jelölés (a `Leaf` él) megmarad mellette
                if php && call.is_dynamic() {
                    for to in self.dynamic_targets(fi, graph, call, namespace) {
                        self.push(from, to, site, Certainty::Guess, category);
                    }
                }
                // PHP: a reláció-lekérdezésen hívott scope (`$account->contacts()->filter()`,
                // `Auth::user()->account->contacts()->filter()`): a reláció célmodelljének scope-ja, mint a
                // `CallerIndex`-ben — a visszatérési típus (`contacts(): HasMany`) előtt, mert az a scope-ot nem ismeri;
                // a több célmodellű láncszemnél találgatás
                let relation_scope = php
                    .then(|| {
                        self.wiring
                            .relation_scope_target(&self.returns, &self.hierarchy, call)
                    })
                    .flatten()
                    .and_then(|(key, sure)| {
                        let certainty = if sure {
                            Certainty::Certain
                        } else {
                            Certainty::Guess
                        };
                        Some((self.exact(&key, true)?, certainty))
                    });
                // PHP: a láncolt hívás (`X::make()->id()->push()`) célja a visszatérési típusokból, mint a `CallerIndex`-ben
                let chained = (php && relation_scope.is_none())
                    .then(|| self.returns.chain_target(&self.hierarchy, call))
                    .flatten();
                // PHP: az Eloquent scope-hívás (`Shelf::query()->stocked()` → `scopeStocked`), mint a `CallerIndex`-ben
                let scope = relation_scope.or_else(|| {
                    (php && chained.is_none())
                        .then(|| self.wiring.scope_target(path, call))
                        .flatten()
                        .and_then(|key| self.exact(&key, true))
                        .map(|id| (id, Certainty::Certain))
                });
                let written = chained
                    .as_deref()
                    .and_then(|target| self.returns.write_model(&self.hierarchy, call, target));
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
                self.bound.set(None);
                self.runtime.borrow_mut().clear();
                let found = match scope {
                    Some(found) => vec![found],
                    None => self.resolve(namespace, call, php, fi, graph),
                };
                // a szolgáltató-bekötés által szűkített interfész-hívás: a bekötés helye az élen (`via binding …`)
                if let Some((to, at)) = self.bound.take()
                    && let Some(&provider) =
                        self.file_at.get(self.wiring.bindings()[at].site.0.as_str())
                {
                    let line = self.wiring.bindings()[at].site.1;
                    self.wire_notes.insert(
                        (from, to, site),
                        WireNote {
                            event: None,
                            registered: None,
                            binding: Some((provider, line)),
                            runtime: 0,
                        },
                    );
                }
                for (to, at, runtime) in self.runtime.take() {
                    if let Some(&provider) =
                        self.file_at.get(self.wiring.bindings()[at].site.0.as_str())
                    {
                        self.wire_notes.insert(
                            (from, to, site),
                            WireNote {
                                event: None,
                                registered: None,
                                binding: Some((provider, self.wiring.bindings()[at].site.1)),
                                runtime,
                            },
                        );
                    }
                }
                if found.is_empty() {
                    let target = call.resolved.as_deref().unwrap_or(&call.target);
                    let text = if php && php_name_only(call) {
                        format!("{UNKNOWN_RECEIVER}{target}")
                    } else {
                        target.trim_start_matches('\\').to_owned()
                    };
                    let to = self.leaf(category, &text);
                    if let Some(model) = written {
                        self.write_models.insert((from, to, site), model);
                    }
                    self.push(from, to, site, Certainty::Certain, category);
                    continue;
                }
                for (to, certainty) in found {
                    self.push(from, to, site, certainty, category);
                }
            }
        }
        self.in_loop = false;
        self.reference = false;
        self.loop_guess = false;
    }

    /// A dinamikus hívás találgatott céljai (rendezve, egyszer, legfeljebb `MAX_DYNAMIC`):
    /// - `$this->{'on' . ucfirst($e)}()`: a saját osztály `on…` metódusai (a hívó maga nem);
    /// - különben, ha a metódus konfigot olvas (`config('workflow.actions.' . $x)`): a metódus string-literáljai
    ///   közül a konfig-kulcsok alatti `'Osztály@metódus'` / `X::class` értékek (metódus nélkül `handle`, majd
    ///   `__invoke`);
    /// - és a metódusban olvasott osztály-konstans térkép (`self::HANDLERS[$type]`) ugyanilyen értékei.
    fn dynamic_targets(
        &mut self,
        fi: usize,
        graph: &FileGraph,
        call: &Call,
        namespace: &str,
    ) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = Vec::new();
        if let Some(prefix) = this_prefix(&call.target) {
            let prefix = prefix.to_ascii_lowercase();
            let caller = call.caller.as_deref();
            out.extend(
                self.locals[fi]
                    .iter()
                    .filter(|((container, name), _)| {
                        let plain = plain_name(name).to_ascii_lowercase();
                        *container == call.container.as_deref()
                            && Some(*name) != caller
                            && plain.len() > prefix.len()
                            && plain.starts_with(&prefix)
                    })
                    .map(|(_, &id)| id),
            );
        } else {
            let here = |container: &Option<String>, caller: &Option<String>| {
                *container == call.container && *caller == call.caller
            };
            let mut targets: Vec<(String, Option<String>)> = Vec::new();
            if graph
                .calls
                .iter()
                .any(|other| here(&other.container, &other.caller) && is_config_read(other))
            {
                for string in graph
                    .strings
                    .iter()
                    .filter(|string| here(&string.container, &string.caller))
                {
                    targets.extend(self.config_targets(fi, &string.value));
                }
            }
            // `self::HANDLERS[$type]`: a fájl azonos nevű osztály-konstansának értékei
            for fetch in graph.calls.iter().filter(|other| {
                here(&other.container, &other.caller) && other.kind == "const_fetch"
            }) {
                let Some((_, name)) = fetch.target.rsplit_once("::") else {
                    continue;
                };
                let values = graph
                    .constants
                    .iter()
                    .filter(|constant| {
                        constant.name == name && constant.container == call.container
                    })
                    .filter_map(|constant| constant.value.as_deref());
                for value in values {
                    for (class, method) in class_targets(value) {
                        targets.push((resolve_class(graph, namespace, &class), method));
                    }
                }
            }
            for (class, method) in targets {
                let found = match method {
                    Some(method) => self.exact(&format!("{class}::{method}"), true),
                    None => self
                        .exact(&format!("{class}::handle"), true)
                        .or_else(|| self.exact(&format!("{class}::__invoke"), true)),
                };
                out.extend(found);
            }
        }
        out.sort_unstable();
        out.dedup();
        out.truncate(MAX_DYNAMIC);
        out
    }

    /// A string-literál mint konfig-kulcs (`workflow.actions.`) alatti osztály-célok: (osztály, metódus). A konfig
    /// a hívó fájlhoz legközelebbi `config/<név>.php` a rekordok közül, a lemezről olvasva.
    fn config_targets(&mut self, fi: usize, text: &str) -> Vec<(String, Option<String>)> {
        let Some((name, path)) = config_key(text) else {
            return Vec::new();
        };
        let Some(at) = self.config_file(fi, name) else {
            return Vec::new();
        };
        let (files, unix) = (&self.files, &self.unix);
        let loaded = self.configs.entry(at).or_insert_with(|| {
            std::fs::read(&*files[at])
                .ok()
                .map(|bytes| ConfigFile::parse(name, &unix[at], &String::from_utf8_lossy(&bytes)))
        });
        let Some(config) = loaded else {
            return Vec::new();
        };
        config
            .under(&path)
            .filter_map(|entry| entry.target())
            .map(|(class, method)| (class.to_owned(), method.map(str::to_owned)))
            .collect()
    }

    /// A `config/<name>.php` rekord sorszáma: több ilyen fájlnál (monorepo) az, amelyiknek a mappája a hívó
    /// fájl útjával a leghosszabb közös előtagot adja.
    fn config_file(&mut self, fi: usize, name: &str) -> Option<usize> {
        let unix = &self.unix;
        let index = self.config_index.get_or_insert_with(|| {
            let mut index: HashMap<String, Vec<usize>> = HashMap::new();
            for (at, path) in unix.iter().enumerate() {
                let Some(rest) = path.strip_suffix(".php") else {
                    continue;
                };
                let Some((dir, file)) = rest.rsplit_once('/') else {
                    continue;
                };
                if dir == "config" || dir.ends_with("/config") {
                    index.entry(file.to_owned()).or_default().push(at);
                }
            }
            index
        });
        let here = self.unix[fi].as_str();
        let shared = |at: usize| {
            // a `config` mappa szülője és a hívó útja közös előtagjának hossza
            let root = self.unix[at]
                .rsplit_once("config/")
                .map_or("", |(root, _)| root);
            if here.starts_with(root) {
                root.len() + 1
            } else {
                0
            }
        };
        index
            .get(name)?
            .iter()
            .copied()
            .filter(|&at| shared(at) > 0)
            .max_by_key(|&at| (shared(at), std::cmp::Reverse(at)))
    }

    /// A ciklusváltozón át olvasott relációk (`$order->customer->name` egy lekérdezés-ciklusban, előtöltés
    /// nélkül): találgatott (`Guess`), ciklusbeli él a modell reláció-metódusára — csak ha az valóban reláció
    /// (van `orm_relation` hívása: `$this->belongsTo(..)`), így a sima attribútum-olvasásból nem lesz él. A
    /// metódus-alak (`->orders()->count()`) a rendes hívás-élén át már megvan.
    fn add_lazy_reads(&mut self, records: &[(&'a str, &'a FileGraph)]) {
        if records.iter().all(|(_, graph)| graph.loops.is_empty()) {
            return;
        }
        let relation = self.category("orm_relation");
        let relations: HashSet<NodeId> = self
            .raw
            .iter()
            .filter(|(_, edge)| edge.category == relation)
            .map(|(from, _)| *from)
            .collect();
        self.in_loop = true;
        for (fi, &(_, graph)) in records.iter().enumerate() {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            for fact in &graph.loops {
                for read in fact.lazy.iter().filter(|read| !read.call) {
                    let caller = fact
                        .container
                        .as_deref()
                        .map(|c| normalize_type(&symbol_key(namespace, None, plain_name(c))));
                    let found: Vec<NodeId> = match &read.class {
                        Some(class) => {
                            let exact = self.exact(&format!("{class}::{}", read.name), true);
                            let owner = normalize_type(class);
                            let method = read.name.to_ascii_lowercase();
                            match exact.or_else(|| self.typed_first(&owner, &method)) {
                                Some(id) => vec![id],
                                None => self.related(&owner, &method),
                            }
                        }
                        None => self.guess(&read.name, caller.as_deref()),
                    };
                    let from = self.caller(
                        fi,
                        fact.container.as_deref(),
                        fact.caller.as_deref().unwrap_or("__top__"),
                        read.line,
                    );
                    for to in found.into_iter().filter(|id| relations.contains(id)) {
                        self.push(from, to, (fi as u32, read.line), Certainty::Guess, relation);
                    }
                }
            }
        }
        self.in_loop = false;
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
                        binding: None,
                        runtime: 0,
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
        self.raw.dedup_by(|b, a| {
            let same = a.0 == b.0 && a.1.to == b.1.to && a.1.call_site == b.1.call_site;
            if same {
                // ugyanaz a hívás ciklusban is áll (pl. egy soron két hívás): a megmaradó él viszi a jelölést; a
                // ciklus csak akkor bizonytalan, ha minden ciklusbeli példánya az
                a.1.loop_guess = match (a.1.in_loop, b.1.in_loop) {
                    (true, true) => a.1.loop_guess && b.1.loop_guess,
                    (true, false) => a.1.loop_guess,
                    (false, true) => b.1.loop_guess,
                    (false, false) => false,
                };
                a.1.in_loop |= b.1.in_loop;
                a.1.reference &= b.1.reference;
            }
            same
        });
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
            write_models: self.write_models,
        }
    }
}

#[cfg(test)]
#[path = "graph_dynamic_tests.rs"]
mod dynamic_tests;

#[cfg(test)]
#[path = "graph_binding_tests.rs"]
mod binding_tests;
