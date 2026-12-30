//! A projekt-indexből készített fordított hívó-lekérdezés.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use regex::RegexBuilder;
use serde::Serialize;

use super::forms::{DefShapes, same_family};
use super::hierarchy::{TypeHierarchy, ViaMatcher, normalize, same_type, split_target};
use super::uncertain::{bare_name, is_uncertain, uncertain_match, unknown_receiver};
use super::wiring::PhpWiring;
use crate::error::Result;
use crate::model::{CallForm, FileGraph};

/// Mit tegyen a hívó-keresés a csak név szerint illeszkedő (`?`, feloldatlan fogadójú) 1. szintű hívókkal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Uncertain {
    /// Mind marad (`?` jelöléssel).
    Keep,
    /// Kimaradnak, ha van legalább egy biztos hívó (a név szerinti egyezés csak pótlék).
    UnlessCertain,
    /// Mind kimarad: csak a biztos hívók és az ő hívóik.
    Drop,
}

/// A `callers` JSONL-kimenetének egy sora.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CallerRow {
    pub file: String,
    pub container: Option<String>,
    pub caller: String,
    pub line: u32,
    pub target: String,
    pub level: usize,
    /// Interfészen / trait-en / szülő- vagy leszármazott-típuson át illesztett hívásnál a hívás típusának rövid neve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(skip)]
    pub(crate) guessed: bool,
    /// Hivatkozás, nem hívás (`Call::is_reference`): a szöveges kimenet `(ref)`-fel jelöli.
    #[serde(skip)]
    pub(crate) reference: bool,
}

/// Mit tegyen a definícióhoz horgonyzott keresés (`anchor`) egy 1. szintű, a mintára illeszkedő éllel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Biztos hívó: marad, és a következő szint tőle is indul.
    Certain,
    /// Csak név szerint illeszkedik (a cél nem dönthető el): a bizonytalanok közé kerül, nem lép tovább.
    Uncertain,
    /// Nem ennek a definíciónak a hívója: kimarad.
    Skip,
}

#[derive(Clone)]
pub(super) struct Edge {
    pub(super) row: CallerRow,
    pub(super) lookup: String,
    caller_key: String,
    /// A hívó metódus típusa normalizálva (`app::caller`) — a hierarchián át keresett szülő-hívásokhoz.
    caller_type: Option<String>,
    guessable: bool,
    /// Bizonytalan keretrendszer-él (kliens → route HTTP-link sablon-literál URI-val / előtag-eltéréssel): a sora
    /// minden szinten `?`-t kap, de nem név szerinti jelölt (`guessable`), így a `by_bare`-be nem kerül.
    unsure: bool,
    /// Swift closure-bekötés (`socket.onFrame = { … }`): a bekötés sora és a closure utolsó sora.
    wire: Option<(u32, u32)>,
    /// Az index írta át a célt (Swift fogadó-lánc, Rust `T: A + B`, Kotlin útvonal): a hívás saját `target`-je más.
    pub(super) rewritten: bool,
    /// A hívás szintaktikai alakja (`x.m()` / `m()` / `Type::m()`): a név szerinti illesztés szűrője.
    form: CallForm,
    /// PHP: a feloldatlan metódushívás fogadója (`Call::on`: `$order`, `this->order`) — a `≈` előléptetéshez.
    receiver: Option<Box<str>>,
    /// PHP: a `$this->prop->m()` fogadó property-jének deklarált osztálya (utolsó névszegmens, kisbetűvel): ha nem a
    /// keresett típus családja, a hívás nem jelölt a név szerinti (`?`) egyezések közt.
    receiver_type: Option<Box<str>>,
    /// PHP: a hívás fogadója egy kifejezés (`<expr>`), és a hívón belül, néhány sorral előtte gyűjtemény- / builder-metódus
    /// hívás áll (`->pluck('id')->toArray()`): a fogadó gyűjtemény vagy builder, nem a keresett projekt-típus.
    after_builder: bool,
    /// A hívó sorszáma: az egymást követő, azonos hívójú (fájl, konténer, hívó, kulcs, típus) élek közös száma.
    /// Azonos szám ⇒ azonos hívó, így a hívó szülő-élei (a `callbacks` kivételével) csak ettől függnek. Ugyanannak
    /// a hívónak nem szomszédos élei kaphatnak más számot: az csak kevesebb megosztás, nem hiba.
    group: u32,
}

/// Egy él a bejárásban: az index `edges` tömbjének eleme (másolat nélkül), a bejárás saját jelöléseivel.
#[derive(Clone)]
struct Hit {
    at: u32,
    /// A rokon típuson / bekötött closure-on át talált él jelölése (a sor `via` mezője).
    via: Option<Arc<str>>,
    /// Csak név szerint illeszkedő (`?`) 1. szintű találat.
    guessed: bool,
    /// Bizonytalan lépésen (`Edge::unsure`: sablon-URI-s HTTP-link) át elért él: a lánc innen felfelé is `?`.
    tainted: bool,
}

impl Hit {
    fn plain(at: u32) -> Self {
        Self {
            at,
            via: None,
            guessed: false,
            tainted: false,
        }
    }

    /// A `parent` élen (és annak `unsure` jelölésén) át elért szülő: a bizonytalanság öröklődik.
    fn under(mut self, tainted: bool) -> Self {
        self.tainted = tainted;
        self
    }
}

/// Egy bekötött closure-t meghívó él: (az él indexe, a `via` jelölés: a tulajdonság neve).
type Invoker = (u32, Arc<str>);

/// A teljes projektből épített, memóriabeli fordított hívó-index.
pub(crate) struct CallerIndex {
    edges: Vec<Edge>,
    /// Cél-kulcs (`lookup`) → az oda hívó élek indexei, az `edges` sorrendjében (él-másolat nélkül).
    reverse: HashMap<String, Vec<u32>>,
    /// A `Típus::metódus` alakú (feloldott) hívások a metódusnév (kisbetű) és a cél típus utolsó szegmense szerint
    /// (`method_bucket`): (a cél típusa, az él indexe), az `edges` sorrendjében. A `same_type` egyezéshez az utolsó
    /// szegmens egyezése szükséges, így egy rokon típus jelöltjei mind a saját vödrében vannak.
    by_method: HashMap<String, Vec<(String, u32)>>,
    hierarchy: TypeHierarchy,
    /// A bekötött closure hívásai (`edge_key`) → a tárolt closure-t meghívó metódusok hívás-élei (`via <property>`):
    /// a closure hívottjának a hívója a bekötő metódus mellett a valódi kiváltó is.
    callbacks: HashMap<String, Vec<Invoker>>,
    /// A projekt definícióinak alakja (példány-metódus / társított / szabad függvény) név szerint.
    shapes: DefShapes,
    /// A csak név szerint hívó (`guessable`, feloldatlan) élek a cél puszta neve szerint, az `edges` sorrendjében —
    /// a mély bejárás név szerinti szülő-jelöltjei. Az első `parents_of_with_skips` hívás építi.
    by_bare: OnceLock<HashMap<String, Vec<u32>>>,
    /// Normalizált absztrakció-kulcs → (a szolgáltató-bekötés konkrét osztálya, a bekötés helye `AppServiceProvider L23`):
    /// az interfészen át illesztett hívó csak a bekötött osztályé biztos.
    narrowed: HashMap<String, (String, String)>,
    /// Normalizált absztrakció-kulcs → a futásidőben választott bekötése: (a megnevezett konkrét osztályok, a lista teljes-e,
    /// a bekötés helye, closure-e, a jegyzet vége `(chosen at runtime: A | B)`). Az interfészen át illesztett hívó csak
    /// találgatás (`?`).
    runtime: HashMap<String, (BTreeSet<String>, bool, String, bool, String)>,
}

/// PHP: a `$this->prop->m()` hívás fogadójának (a property deklarált típusának) osztálya: az utolsó névszegmens
/// kisbetűvel. Skalár / uniós / önhivatkozó típusnál és nem egyszerű property-láncnál `None`.
fn property_receiver_type(
    graph: &crate::model::FileGraph,
    call: &crate::model::Call,
    inherited: &HashMap<(String, String), String>,
    hierarchy: &TypeHierarchy,
) -> Option<Box<str>> {
    let prop = call.on.as_deref()?.strip_prefix("this->")?;
    if prop.is_empty() || !prop.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let own = graph
        .properties
        .iter()
        .find(|p| p.container == call.container && p.name.trim_start_matches('$') == prop)
        .and_then(|p| p.type_hint.clone());
    // a szülő-osztályban deklarált (örökölt) property: `Scanner::$fileHandler` a `WatchRecordScanner`-ben
    let declared = own.or_else(|| {
        let namespace = graph.namespace.as_deref().unwrap_or("");
        let class = normalize(&symbol_key(namespace, None, call.container.as_deref()?));
        hierarchy
            .ancestors(&class)
            .into_iter()
            .find_map(|(parent, _)| inherited.get(&(parent, prop.to_owned())).cloned())
    })?;
    let ty = declared.trim_start_matches('?').trim_start_matches('\\');
    let last = ty.rsplit('\\').next()?.to_ascii_lowercase();
    let plain = !last.is_empty() && last.chars().all(|c| c.is_alphanumeric() || c == '_');
    let builtin = matches!(
        last.as_str(),
        "string"
            | "int"
            | "float"
            | "bool"
            | "array"
            | "callable"
            | "iterable"
            | "object"
            | "mixed"
            | "self"
            | "static"
            | "closure"
            | "null"
            | "false"
            | "true"
            | "parent"
    );
    (plain && !builtin && !ty.contains(['|', '&'])).then(|| Box::from(last.as_str()))
}

/// PHP: (osztály normalizált kulcsa, property neve `$` nélkül) → a deklarált típus, az örökölt property-khez.
fn php_property_hints(records: &[(&str, &FileGraph)]) -> HashMap<(String, String), String> {
    let mut out = HashMap::new();
    for (path, graph) in records {
        if !crate::lang::filetype::is_php_path(path) {
            continue;
        }
        let namespace = graph.namespace.as_deref().unwrap_or("");
        for property in &graph.properties {
            let (Some(container), Some(hint)) = (&property.container, &property.type_hint) else {
                continue;
            };
            let class = normalize(&symbol_key(namespace, None, container));
            out.entry((class, property.name.trim_start_matches('$').to_owned()))
                .or_insert_with(|| hint.clone());
        }
    }
    out
}
/// Az él indexe 32 biten (az élek száma a memória miatt messze ez alatt marad).
fn index_of(at: usize) -> u32 {
    at as u32
}

/// A `by_method` kulcsa: a metódus neve (kisbetű) és a típus utolsó `::` szegmense.
fn method_bucket(method: &str, ty: &str) -> String {
    let short = ty.rsplit("::").next().unwrap_or(ty);
    format!("{method}\u{0}{short}")
}

/// Azonos hívó-e a két él (a `group` számozásához).
fn same_caller(a: &Edge, b: &Edge) -> bool {
    a.row.file == b.row.file
        && a.row.container == b.row.container
        && a.row.caller == b.row.caller
        && a.caller_key == b.caller_key
        && a.caller_type == b.caller_type
}

/// Egy hívási hely: fájl, konténer, hívó, sor.
type Site<'a> = (&'a str, Option<&'a str>, &'a str, u32);

fn site_of(row: &CallerRow) -> Site<'_> {
    (
        row.file.as_str(),
        row.container.as_deref(),
        row.caller.as_str(),
        row.line,
    )
}

/// A hívó azonosítója a mély bejárás szintjein: fájl, konténer (`__top__`, ha nincs), hívó.
fn caller_id(row: &CallerRow) -> String {
    format!(
        "{}:{}:{}",
        row.file,
        row.container.as_deref().unwrap_or("__top__"),
        row.caller
    )
}

/// Gyűjtemény- / lekérdezés-építő metódusnevek: az ezek eredményén hívott név szerinti (`?`) jelölt nem projekt-metódus.
fn builder_name(target: &str) -> bool {
    const NAMES: &[&str] = &[
        "pluck",
        "map",
        "filter",
        "collect",
        "get",
        "all",
        "tobase",
        "values",
        "keys",
        "where",
        "wherein",
        "select",
        "first",
        "flatten",
        "unique",
        "sort",
        "sortby",
        "merge",
        "reject",
        "take",
        "only",
        "except",
        "groupby",
        "mapwithkeys",
        "flatmap",
        "reverse",
        "slice",
        "chunk",
        "pipe",
        "tap",
        "tocollection",
        "orderby",
        "latest",
        "with",
        "push",
        "concat",
        "diff",
        "intersect",
        "zip",
        "sum",
        "count",
        "reduce",
        "each",
        "search",
        "pop",
        "shift",
        "skip",
        "when",
        "unless",
        "fresh",
        "load",
        "paginate",
        "cursor",
        "limit",
        "wherehas",
    ];
    let last = target
        .rsplit(['.', ':', '>'])
        .next()
        .unwrap_or(target)
        .to_ascii_lowercase();
    NAMES.contains(&last.as_str())
}
impl CallerIndex {
    /// A hívó-index a fájlok gráfjaiból (út, gráf). Az élek a megadott fájl-sorrendben követik egymást — a kimenet
    /// holtversenyei (azonos fájl és sor) ezt a sorrendet követik, ezért a hívó a bejárás sorrendjét adja.
    pub(crate) fn build<'a>(graphs: impl IntoIterator<Item = (&'a str, &'a FileGraph)>) -> Self {
        let records: Vec<(&str, &FileGraph)> = graphs.into_iter().collect();
        // rejtett diagnosztika: a feloldatlan metódushívások a fogadó alakja szerint (STDERR; kikapcsolva nulla költség)
        if super::probable::debug_enabled() {
            let found = super::probable::breakdown(
                records
                    .iter()
                    .flat_map(|&(path, graph)| graph.calls.iter().map(move |call| (path, call))),
            );
            eprint!("{}", super::probable::render(&found));
        }
        let hierarchy = TypeHierarchy::from_graphs(records.iter().map(|(_, graph)| *graph));
        let shapes = DefShapes::from_graphs(records.iter().copied(), None);
        let properties = property_types(&records);
        let inherited = php_property_hints(&records);
        let rust_traits = rust_trait_methods(&records);
        let kotlin_routes = kotlin_routes(&records);
        // Laravel-drótozás: Eloquent scope-hívás, event → figyelő, observer, job / notification (csak PHP)
        let wiring = PhpWiring::build(&records);
        // PHP: a láncolt hívások (`X::make()->id()->push()`) fogadó-típusa a visszatérési típusokból
        let returns = super::ReturnTable::build(&records);
        let mut edges = Vec::new();
        for &(path, graph) in &records {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            // PHP: a kifejezésen hívott metódusok előtti builder-hívások (hívó, sor) — az `after_builder` jelöléshez
            let is_php = crate::lang::filetype::is_php_path(path);
            let builders: Vec<(&Option<String>, &Option<String>, u32)> = if is_php {
                graph
                    .calls
                    .iter()
                    .filter(|call| builder_name(&call.target))
                    .map(|call| (&call.container, &call.caller, call.line))
                    .collect()
            } else {
                Vec::new()
            };
            for call in &graph.calls {
                let caller = call.caller.clone().unwrap_or_else(|| "__top__".to_string());
                let after_builder = call.resolved.is_none()
                    && call.on.as_deref() == Some("<expr>")
                    && !builder_name(&call.target)
                    && builders.iter().any(|(container, who, line)| {
                        *container == &call.container
                            && *who == &call.caller
                            && *line <= call.line
                            && call.line - *line <= 3
                    });
                let mut unsure = false;
                // Swift: a másik fájlban elakadt fogadó-lánc (`Store::session.user`) feloldása a property-típusokon át
                let chained = (call.resolved.is_none() && path.ends_with(".swift"))
                    .then(|| chain_target(&properties, call.on.as_deref()?, &call.target))
                    .flatten()
                    .or_else(|| {
                        // Rust: `T: A + B`, a trait-ek másik fájlban (az `on` = `?A+B`)
                        let uncertain = call.resolved.as_deref().is_some_and(is_uncertain);
                        (uncertain && path.ends_with(".rs"))
                            .then(|| multi_target(&rust_traits, call.on.as_deref()?, &call.target))
                            .flatten()
                    })
                    .or_else(|| {
                        // Kotlin: másik fájlban deklarált `composable(..)` útvonal (az `on` = `route:<arg>`)
                        (call.resolved.is_none() && path.ends_with(".kt"))
                            .then(|| route_target(&kotlin_routes, call.on.as_deref()?))
                            .flatten()
                    })
                    .or_else(|| {
                        // PHP: a reláció-lekérdezésen hívott scope (`$account->contacts()->filter()`,
                        // `Auth::user()->account->contacts()->filter()` → `Contact::scopeFilter`) — a visszatérési
                        // típus (`contacts(): HasMany`) előtt; a több célmodellű láncszemnél bizonytalan (`?`)
                        let (target, sure) = crate::lang::filetype::is_php_path(path)
                            .then(|| wiring.relation_scope_target(&returns, &hierarchy, call))
                            .flatten()?;
                        unsure = !sure;
                        Some(target)
                    })
                    .or_else(|| {
                        // PHP: `X::make('k')->id()->push()` → `X::push` (a lánc a visszatérési típusokon át)
                        crate::lang::filetype::is_php_path(path)
                            .then(|| returns.chain_target(&hierarchy, call))
                            .flatten()
                    })
                    .or_else(|| {
                        // PHP: `Shelf::query()->stocked()` → `Shelf::scopeStocked`
                        crate::lang::filetype::is_php_path(path)
                            .then(|| wiring.scope_target(path, call))
                            .flatten()
                    })
                    .or_else(|| {
                        // PHP: a projekt saját homlokzata (`License::isPlus()`): a `getFacadeAccessor` mögötti osztály
                        // metódusa; a sztring-kulcsú akcesszor csak találgatás (`?`)
                        let called = call.resolved.as_deref().unwrap_or(&call.target);
                        let (target, certain) = crate::lang::filetype::is_php_path(path)
                            .then(|| wiring.facade_target(called))
                            .flatten()?;
                        unsure |= !certain;
                        Some(target)
                    });
                // Python: `self.m()` / `cls.m()` a saját osztály `m` metódusa (örökölt is lehet: a hierarchia köti)
                let own_python = (chained.is_none() && call.resolved.is_none())
                    .then(|| python_own_method(path, call))
                    .flatten();
                // Rust: a mezőláncon át hívott (`ig.0.matcher.matched()`) metódus fogadó-típusa ismeretlen; ha a
                // frontend a név egyediségéből a hívó saját típusára oldotta, az nem tény: név szerinti (`?::név`) hívás
                let demoted = chained
                    .is_none()
                    .then(|| rust_field_chain_guess(path, call))
                    .flatten();
                let target = chained
                    .clone()
                    .or_else(|| demoted.clone())
                    .or_else(|| call.resolved.clone())
                    .unwrap_or_else(|| call.target.clone());
                let lookup = if let Some(method) = own_python {
                    symbol_key(namespace, call.container.as_deref(), method)
                } else if chained.is_none()
                    && call.resolved.is_none()
                    && call.category == "internal_helper"
                {
                    symbol_key(namespace, call.container.as_deref(), &call.target)
                } else {
                    target.clone()
                };
                let caller_key = symbol_key(namespace, call.container.as_deref(), &caller);
                let caller_type = call
                    .container
                    .as_deref()
                    .map(|container| normalize(&symbol_key(namespace, None, container)));
                let uncertain = is_uncertain(&target);
                edges.push(Edge {
                    row: CallerRow {
                        file: path.to_owned(),
                        container: call.container.clone(),
                        caller,
                        line: call.line,
                        target,
                        level: 0,
                        via: None,
                        guessed: false,
                        reference: call.is_reference(),
                    },
                    lookup,
                    caller_key,
                    caller_type,
                    guessable: chained.is_none()
                        && ((call.resolved.is_none()
                            && call.category == "external_call"
                            && own_python.is_none())
                            || uncertain),
                    unsure,
                    rewritten: chained.is_some(),
                    wire: (call.kind == "wire")
                        .then_some((call.line, call.end_line.unwrap_or(call.line))),
                    form: call.form(),
                    receiver: (call.resolved.is_none() && crate::lang::filetype::is_php_path(path))
                        .then(|| call.on.as_deref().map(Box::from))
                        .flatten(),
                    receiver_type: (call.resolved.is_none()
                        && crate::lang::filetype::is_php_path(path))
                    .then(|| property_receiver_type(graph, call, &inherited, &hierarchy))
                    .flatten(),
                    after_builder,
                    group: 0,
                });
            }
        }
        // a keretrendszer által hívott célok (event → figyelő …): a kiváltó hely hívja őket
        let namespaces: HashMap<&str, &str> = records
            .iter()
            .map(|&(path, graph)| (path, graph.namespace.as_deref().unwrap_or("")))
            .collect();
        // a bizonytalan HTTP-linkek (`http_links`, `unsure`) a `links`-ben nincsenek benne: ugyanilyen élként, `?`
        // jelöléssel jönnek, hogy a controller-metódus hívói közt a kliens-függvény is látsszon
        let unsure_http = wiring
            .http_links()
            .iter()
            .filter(|http| http.unsure)
            .map(|http| (&http.link, true));
        let framework = wiring.links().iter().map(|link| (link, false));
        for (link, unsure) in framework.chain(unsure_http) {
            let namespace = namespaces.get(link.file.as_str()).copied().unwrap_or("");
            edges.push(Edge {
                row: CallerRow {
                    file: link.file.clone(),
                    container: link.container.clone(),
                    caller: link.caller.clone(),
                    line: link.line,
                    target: link.target.clone(),
                    level: 0,
                    via: None,
                    guessed: false,
                    reference: false,
                },
                lookup: link.target.clone(),
                caller_key: symbol_key(namespace, link.container.as_deref(), &link.caller),
                caller_type: link
                    .container
                    .as_deref()
                    .map(|container| normalize(&symbol_key(namespace, None, container))),
                guessable: false,
                unsure,
                wire: None,
                rewritten: true,
                form: CallForm::Unknown,
                receiver: None,
                receiver_type: None,
                after_builder: false,
                group: 0,
            });
        }
        // a hívók számozása: az előző éltől eltérő hívó új számot kap
        let breaks: Vec<bool> = edges
            .windows(2)
            .map(|pair| !same_caller(&pair[0], &pair[1]))
            .collect();
        let mut group = 0u32;
        for (edge, new_caller) in edges.iter_mut().skip(1).zip(breaks) {
            if new_caller {
                group += 1;
            }
            edge.group = group;
        }
        let mut reverse: HashMap<String, Vec<u32>> = HashMap::new();
        let mut by_method: HashMap<String, Vec<(String, u32)>> = HashMap::new();
        for (at, edge) in edges.iter().enumerate() {
            if !edge.guessable || edge.row.target.contains('\\') || edge.row.target.contains("::") {
                let at = index_of(at);
                match reverse.get_mut(&edge.lookup) {
                    Some(list) => list.push(at),
                    None => {
                        reverse.insert(edge.lookup.clone(), vec![at]);
                    }
                }
                if let Some((ty, method)) = split_target(&edge.lookup) {
                    by_method
                        .entry(method_bucket(&method, &ty))
                        .or_default()
                        .push((ty, at));
                }
            }
        }
        let callbacks = link_callbacks(&edges, &hierarchy);
        let narrowed: HashMap<String, (String, String)> = wiring
            .narrowing()
            .filter_map(|(key, binding)| {
                Some((
                    key.to_owned(),
                    (
                        binding.concrete_key.clone()?,
                        super::wiring::provider_label(&binding.site.0, binding.site.1),
                    ),
                ))
            })
            .collect();
        let runtime: HashMap<String, (BTreeSet<String>, bool, String, bool, String)> = wiring
            .runtime_keys()
            .filter_map(|key| {
                let found = wiring.runtime_binding(key)?;
                let site = &wiring.bindings()[found.at].site;
                let tail = match if found.complete || found.labels.len() >= 2 {
                    found.labels.len()
                } else {
                    0
                } {
                    0 => "(chosen at runtime)".to_owned(),
                    n => format!(
                        "(chosen at runtime: {}{})",
                        found.labels[..n.min(3)].join(" | "),
                        if n > 3 { " | …" } else { "" }
                    ),
                };
                Some((
                    key.to_owned(),
                    (
                        found.names,
                        found.complete,
                        super::wiring::provider_label(&site.0, site.1),
                        found.closure,
                        tail,
                    ),
                ))
            })
            .collect();
        Self {
            edges,
            reverse,
            by_method,
            hierarchy,
            callbacks,
            shapes,
            by_bare: OnceLock::new(),
            narrowed,
            runtime,
        }
    }

    /// A projekt definícióinak alakja és fájljai (a definícióhoz horgonyzott kereséshez).
    pub(super) fn shapes(&self) -> &DefShapes {
        &self.shapes
    }

    /// A projekt típus-hierarchiája (a definícióhoz horgonyzott kereséshez).
    pub(super) fn hierarchy(&self) -> &TypeHierarchy {
        &self.hierarchy
    }

    /// Az él hívó metódusának hívói a pontos kulcsra (`reverse`), az `edges` sorrendjében.
    fn direct_parents(&self, edge: &Edge) -> &[u32] {
        self.reverse
            .get(&edge.caller_key)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Az él (hívási hely) bekötött closure-jét meghívó élek — ez a hívási helytől (sor) is függ.
    fn callback_parents(&self, edge: &Edge) -> &[Invoker] {
        if self.callbacks.is_empty() {
            return &[];
        }
        self.callbacks
            .get(&edge_key(edge))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Az él hívójának további hívói: a Vue-komponenst használók, és a hívó típusának rokon típusain (interfész,
    /// szülő, trait, felül nem definiáló leszármazott) át hívott azonos nevű metódus hívói (`via` jelöléssel).
    /// Csak a hívótól függ (`Edge::group`), a hívási helytől nem. Egy él szülő-éleinek teljes sorrendje:
    /// `direct_parents`, `callback_parents`, majd ez.
    fn related_parents(&self, edge: &Edge) -> Vec<Hit> {
        let mut out: Vec<Hit> = Vec::new();
        // Vue-komponens: a következő szint a fájlt (a komponenst) a template-ben használók — a komponens-
        // használat éle a feloldott fájlútra kulcsol, a hívó kulcsa viszont `Komponens::template`;
        // az út minden utótagját megpróbáljuk (abszolút és projekt-relatív alak is illeszkedjen)
        if edge.row.file.ends_with(".vue") {
            // Windowson a fájlút `\`-es, a komponens-használat kulcsa `/`-es: egységesítjük
            let file = edge.row.file.replace('\\', "/");
            let mut rest = file.trim_start_matches("./").trim_start_matches('/');
            loop {
                if let Some(list) = self.reverse.get(rest) {
                    out.extend(list.iter().map(|&at| Hit::plain(at)));
                }
                match rest.split_once('/') {
                    Some((_, tail)) => rest = tail,
                    None => break,
                }
            }
        }
        // JS / TS / Vue: a másik fájlból importált függvény hívása a fájlútra kulcsol
        // (`resources/js/api/orders.ts::cancelOrder`), a hívó kulcsa viszont `modul::függvény` — a fájl minden
        // utótagjával megpróbáljuk, mint fent a komponensnél
        if js_family(&edge.row.file) {
            let file = edge.row.file.replace('\\', "/");
            let mut rest = file.trim_start_matches("./").trim_start_matches('/');
            loop {
                let key = format!("{rest}::{}", edge.row.caller);
                if key != edge.caller_key
                    && let Some(list) = self.reverse.get(&key)
                {
                    out.extend(list.iter().map(|&at| Hit::plain(at)));
                }
                match rest.split_once('/') {
                    Some((_, tail)) => rest = tail,
                    None => break,
                }
            }
        }
        let Some(caller_type) = edge.caller_type.as_deref() else {
            return out;
        };
        let method = edge.row.caller.to_ascii_lowercase();
        // rokon típusonként (a `related` sorrendjében) a típus vödrének jelöltjei él-sorrendben: ugyanaz a
        // sorrend, mint a metódus összes jelöltjén végigmenve, mert a vödör az egyezők teljes részsorozata
        for (key, label) in self.hierarchy.related(caller_type, &method) {
            let Some(candidates) = self.by_method.get(&method_bucket(&method, &key)) else {
                continue;
            };
            let mut shared: Option<Arc<str>> = None;
            for (ty, at) in candidates {
                if same_type(ty, &key) && self.edges[*at as usize].lookup != edge.caller_key {
                    let via = shared
                        .get_or_insert_with(|| Arc::from(label.as_str()))
                        .clone();
                    out.push(Hit {
                        at: *at,
                        via: Some(via),
                        guessed: false,
                        tainted: false,
                    });
                }
            }
        }
        out
    }

    /// A bejárt él kimeneti sora a megadott szinten.
    fn row_of(&self, hit: &Hit, level: usize) -> CallerRow {
        let mut row = self.edges[hit.at as usize].row.clone();
        row.level = level;
        if let Some(via) = &hit.via {
            row.via = Some(via.to_string());
        }
        row.guessed = hit.guessed || hit.tainted || self.edges[hit.at as usize].unsure;
        row
    }

    /// A csak név szerint hívó élek a cél puszta neve szerint (lásd `by_bare`); a saját nevű hívó kimarad.
    fn by_bare(&self) -> &HashMap<String, Vec<u32>> {
        self.by_bare.get_or_init(|| {
            let mut out: HashMap<String, Vec<u32>> = HashMap::new();
            for (at, edge) in self.edges.iter().enumerate() {
                let name = bare_name(&edge.row.target);
                if edge.guessable && edge.row.target == edge.lookup && name != edge.row.caller {
                    match out.get_mut(name) {
                        Some(list) => list.push(index_of(at)),
                        None => {
                            out.insert(name.to_owned(), vec![index_of(at)]);
                        }
                    }
                }
            }
            out
        })
    }

    /// Az él hívójára csak név szerint illeszkedő (feloldatlan) hívások, az `edges` sorrendjében. Csak a hívótól
    /// függ (`Edge::group`).
    fn guess_parents(&self, edge: &Edge) -> Vec<u32> {
        let name = edge
            .row
            .caller
            .rsplit("::")
            .next()
            .unwrap_or(&edge.row.caller);
        self.by_bare()
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&at| {
                let parent = &self.edges[at as usize];
                // a hívó definíciója ismert: a hívás alakja kizárhatja
                self.shapes
                    .allows_key(&edge.caller_key, &parent.row.file, name, parent.form)
            })
            .collect()
    }

    /// A megadott sorok hívási helyeinek élei: soronként (a sorok sorrendjében) az egyező fájlú, konténerű, hívójú
    /// és sorú élek az `edges` sorrendjében. Egyetlen menet az éleken (nem soronként egy).
    fn sites_of(&self, rows: &[CallerRow]) -> Vec<Hit> {
        if rows.is_empty() {
            return Vec::new();
        }
        let mut found: HashMap<Site<'_>, Vec<u32>> =
            rows.iter().map(|row| (site_of(row), Vec::new())).collect();
        for (at, edge) in self.edges.iter().enumerate() {
            if let Some(list) = found.get_mut(&site_of(&edge.row)) {
                list.push(index_of(at));
            }
        }
        let mut out: Vec<Hit> = Vec::new();
        for row in rows {
            if let Some(list) = found.get(&site_of(row)) {
                out.extend(list.iter().map(|&at| Hit::plain(at)));
            }
        }
        out
    }

    /// A megadott (1. szintű) hívó-sorok hívásai által hívott, tárolt closure-t meghívó metódusok: a bekötött
    /// closure (`socket.onFrame = { … }`) hívottjának valódi kiváltói, `via Típus::tulajdonság` jelöléssel. A sor
    /// célja a closure-ban hívott metódus. Bekötés (`wire` él) nélkül üres.
    pub(crate) fn wire_invokers(&self, front: &[CallerRow]) -> Vec<CallerRow> {
        if self.callbacks.is_empty() || front.is_empty() {
            return Vec::new();
        }
        let wanted: HashSet<Site<'_>> = front.iter().map(site_of).collect();
        let mut out: Vec<CallerRow> = Vec::new();
        for edge in &self.edges {
            if !wanted.contains(&site_of(&edge.row)) {
                continue;
            }
            for (at, via) in self.callback_parents(edge) {
                let mut row = self.edges[*at as usize].row.clone();
                row.via = Some(via.to_string());
                row.level = 1;
                row.target = edge.row.target.clone();
                row.reference = false;
                if !out.iter().any(|seen| {
                    seen.file == row.file
                        && seen.container == row.container
                        && seen.caller == row.caller
                        && seen.line == row.line
                }) {
                    out.push(row);
                }
            }
        }
        out.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
        out
    }

    /// A mintára illeszkedő, az index által átírt célú hívások (Swift fogadó-lánc, Rust `T: A + B`, Kotlin útvonal):
    /// a fájl-szintű keresés ezeket nem látja, mert a hívás saját célja más. 1. szintű sorok; hibás minta: üres.
    pub(crate) fn rewritten(&self, pattern: &str) -> Vec<CallerRow> {
        let Ok(matcher) = RegexBuilder::new(&crate::query::filter::namespace_pattern(pattern))
            .case_insensitive(true)
            .build()
        else {
            return Vec::new();
        };
        self.edges
            .iter()
            .filter(|edge| edge.rewritten && matcher.is_match(&edge.row.target))
            .map(|edge| {
                let mut row = edge.row.clone();
                row.level = 1;
                row
            })
            .collect()
    }

    /// A `név` metódusra csak név szerint illeszkedő hívások: feloldatlan, fogadó-típus nélküli (`open`), nem
    /// `?::név` célúak (azok a mintára már név szerint illeszkednek). A saját nevű (rekurzív) hívó kimarad.
    pub(crate) fn name_only_callers(&self, name: &str) -> Vec<CallerRow> {
        self.edges
            .iter()
            .filter(|edge| {
                edge.guessable
                    && !is_uncertain(&edge.row.target)
                    && edge.row.target == edge.lookup
                    && edge.row.target.eq_ignore_ascii_case(name)
                    && !edge.row.caller.eq_ignore_ascii_case(name)
                    // a hívás alakja kizárhatja: `x.m()` nem szabad függvényt, `m()` nem példány-metódust hív
                    && self.shapes.allows_name(&edge.row.file, name, edge.form)
            })
            .map(|edge| edge.row.clone())
            .collect()
    }

    /// A `sites` (fájl, sor) helyek közül azok, ahol a `name` nevű hívás fogadója az osztály nevét viseli
    /// (`$order->név()`, `$this->order->név()` az `Order` osztálynál): a `≈` előléptetés (a) szabálya.
    pub(super) fn sites_naming_class(
        &self,
        name: &str,
        class_short: &str,
        sites: &HashSet<(&str, u32)>,
    ) -> HashSet<(String, u32)> {
        self.edges
            .iter()
            .filter(|edge| {
                edge.receiver
                    .as_deref()
                    .is_some_and(|on| super::probable::names_class(on, class_short))
                    && edge.row.target.eq_ignore_ascii_case(name)
                    && sites.contains(&(edge.row.file.as_str(), edge.row.line))
            })
            .map(|edge| (edge.row.file.clone(), edge.row.line))
            .collect()
    }

    /// Az `anchor` mintával megadott definíció(k) `name` nevére csak név szerint illeszkedő hívások: a cél a puszta
    /// név, `?::név`, vagy változó-fogadójú (`cart.név`, `$cart->név`) — más típusra feloldott hívás nem. A hívás
    /// alakja szűr (lásd `forms`): a mintára illeszkedő definíciók közül legalább egyet hívhat így. Csak a `file`
    /// (a definíció fájlja) nyelvcsaládjában; 1. szintű, bizonytalan (`guessed`) sorok. Hibás minta: üres.
    /// Rustban a kisbetűs minősítő modul (`other::név` egy másik modul függvényére feloldott hívás), nem változó:
    /// ott csak a puszta név és a `?::név` számít.
    pub(crate) fn name_matches(&self, anchor: &str, name: &str, file: &str) -> Vec<CallerRow> {
        self.name_matches_of(anchor, name, file, &[])
    }

    /// A `name_matches` a definíció típusának ismeretében: a `kin` a definíció típusa és rokonai (normalizált
    /// nevek, `TypeHierarchy::related`). A saját példányon át hívott (`$this->m()`, `self.m()`) él a hívó típusának
    /// metódusát hívja, ezért csak akkor illeszkedik, ha a hívó típusa a `kin` egyike; üres `kin`: nincs ilyen szűrés.
    pub(super) fn name_matches_of(
        &self,
        anchor: &str,
        name: &str,
        file: &str,
        kin: &[String],
    ) -> Vec<CallerRow> {
        let Ok(anchor) = RegexBuilder::new(&crate::query::filter::namespace_pattern(anchor))
            .case_insensitive(true)
            .build()
        else {
            return Vec::new();
        };
        let own_elsewhere = |edge: &Edge| {
            if kin.is_empty() || edge.form != CallForm::Dot || edge.rewritten {
                return false;
            }
            // a property típusa ismert, és nem a keresett típus családja
            if let Some(ty) = edge.receiver_type.as_deref()
                && !kin
                    .iter()
                    .any(|key| key.rsplit('\\').next().is_some_and(|last| last == ty))
            {
                return true;
            }
            if edge.lookup == edge.row.target {
                return false;
            }
            split_target(&edge.lookup)
                .is_some_and(|(ty, _)| !kin.iter().any(|key| same_type(&ty, key)))
        };
        let by_name = |edge: &Edge| {
            if edge.row.file.ends_with(".rs") {
                bare_name(&edge.row.target).eq_ignore_ascii_case(name)
            } else {
                unknown_receiver(&edge.row.target, name)
            }
        };
        let mut rows: Vec<CallerRow> = self
            .edges
            .iter()
            .filter(|edge| {
                by_name(edge)
                    && edge.wire.is_none()
                    && !super::uncertain::framework_chain(edge.receiver.as_deref())
                    && !edge.after_builder
                    && same_family(&edge.row.file, file)
                    && !own_elsewhere(edge)
                    && self.shapes.allows(&anchor, &edge.row.file, name, edge.form)
            })
            .map(|edge| {
                let mut row = edge.row.clone();
                row.level = 1;
                row.guessed = true;
                row
            })
            .collect();
        rows.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
        rows.dedup_by(|a, b| a.file == b.file && a.line == b.line);
        rows
    }

    /// A cél (`Ns\Interfész::metódus`) szolgáltató-bekötése: (a bekötött osztály azonos metódusa `Ns\Konkrét::metódus`
    /// alakban, a bekötés helye). Nincs bekötés: `None`.
    fn binding_of(&self, target: &str) -> Option<(String, &str)> {
        if self.narrowed.is_empty() {
            return None;
        }
        let (ty, method) = target.rsplit_once("::")?;
        let (concrete, place) = self.narrowed.get(&normalize(ty))?;
        Some((format!("{concrete}::{method}"), place))
    }

    /// A cél interfészének futásidőben választott bekötése (lásd `runtime`).
    fn runtime_of(&self, target: &str) -> Option<&(BTreeSet<String>, bool, String, bool, String)> {
        if self.runtime.is_empty() {
            return None;
        }
        let (ty, _) = target.rsplit_once("::")?;
        self.runtime.get(&normalize(ty))
    }

    /// Egy futásidőben választott bekötésű típuson (`ty`) át érkező hívás ítélete a `owner` definíciónál: `None`, ha a
    /// típus nincs így kötve; `Skip`, ha a teljes lista nem nevezi meg az `owner`-t; különben `Uncertain` (`?`).
    pub(super) fn runtime_verdict(&self, ty: &str, owner: &str) -> Option<Verdict> {
        let (names, complete, ..) = self.runtime.get(&normalize(ty))?;
        let named = names.iter().any(|name| same_type(name, owner));
        Some(if *complete && !names.is_empty() && !named {
            Verdict::Skip
        } else {
            Verdict::Uncertain
        })
    }
    /// A minta hívói `depth` szintig, találgatás nélkül.
    pub fn callers(&self, pattern: &str, depth: usize) -> Result<Vec<CallerRow>> {
        self.callers_with_guess(pattern, depth, false)
    }

    pub fn callers_with_guess(
        &self,
        pattern: &str,
        depth: usize,
        guess: bool,
    ) -> Result<Vec<CallerRow>> {
        self.callers_filtered(pattern, depth, guess, Uncertain::Keep)
    }

    /// A minta hívói `depth` szintig; az `uncertain` a csak név szerint illeszkedő 1. szintű hívók sorsa.
    pub(crate) fn callers_filtered(
        &self,
        pattern: &str,
        depth: usize,
        guess: bool,
        uncertain: Uncertain,
    ) -> Result<Vec<CallerRow>> {
        self.callers_judged(pattern, depth, guess, uncertain, None)
            .map(|(rows, _)| rows)
    }

    /// A `callers_filtered` egy 1. szintű szűrővel (`judge`): a mintára illeszkedő élek közül a `Skip` kimarad, az
    /// `Uncertain` nem lép tovább a következő szintre — ezek a második listában jönnek vissza (1. szintű, `guessed`
    /// sorok). Szűrő nélkül a második lista üres.
    pub(super) fn callers_judged(
        &self,
        pattern: &str,
        depth: usize,
        guess: bool,
        uncertain: Uncertain,
        judge: Option<&dyn Fn(&Edge) -> Verdict>,
    ) -> Result<(Vec<CallerRow>, Vec<CallerRow>)> {
        let matcher = RegexBuilder::new(&crate::query::filter::namespace_pattern(pattern))
            .case_insensitive(true)
            .build()
            .map_err(|error| crate::query::filter::invalid_pattern(&error, pattern))?;
        let mut result = Vec::new();
        // a saját példányon át hívott (`$this->m()`) él célja a hívó típusán is: `Ns\Osztály::m` (a `lookup`),
        // így a `Típus::metódus` minta — és a leszármazottakon át a `via` — az örökölt hívást is megtalálja
        // a kicsomagolt használat (`usePageChrome().site.x`) nem a composable hívása: lásd `target_matches`
        let is_match = |target: &str| super::uncertain::target_matches(&matcher, target);
        let direct =
            |edge: &Edge| is_match(&edge.row.target) || own_target(edge).is_some_and(is_match);
        // a `?::név` (feloldatlan fogadójú) cél a `Típus::név` mintára név szerint, bizonytalanként illeszkedik —
        // kivéve, ha a hívás alakja kizárja (`x.név()` nem hív szabad vagy `self` nélküli függvényt)
        let shaped = |edge: &Edge| {
            !is_uncertain(&edge.row.target)
                || self.shapes.allows(
                    &matcher,
                    &edge.row.file,
                    bare_name(&edge.row.target),
                    edge.form,
                )
        };
        let mut front: Vec<Hit> = self
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                (direct(edge) || uncertain_match(&matcher, &edge.row.target))
                    && shaped(edge)
                    && !(edge.after_builder && is_uncertain(&edge.row.target))
            })
            .map(|(at, edge)| Hit {
                at: index_of(at),
                via: None,
                guessed: is_uncertain(&edge.row.target),
                tainted: false,
            })
            .collect();
        let mut related: Vec<Hit> = Vec::new();
        if let Some(via) = ViaMatcher::new(&self.hierarchy, pattern, &matcher) {
            related.extend(self.edges.iter().enumerate().filter_map(|(at, edge)| {
                if direct(edge) {
                    return None;
                }
                let label = via
                    .via(&edge.row.target)
                    .or_else(|| own_target(edge).and_then(|o| via.via(o)))?;
                // a szolgáltató-bekötés szerint az interfész más osztályra van kötve: a hívás csak találgatás (`?`)
                let (label, guessed) = match self.binding_of(&edge.row.target) {
                    Some((concrete, place))
                        if is_match(&concrete) || via.via(&concrete).is_some() =>
                    {
                        (format!("{label} · binding {place}"), false)
                    }
                    Some(_) => (label.to_owned(), true),
                    None => match self.runtime_of(&edge.row.target) {
                        // futásidőben választott bekötés: az interfész-hívás csak találgatás (`?`); a closure által
                        // megnevezett teljes lista kizárja a többi megvalósítást
                        Some((names, complete, place, closure, tail)) => {
                            let method = edge.row.target.rsplit("::").next().unwrap_or("");
                            let named = names
                                .iter()
                                .any(|name| is_match(&format!("{name}::{method}")));
                            if *complete && !names.is_empty() && !named {
                                return None;
                            }
                            let what = if *closure { "closure " } else { "" };
                            (format!("{label} · binding: {what}{place} {tail}"), true)
                        }
                        None => (label.to_owned(), false),
                    },
                };
                Some(Hit {
                    at: index_of(at),
                    via: Some(Arc::from(label)),
                    guessed,
                    tainted: guessed,
                })
            }));
        }
        // a név szerinti egyezés pótlék: biztos hívó mellett (a rekurzív önhívás nem az) zaj
        let drop_uncertain = match uncertain {
            Uncertain::Keep => false,
            Uncertain::Drop => true,
            Uncertain::UnlessCertain => {
                !related.is_empty()
                    || front.iter().any(|hit| {
                        let edge = &self.edges[hit.at as usize];
                        !hit.guessed && !edge.unsure && edge.caller_key != edge.lookup
                    })
            }
        };
        if drop_uncertain {
            front.retain(|hit| !hit.guessed);
        }
        front.extend(related);
        let mut demoted: Vec<CallerRow> = Vec::new();
        if let Some(judge) = judge {
            front.retain(|hit| match judge(&self.edges[hit.at as usize]) {
                // a szolgáltató-bekötés szerint máshová kötött interfész-hívás (`guessed`) nem biztos hívó
                Verdict::Certain if !hit.guessed => true,
                Verdict::Skip => false,
                Verdict::Certain | Verdict::Uncertain => {
                    let mut row = self.row_of(hit, 1);
                    row.guessed = true;
                    if row.via.is_none()
                        && let Some((.., place, closure, tail)) =
                            self.runtime_of(&self.edges[hit.at as usize].row.target)
                    {
                        let ty = row.target.rsplit_once("::").map_or("", |(ty, _)| ty);
                        let ty = ty.rsplit(['\\', '.']).next().unwrap_or(ty);
                        let what = if *closure { "closure " } else { "" };
                        row.via = Some(format!("{ty} · binding: {what}{place} {tail}"));
                    }
                    demoted.push(row);
                    false
                }
            });
        }
        if guess {
            let names: HashSet<_> = self
                .edges
                .iter()
                .map(|edge| edge.lookup.rsplit("::").next().unwrap_or(&edge.lookup))
                .collect();
            front.extend(
                self.edges
                    .iter()
                    .enumerate()
                    .filter(|(_, edge)| {
                        edge.row
                            .target
                            .rsplit("::")
                            .next()
                            .is_some_and(|name| names.contains(name))
                    })
                    .map(|(at, _)| Hit::plain(index_of(at))),
            );
        }
        // A sorrend azonos a régi (él-másolatos) bejáráséval: a szint élei sorban jönnek, egy hívási helyről
        // (`edge_key`) az első marad, és csak az lép tovább. Két rövidítés, amely a kimenetet nem érinti:
        // - `visited`: a már feldolgozott él (azonos index) kulcsa biztosan a `seen`-ben van, így újra eldobnánk;
        // - `expanded`: egy hívó (`group`) `direct_parents` + `related_parents` listája minden hívási helyéről
        //   ugyanaz; a második példány minden eleme egy korábban sorra kerülő, azonos indexű elem ismétlése
        //   (ugyanebben vagy egy korábbi `next`-ben), ezért sosem lenne első. A `callback_parents` a hívási helytől
        //   függ, az mindig bekerül.
        let mut seen: HashSet<String> = HashSet::new();
        let mut visited = vec![false; self.edges.len()];
        let mut expanded: HashSet<u32> = HashSet::new();
        for level in 1..=depth {
            if front.is_empty() {
                break;
            }
            let mut next: Vec<Hit> = Vec::new();
            for hit in front {
                let at = hit.at as usize;
                if std::mem::replace(&mut visited[at], true) {
                    continue;
                }
                let edge = &self.edges[at];
                if !seen.insert(edge_key(edge)) {
                    continue;
                }
                result.push(self.row_of(&hit, level));
                // az utolsó szint szülei már nem kellenek
                if level == depth {
                    continue;
                }
                // a bizonytalan lépésen (vagy már bizonytalan láncon) függő szülők is `?`-t kapnak
                let tainted = hit.tainted || edge.unsure;
                let first = expanded.insert(edge.group);
                if first {
                    next.extend(
                        self.direct_parents(edge)
                            .iter()
                            .map(|&at| Hit::plain(at).under(tainted)),
                    );
                }
                next.extend(self.callback_parents(edge).iter().map(|(at, via)| Hit {
                    at: *at,
                    via: Some(via.clone()),
                    guessed: false,
                    tainted,
                }));
                if first {
                    next.extend(
                        self.related_parents(edge)
                            .into_iter()
                            .map(|parent| parent.under(tainted)),
                    );
                }
            }
            // ugyanaz a hívó biztos és bizonytalan úton is jöhet: a biztos legyen az első (az marad meg)
            if next.iter().any(|hit| hit.tainted) {
                next.sort_by_key(|hit| hit.tainted);
            }
            front = next;
        }
        result.sort_by(|a, b| {
            a.level
                .cmp(&b.level)
                .then_with(|| a.file.cmp(&b.file))
                .then_with(|| a.line.cmp(&b.line))
        });
        Ok((result, demoted))
    }

    pub fn parents_of_with_skips(
        &self,
        front_rows: &[CallerRow],
        depth: usize,
        guess: bool,
    ) -> (Vec<CallerRow>, Vec<usize>) {
        let mut front: Vec<Hit> = self.sites_of(front_rows);
        let mut result = Vec::new();
        let mut skipped = Vec::new();
        let mut seen = front_rows.iter().map(caller_id).collect::<HashSet<_>>();
        let initial_seen = seen.clone();
        // A szülő-élek sorrendje azonos a régi (él-másolatos) bejáráséval: élenként `direct_parents`,
        // `callback_parents`, `related_parents`, minden példány megmarad (a bizonytalan él ismétlése külön sor).
        // A hívótól függő részek (`related_parents`, `guess_parents`) hívónként (`group`) egyszer számolódnak.
        let mut related: HashMap<u32, Vec<Hit>> = HashMap::new();
        let mut guesses: HashMap<u32, Vec<u32>> = HashMap::new();
        for level in 2..=depth {
            let mut next: Vec<Hit> = Vec::new();
            let mut guessed: Vec<u32> = Vec::new();
            let mut guessed_from: HashSet<u32> = HashSet::new();
            for hit in &front {
                let edge = &self.edges[hit.at as usize];
                // a bizonytalan lépésen (vagy már bizonytalan láncon) függő szülők is `?`-t kapnak
                let tainted = hit.tainted || edge.unsure;
                next.extend(
                    self.direct_parents(edge)
                        .iter()
                        .map(|&at| Hit::plain(at).under(tainted)),
                );
                next.extend(self.callback_parents(edge).iter().map(|(at, via)| Hit {
                    at: *at,
                    via: Some(via.clone()),
                    guessed: false,
                    tainted,
                }));
                next.extend(
                    related
                        .entry(edge.group)
                        .or_insert_with(|| self.related_parents(edge))
                        .iter()
                        .cloned()
                        .map(|parent| parent.under(tainted)),
                );
                // `--guess` nélkül csak a különböző hívók száma kell: egy hívó jelöltjei egyszer elegek
                if guess || guessed_from.insert(edge.group) {
                    guessed.extend(
                        guesses
                            .entry(edge.group)
                            .or_insert_with(|| self.guess_parents(edge))
                            .iter()
                            .copied(),
                    );
                }
            }
            if guess {
                guessed.sort_by(|&left, &right| {
                    let (left, right) = (
                        &self.edges[left as usize].row,
                        &self.edges[right as usize].row,
                    );
                    left.file
                        .cmp(&right.file)
                        .then_with(|| left.line.cmp(&right.line))
                });
                guessed.dedup_by(|left, right| {
                    let (left, right) = (
                        &self.edges[*left as usize].row,
                        &self.edges[*right as usize].row,
                    );
                    left.file == right.file
                        && left.container == right.container
                        && left.caller == right.caller
                });
                next.extend(guessed.iter().map(|&at| Hit::plain(at)));
            } else {
                // a különböző hívók száma: a rendezés + szomszéd-szűrés csak azonos hívójú elemet dobna el, így a
                // hívó-azonosítók halmaza a teljes jelölt-listán ugyanaz (hívónként, `group`, egy azonosító elég)
                let mut counted: HashSet<u32> = HashSet::new();
                let mut guessed_keys: HashSet<String> = HashSet::new();
                for &at in &guessed {
                    let parent = &self.edges[at as usize];
                    if counted.insert(parent.group) {
                        guessed_keys.insert(caller_id(&parent.row));
                    }
                }
                skipped.push(guessed_keys.len());
                next.retain(|hit| {
                    let edge = &self.edges[hit.at as usize];
                    !edge.guessable
                        || edge.row.target.contains('\\')
                        || edge.row.target.contains("::")
                });
            }
            // Hívónként a legkisebb sorú hívás marad (a régi: fájlon belül hívás-sorrend).
            next.sort_by(|a, b| {
                let (a, b) = (
                    &self.edges[a.at as usize].row,
                    &self.edges[b.at as usize].row,
                );
                (&a.file, a.line).cmp(&(&b.file, b.line))
            });
            // ugyanaz a hívó biztos és bizonytalan úton is jöhet: a biztos példány legyen az első (az marad meg)
            if next.iter().any(|hit| hit.tainted) {
                next.sort_by_key(|hit| {
                    let row = &self.edges[hit.at as usize].row;
                    (row.file.clone(), row.line, hit.tainted)
                });
            }
            // A hívó egyszer lép tovább a következő szintre, de minden különböző célja sor marad (egy fájl
            // `__top__` hívójának több útvonal-hivatkozása — `Route::get(.., [A::class, 'x'])` — mind látszik).
            let mut extra: Vec<Hit> = Vec::new();
            let mut row_targets: HashSet<(String, String)> = HashSet::new();
            let mut level_keys: HashSet<String> = HashSet::new();
            front = Vec::new();
            for hit in next {
                let edge = &self.edges[hit.at as usize];
                let key = caller_id(&edge.row);
                let first =
                    (edge.guessable && !initial_seen.contains(&key)) || seen.insert(key.clone());
                if first {
                    level_keys.insert(key.clone());
                    row_targets.insert((key, target_at(edge)));
                    front.push(hit);
                } else if !edge.guessable
                    && level_keys.contains(&key)
                    && row_targets.insert((key, target_at(edge)))
                {
                    extra.push(hit);
                }
            }
            for hit in front.iter().chain(&extra) {
                let mut row = self.row_of(hit, level);
                let edge = &self.edges[hit.at as usize];
                row.guessed = edge.guessable || edge.unsure || hit.tainted;
                result.push(row);
            }
        }
        (result, skipped)
    }
}

/// JS-család (a másik fájlból importált függvény kulcsa a fájlút: `út::függvény`).
fn js_family(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    [".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".vue"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// A sor azonosítója a hívón belül: a cél; a legfelső szintű (`__top__`) hívónál a hívás sora is (két útvonal, egy akció).
fn target_at(edge: &Edge) -> String {
    if edge.row.caller == "__top__" {
        format!("{}@{}", edge.row.target, edge.row.line)
    } else {
        edge.row.target.clone()
    }
}

/// Az él azonosítója a bekötés-táblához: fájl, hívó metódus, sor.
fn edge_key(edge: &Edge) -> String {
    format!("{}:{}:{}", edge.row.file, edge.caller_key, edge.row.line)
}

/// A closure-bekötések (`wire` élek) és a tárolt closure-t meghívó élek párosítása: ha a bekötött tulajdonság
/// (`RealtimeSocket::onFrame`) azonos vagy rokon (protokoll / implementáció) típuson, azonos nevű tulajdonságot
/// hív egy metódus (`onFrame?(frame)`), az a closure hívásainak (a bekötés sortartományában lévő éleknek) is
/// hívója — `via <tulajdonság>` jelöléssel. A `?::név` (ismeretlen fogadójú) bekötés bármely típusra illik.
fn link_callbacks(edges: &[Edge], hierarchy: &TypeHierarchy) -> HashMap<String, Vec<Invoker>> {
    let mut out: HashMap<String, Vec<Invoker>> = HashMap::new();
    for wire in edges.iter().filter(|edge| edge.wire.is_some()) {
        let (Some((start, end)), Some((wired, name))) = (wire.wire, split_target(&wire.lookup))
        else {
            continue;
        };
        let related: Vec<String> = hierarchy
            .related(&wired, &name)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        let property: Arc<str> = Arc::from(
            wire.row
                .target
                .rsplit('.')
                .next()
                .unwrap_or(&wire.row.target),
        );
        let invokers: Vec<u32> = edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                edge.wire.is_none()
                    && !(edge.row.file == wire.row.file
                        && edge.row.container == wire.row.container
                        && edge.row.caller == wire.row.caller)
            })
            .filter(|(_, edge)| {
                split_target(&edge.lookup).is_some_and(|(ty, method)| {
                    method == name
                        && (wired == "?"
                            || same_type(&ty, &wired)
                            || related.iter().any(|key| same_type(&ty, key)))
                })
            })
            .map(|(at, _)| index_of(at))
            .collect();
        if invokers.is_empty() {
            continue;
        }
        for callee in edges.iter().filter(|edge| {
            edge.wire.is_none()
                && edge.row.file == wire.row.file
                && edge.row.container == wire.row.container
                && edge.row.caller == wire.row.caller
                && (start..=end).contains(&edge.row.line)
        }) {
            let parents = out.entry(edge_key(callee)).or_default();
            for &invoker in &invokers {
                parents.push((invoker, property.clone()));
            }
        }
    }
    out
}

/// Python: a `self.m()` / `cls.m()` hívás `m` metódusa, ha a hívás osztályban van és a fogadó pontosan
/// `self` / `cls` (`self.repo.save()` nem az: a fogadó egy attribútum).
fn python_own_method<'a>(path: &str, call: &'a crate::model::Call) -> Option<&'a str> {
    if !path.ends_with(".py") || call.container.is_none() || call.kind != "method_call" {
        return None;
    }
    let method = call
        .target
        .strip_prefix("self.")
        .or_else(|| call.target.strip_prefix("cls."))?;
    (!method.is_empty() && method.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .then_some(method)
}

/// Rust: a mezőláncú fogadójú (`on` = `ig.0.matcher`) hívás, amelyet a frontend a hívó saját típusára oldott
/// (`Ignore::matched`) — a fogadó valódi típusa ismeretlen, ezért `?::név`.
fn rust_field_chain_guess(path: &str, call: &crate::model::Call) -> Option<String> {
    if !path.ends_with(".rs") {
        return None;
    }
    let resolved = call.resolved.as_deref()?;
    let (owner, name) = resolved.rsplit_once("::")?;
    let container = call.container.as_deref()?;
    let on = call.on.as_deref()?;
    let chain = on.contains('.') && !on.starts_with('?') && !on.starts_with("Self");
    (chain && !is_uncertain(resolved) && owner.rsplit("::").next() == Some(container))
        .then(|| format!("{}{name}", super::uncertain::UNKNOWN_RECEIVER))
}

/// A saját példányon át hívott (`$this->m()`, feloldatlan belső) él célja a hívó típusán: a `lookup`
/// (`Ns\\Osztály::m`), ha eltér a nyers céltól.
fn own_target(edge: &Edge) -> Option<&str> {
    (edge.lookup != edge.row.target).then_some(edge.lookup.as_str())
}

pub(crate) fn symbol_key(namespace: &str, container: Option<&str>, caller: &str) -> String {
    let prefix = if namespace.is_empty() {
        String::new()
    } else {
        format!("{namespace}\\")
    };
    match container {
        Some(container) => format!("{prefix}{container}::{caller}"),
        None => format!("{prefix}{caller}"),
    }
}

/// A projekt property-típusai: (konténer, property) → a típus rövid neve. A típus a deklaráció utolsó
/// szóköz-tagja (`@Published User?` → `User`); tömb / szótár / generikus (`[User]`, `Foo<Bar>`) nem típus-lánc.
fn property_types(records: &[(&str, &FileGraph)]) -> HashMap<(String, String), String> {
    let mut out = HashMap::new();
    for (path, graph) in records {
        if !path.ends_with(".swift") {
            continue;
        }
        for property in &graph.properties {
            let (Some(container), Some(hint)) = (&property.container, &property.type_hint) else {
                continue;
            };
            if let Some(ty) = chain_type(hint) {
                out.entry((container.clone(), property.name.clone()))
                    .or_insert(ty);
            }
        }
    }
    out
}

/// A property deklarált típusa láncolható névként (`?` / `!` nélkül), vagy `None` (gyűjtemény, generikus, üres).
fn chain_type(hint: &str) -> Option<String> {
    let token = hint.split_whitespace().next_back()?;
    let token = token.trim_end_matches(['?', '!']);
    let valid = token
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && token
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
    valid.then(|| token.to_owned())
}

/// A projekt Kotlin navigációs útvonalai: (útvonal vagy típusnév, képernyő) a `composable(..)` nav-élekből.
fn kotlin_routes(records: &[(&str, &FileGraph)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (path, graph) in records {
        if !path.ends_with(".kt") {
            continue;
        }
        for call in graph
            .calls
            .iter()
            .filter(|c| c.kind == "nav" && c.on.is_none())
        {
            if let Some(route) = call.args.as_ref().and_then(|a| a.first()) {
                let pair = (route.clone(), call.target.clone());
                if !out.contains(&pair) {
                    out.push(pair);
                }
            }
        }
    }
    out
}

/// Az útvonal literál-előtagja a `{…}` / `$…` / `?…` előtt, záró `/` nélkül.
fn route_prefix(route: &str) -> &str {
    let end = route.find(['{', '$', '?']).unwrap_or(route.len());
    route[..end].trim_end_matches('/')
}

/// A `route:<arg>` jelölésű `navigate(..)` hívás képernyője: az egyező literál-előtagú, vagy a paraméteres
/// útvonal (`detail/{id}`) alatti útvonal; több találatnál a leghosszabb előtag. Típusbiztos útvonalnál a típusnév.
fn route_target(routes: &[(String, String)], on: &str) -> Option<String> {
    let wanted = route_prefix(on.strip_prefix("route:")?);
    if wanted.is_empty() {
        return None;
    }
    routes
        .iter()
        .filter(|(route, _)| {
            let prefix = route_prefix(route);
            !prefix.is_empty()
                && (prefix == wanted
                    || (route.contains('{') && wanted.starts_with(&format!("{prefix}/"))))
        })
        .max_by_key(|(route, _)| route_prefix(route).len())
        .map(|(_, screen)| screen.clone())
}

/// A projekt Rust trait-jei: trait neve → a deklarált metódusok nevei.
fn rust_trait_methods(records: &[(&str, &FileGraph)]) -> HashMap<String, HashSet<String>> {
    let mut out: HashMap<String, HashSet<String>> = HashMap::new();
    for (path, graph) in records {
        if !path.ends_with(".rs") {
            continue;
        }
        for container in graph.containers.iter().filter(|c| c.kind == "trait") {
            let methods = out.entry(container.name.clone()).or_default();
            methods.extend(
                graph
                    .methods
                    .iter()
                    .filter(|m| m.container.as_deref() == Some(container.name.as_str()))
                    .map(|m| m.name.clone()),
            );
        }
    }
    out
}

/// `T: A + B` hívás (`on` = `?A+B`) tényleges célja: ha a jelöltek közül pontosan egy trait deklarálja a
/// metódust, `Trait::metódus`. Több (vagy nulla) találatnál `None`: a hívás marad bizonytalan (`?::név`) —
/// ez kevesebb zaj, mint minden trait-hez külön, találgatott él.
fn multi_target(
    traits: &HashMap<String, HashSet<String>>,
    on: &str,
    method: &str,
) -> Option<String> {
    let candidates = on.strip_prefix('?')?;
    let mut found = candidates
        .split('+')
        .filter_map(|c| c.rsplit("::").next())
        .filter(|name| traits.get(*name).is_some_and(|m| m.contains(method)));
    let first = found.next()?;
    found.next().is_none().then(|| format!("{first}::{method}"))
}

/// Az elakadt fogadó-lánc (`on` = `Típus::a.b`, `target` = `…a.b.metódus`) tényleges célja: a property-ösvény
/// végigjárása a típusokon (`Típus` → `a` típusa → `b` típusa = `U`), eredménye `U::metódus`. Ismeretlen
/// tagnál `None` (marad a mai viselkedés).
fn chain_target(
    properties: &HashMap<(String, String), String>,
    on: &str,
    target: &str,
) -> Option<String> {
    let (root, path) = on.split_once("::")?;
    let method = target.rsplit('.').next().filter(|name| !name.is_empty())?;
    let mut current = root.to_owned();
    for segment in path.split('.').filter(|segment| !segment.is_empty()) {
        current = properties
            .get(&(current.clone(), segment.to_owned()))?
            .clone();
    }
    Some(format!("{current}::{method}"))
}
