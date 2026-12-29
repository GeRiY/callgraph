//! Laravel „drótozás” (F3): a keretrendszer köti össze, amit a kód nem hív közvetlenül — az event kiváltója és a
//! figyelői (`handle(Event $e)` a `Listeners` névtérben, `Event::listen(E::class, L::class)`, az `$listen` tömb),
//! az observer a modelljével (`Model::observe(O::class)`, `#[ObservedBy]`), a job / notification kiváltója és a
//! `handle` / `toMail` metódusa, és az Eloquent local scope (`Shelf::query()->stocked()` → `Shelf::scopeStocked`).
//! A bemenet a szűkített gráf (hívás-argumentum nélkül): a `class_ref` hívások sorrendje és sora adja a párokat.
//! A route → controller-metódus kötés ott, ahol a route sorában nincs `X::class` (controller-csoport:
//! `Route::controller(X::class)->group(..)` + `Route::get('/x', 'm')`, vagy `'X@m'` string): a route-fájl forrásából,
//! a Laravel route-értelmezővel (`crate::packages::frameworks::laravel::controller_actions`).
//! Laravel Wayfinder: a JS / Vue kód a generált route-függvényt hívja (`store()` a `@/actions/App/Http/Controllers/
//! ClientController`-ből) — a hívás helye a controller-metódus hívója (`…::laravel::wayfinder`), így a hatáselemzés a
//! controller-akciótól eljut a küldő komponensig.
//! Kliens-oldali HTTP-kérés (`axios.post('/api/refunds')`, `fetch`, Inertia `router` / `useForm`): a kérés függvénye
//! annak a route-nak a controller-akcióját hívja, amelyre az ige és az URI illik (`…::laravel::ClientRequest`); a
//! route-tábla ugyanaz, mint a `trace route:` táblája (csoport-előtagok, a `routes/api.php` `/api`-ja).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use super::hierarchy::{TypeHierarchy, normalize};
use super::returns::{ReturnTable, relation_link};
use crate::model::{Call, FileGraph};
use crate::packages::frameworks::laravel::{Action, ClientRequest, Route, wayfinder};
use crate::packages::frameworks::{DiskProjectFiles, Laravel};

/// Az Eloquent lekérdezés-építő metódusai, amelyek után a lánc még ugyanazon a modellen áll (a scope-hívás
/// feloldásához a reláció-lekérdezésen: `$account->contacts()->with('x')->filter()`).
const BUILDER_METHODS: [&str; 30] = [
    "with",
    "withCount",
    "without",
    "where",
    "orWhere",
    "whereIn",
    "whereNotIn",
    "whereNull",
    "whereNotNull",
    "whereHas",
    "whereDoesntHave",
    "whereBelongsTo",
    "has",
    "doesntHave",
    "orderBy",
    "orderByDesc",
    "latest",
    "oldest",
    "withTrashed",
    "onlyTrashed",
    "withoutTrashed",
    "select",
    "addSelect",
    "distinct",
    "groupBy",
    "limit",
    "take",
    "skip",
    "offset",
    "when",
];

/// A Laravel observer-metódusok (a modell eseményei).
const OBSERVER_METHODS: [&str; 12] = [
    "retrieved",
    "creating",
    "created",
    "updating",
    "updated",
    "saving",
    "saved",
    "deleting",
    "deleted",
    "restoring",
    "restored",
    "forceDeleted",
];

/// Mi köti a kiváltó helyet a céljához.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkKind {
    /// Event → figyelő (`handle` / `__invoke`).
    Event,
    /// A modell regisztrációja → az observer metódusai.
    Observer,
    /// `Job::dispatch` → `Job::handle`.
    Job,
    /// `->notify(new X)` → `X::toMail` / `via`.
    Notification,
    /// Route → controller-metódus (a route sorában nincs `X::class`: controller-csoport, `'X@m'`), és a Wayfinder
    /// generált route-függvényének JS / Vue hívása → a controller-metódus.
    Route,
    /// Kliens-oldali HTTP-kérés (JS / Vue `axios.post('/api/refunds')`) → a route controller-metódusa; a `subject` a
    /// route címkéje (`POST /api/refunds`). A `links()` csak a biztos egyezést tartalmazza.
    Http,
}

/// Egy hívási hely és a keretrendszer által hívott cél.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub file: String,
    pub container: Option<String>,
    pub caller: String,
    pub line: u32,
    /// A cél: `Teljes\Osztály::metódus`.
    pub target: String,
    pub kind: LinkKind,
    /// Az event / job / notification / modell teljes neve (amelyik kiváltja / hordozza).
    pub subject: String,
    /// String-nevű event (`event('order.archived')`) kiváltásánál a kiváltott név; a `subject` ilyenkor a figyelő
    /// mintája (azonos a névvel, vagy `order.*` helyettesítő). Egyébként `None`.
    pub event_name: Option<String>,
}

/// Egy event figyelője.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listener {
    pub event: String,
    pub class: String,
    pub method: String,
    /// Hogyan derül ki: `Event::listen L19` / `$listen L12` / `handle(BookLoaned)`.
    pub via: String,
    /// A kifejezett regisztráció helye: (fájl útja, sor). Az auto-felismert (`handle` típus-jelzés) figyelőnek nincs.
    pub registered: Option<(String, u32)>,
}

/// Egy kliens-oldali HTTP-kérés és a route-ja (a biztos és a bizonytalan egyezések is; a hívásgráf útvonal-csomópontja
/// ebből épül).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HttpLink {
    /// A kérés helye → a controller-metódus (`LinkKind::Http`).
    pub link: Link,
    /// A route-fájl útja (ahogy a gráfban áll) és a route sora.
    pub route_file: String,
    pub route_line: u32,
    /// Nem biztos az egyezés: sablon-literál URI, előtag-eltérés, több illő route.
    pub unsure: bool,
}

/// Egy observer és a modellje.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Observer {
    pub model: String,
    pub class: String,
    pub via: String,
}

/// A konténer-bekötés fajtája.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BindKind {
    Bind,
    Singleton,
    Scoped,
    /// `instance(A::class, $obj)`: kész példány — a bekötés mindig dinamikus.
    Instance,
}

/// Egy absztrakció futásidőben választott bekötése (closure, több szolgáltató, elágazás).
pub(crate) struct RuntimeBinding {
    /// A (jelző) bekötés indexe a `bindings`-ben.
    pub at: usize,
    pub closure: bool,
    /// A bekötések által megnevezett konkrét osztályok (normalizált nevek).
    pub names: BTreeSet<String>,
    /// A `names` teljes: más osztály nem jöhet szóba.
    pub complete: bool,
    /// A megnevezett konkrét osztályok rövid, eredeti alakú nevei (a `names` sorrendjében, kiírásra).
    pub labels: Vec<String>,
}

/// Egy szolgáltató (service provider) konténer-bekötése: az absztrakció és a konkrét osztály.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Binding {
    /// Az absztrakció (interfész / absztrakt osztály) teljes neve.
    pub abstract_key: String,
    /// A konkrét osztály teljes neve; `None`: dinamikus (a bekötésből nem derül ki).
    pub concrete_key: Option<String>,
    /// Kontextuális bekötés (`when(X)->needs(A)->give(B)`) osztálya; ma mindig `None`.
    pub context: Option<String>,
    pub kind: BindKind,
    /// A bekötés helye: (a szolgáltató fájlja, sor).
    pub site: (String, u32),
    /// A konkrét osztály nem derül ki (`->driver()`-es vagy elágazó closure, `instance`).
    pub dynamic: bool,
    /// A szolgáltató osztály teljes neve.
    pub provider: String,
    /// A dinamikus bekötés closure-je által megnevezett osztályok (`app(X::class)`, `new X`).
    pub names: Vec<String>,
    /// A `names` teljes: a closure nem hív idegen kódot (a név nélküli osztály nem jöhet szóba).
    pub names_complete: bool,
    /// A konkrét osztályt closure választja.
    pub closure: bool,
}

impl BindKind {
    /// A `--uses` bind-sor jelölése: a sima `bind` jelöletlen.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Bind => "",
            Self::Singleton => " (singleton)",
            Self::Scoped => " (scoped)",
            Self::Instance => " (instance)",
        }
    }
}

/// A szolgáltató rövid neve (a fájlnévből: `app/Providers/AppServiceProvider.php` → `AppServiceProvider`) és a
/// bekötés sora: `AppServiceProvider L23`.
pub(crate) fn provider_label(file: &str, line: u32) -> String {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem = name.strip_suffix(".php").unwrap_or(name);
    format!("{stem} L{line}")
}
#[derive(Debug, Default)]
struct ClassInfo {
    methods: BTreeSet<String>,
    implements: Vec<String>,
    namespace: String,
}

/// Egy hívás-csoport helye: (fájl, konténer, hívó, sor).
type SiteKey = (String, Option<String>, Option<String>, u32);

/// A projekt PHP-drótozása.
#[derive(Debug, Default)]
pub(crate) struct PhpWiring {
    /// (osztály, scope-név kisbetűvel) → a scope-metódus tényleges neve (`scopeStocked`).
    scopes: HashMap<(String, String), String>,
    /// Egy hívás-csoport (fájl, konténer, hívó, sor) láncgyökér-osztályai, amelyeknek van scope-ja.
    roots: HashMap<SiteKey, Vec<String>>,
    listeners: Vec<Listener>,
    observers: Vec<Observer>,
    links: Vec<Link>,
    http: Vec<HttpLink>,
    /// A szolgáltatók bekötései, a szolgáltatók és a sorok sorrendjében.
    bindings: Vec<Binding>,
    /// Normalizált absztrakció-kulcs → az egyetlen, nem dinamikus bekötése (`bindings` indexe).
    bound: HashMap<String, usize>,
    /// Normalizált absztrakció-kulcs → a futásidőben választott bekötései (dinamikus, vagy több szolgáltatótól
    /// különböző konkrét osztállyal): a `bindings` indexei.
    runtime: HashMap<String, Vec<usize>>,
    /// Normalizált projekt-homlokzat (`App\Facades\License`) → a `getFacadeAccessor` mögötti osztály.
    facades: HashMap<String, FacadeTarget>,
}

/// Egy projekt-homlokzat célja: az akcesszor osztálya, biztos-e (osztály-konstans akcesszor), a homlokzat saját metódusai.
#[derive(Debug)]
struct FacadeTarget {
    concrete: String,
    certain: bool,
    own: BTreeSet<String>,
}

impl PhpWiring {
    /// A fájlok (út, gráf) PHP-drótozása; nem PHP fájl kimarad.
    pub(crate) fn build(records: &[(&str, &FileGraph)]) -> Self {
        let php: Vec<(&str, &FileGraph)> = records
            .iter()
            .copied()
            .filter(|(path, _)| path.ends_with(".php"))
            .collect();
        let mut wiring = Self::default();
        if php.is_empty() {
            return wiring;
        }
        let classes = class_table(&php);
        wiring.collect_scopes(&php, &classes);
        wiring.collect_listeners(&php, &classes);
        wiring.collect_links(&php, &classes);
        wiring.collect_routes(&php, &classes);
        wiring.collect_wayfinder(records, &classes);
        wiring.collect_http(records, &classes);
        wiring.collect_bindings(&php, &|path| std::fs::read_to_string(path).ok());
        wiring.collect_facades(&php, &|path| std::fs::read_to_string(path).ok());
        wiring
    }

    /// A reláció-lekérdezésen hívott scope célja (`$account->contacts()->filter()` → `App\Contact::scopeFilter`, a
    /// `contacts()` reláció `hasMany(Contact::class)`): a lánc a reláció célmodelljén folytatódik, a reláció-hívás
    /// után csak a modell scope-jai és lekérdezés-építő metódusok (`BUILDER_METHODS`) állhatnak. (cél, egyértelmű-e):
    /// a több célmodellű reláció-metódus találata nem biztos. A modellen nincs ilyen scope: `None`.
    pub(crate) fn relation_scope_target(
        &self,
        returns: &ReturnTable,
        hierarchy: &TypeHierarchy,
        call: &Call,
    ) -> Option<(String, bool)> {
        if self.scopes.is_empty() || call.resolved.is_some() || call.kind != "method_call" {
            return None;
        }
        let chain = call.chain_ref()?;
        let (model, rest, sure) = returns.relation_query(hierarchy, chain)?;
        let scope_of = |name: &str| self.scopes.get(&(model.clone(), name.to_ascii_lowercase()));
        let builder = rest.iter().all(|link| {
            !relation_link(link) && (scope_of(link).is_some() || BUILDER_METHODS.contains(link))
        });
        if !builder {
            return None;
        }
        let real = scope_of(&call.target)?;
        Some((format!("{model}::{real}"), sure))
    }

    /// Az Eloquent scope-hívás célja: a lánc (`Shelf::query()->stocked()`) vagy a statikus hívás (`Shelf::stocked()`)
    /// gyökérosztályának `scopeNév` metódusa; nem scope: `None`.
    pub(crate) fn scope_target(&self, path: &str, call: &Call) -> Option<String> {
        if self.scopes.is_empty() || (call.resolved.is_some() && call.kind != "static_call") {
            return None;
        }
        match call.kind.as_str() {
            "method_call" if call.on_expr() => {
                let name = call.target.to_ascii_lowercase();
                // a lánc gyökere a késleltetett lánc-típusból (`<expr>ret:App\Shelf::query>…`): több soros láncnál is
                // (a `->stocked()` sora eltér a `Shelf::query()` soráétól)
                // a reláció-property-ből induló lánc gyökere nem a fogadó típusa: abból nincs scope
                if let Some(chain) = call.chain_ref()
                    && !super::returns::relation_rooted(chain)
                    && let Some((class, _)) = chain
                        .split('>')
                        .next()
                        .and_then(|root| root.rsplit_once("::"))
                    && let Some(real) = self.scopes.get(&(class.to_owned(), name.clone()))
                {
                    return Some(format!("{class}::{real}"));
                }
                let key = (
                    path.to_owned(),
                    call.container.clone(),
                    call.caller.clone(),
                    call.line,
                );
                self.roots.get(&key)?.iter().find_map(|class| {
                    let real = self.scopes.get(&(class.clone(), name.clone()))?;
                    Some(format!("{class}::{real}"))
                })
            }
            "static_call" => {
                let (class, method) = static_parts(call)?;
                let real = self
                    .scopes
                    .get(&(class.clone(), method.to_ascii_lowercase()))?;
                (real.as_str() != method.as_str()).then(|| format!("{class}::{real}"))
            }
            _ => None,
        }
    }

    /// Az event-figyelők.
    pub(crate) fn listeners(&self) -> &[Listener] {
        &self.listeners
    }

    /// Az observerek.
    pub(crate) fn observers(&self) -> &[Observer] {
        &self.observers
    }

    /// A hívási helyek és a keretrendszer által hívott céljaik.
    pub(crate) fn links(&self) -> &[Link] {
        &self.links
    }

    /// A kliens-oldali HTTP-kérések a route-jukkal (a bizonytalan egyezések is).
    pub(crate) fn http_links(&self) -> &[HttpLink] {
        &self.http
    }

    /// A szolgáltatók konténer-bekötései (a regisztrált szolgáltatókéi), sorrendben: a későbbi felülír.
    pub(crate) fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// Az absztrakció (normalizált kulcs) egyetlen, nem dinamikus bekötése: (a `bindings` indexe, a bekötés). Nincs,
    /// ha nincs bekötve, dinamikus (closure, `instance`), vagy a szolgáltatók más-más konkrét osztályra kötik.
    pub(crate) fn bound(&self, abstract_key: &str) -> Option<(usize, &Binding)> {
        let at = *self.bound.get(abstract_key)?;
        Some((at, &self.bindings[at]))
    }

    /// Az absztrakció futásidőben választott bekötései (`bound` nincs): (a bekötés indexe, a bekötés).
    fn runtime_list(&self, abstract_key: &str) -> Vec<(usize, &Binding)> {
        self.runtime
            .get(abstract_key)
            .map(|list| list.iter().map(|&at| (at, &self.bindings[at])).collect())
            .unwrap_or_default()
    }

    /// A futásidőben választott bekötések absztrakció-kulcsai.
    pub(crate) fn runtime_keys(&self) -> impl Iterator<Item = &str> {
        self.runtime.keys().map(String::as_str)
    }

    /// Az absztrakció futásidőben választott bekötésének összegzése (nincs: `None`).
    pub(crate) fn runtime_binding(&self, abstract_key: &str) -> Option<RuntimeBinding> {
        let list = self.runtime_list(abstract_key);
        let &(at, first) = list.iter().find(|(_, b)| b.dynamic).or(list.first())?;
        let mut names = BTreeSet::new();
        let mut labels: Vec<String> = Vec::new();
        let mut complete = true;
        // egy zárt (teljes) vagy legalább két jelöltet nevező closure hiteles; az egyetlen, nem teljes jelölt (`make(Manager::class)->driver()`)
        // csak egy gyár: ilyenkor a jelölt-lista nem mond semmit
        let mut vague = false;
        let short = |name: &str| -> String {
            name.rsplit(['\\', '.', ':'])
                .next()
                .unwrap_or(name)
                .to_owned()
        };
        for (_, binding) in &list {
            match &binding.concrete_key {
                Some(concrete) => {
                    names.insert(normalize(concrete));
                    labels.push(short(concrete));
                }
                None => {
                    names.extend(binding.names.iter().map(|n| normalize(n)));
                    labels.extend(binding.names.iter().map(|n| short(n)));
                    complete &= binding.names_complete && !binding.names.is_empty();
                    vague |= !(binding.names_complete && !binding.names.is_empty()
                        || binding.names.len() >= 2);
                }
            }
        }
        labels.dedup();
        if vague {
            labels.clear();
        }
        Some(RuntimeBinding {
            at,
            closure: first.closure,
            names,
            complete,
            labels,
        })
    }

    /// A szűkítő (egyetlen, nem dinamikus) bekötések: (normalizált absztrakció-kulcs, a bekötés).
    pub(crate) fn narrowing(&self) -> impl Iterator<Item = (&str, &Binding)> {
        self.bound
            .iter()
            .map(|(key, &at)| (key.as_str(), &self.bindings[at]))
    }

    /// A projekt saját homlokzatán (`License::isPlus`) hívott metódus célja az akcesszor mögötti osztályon:
    /// (`Ns\Osztály::metódus`, biztos-e). `None`: nem homlokzat, vagy a homlokzat maga definiálja a metódust.
    pub(crate) fn facade_target(&self, target: &str) -> Option<(String, bool)> {
        if self.facades.is_empty() {
            return None;
        }
        let (ty, method) = target.rsplit_once("::")?;
        let found = self.facades.get(&normalize(ty))?;
        if found.own.contains(&method.to_ascii_lowercase()) {
            return None;
        }
        Some((format!("{}::{method}", found.concrete), found.certain))
    }

    /// A projekt homlokzatai (`extends Facade`): az akcesszor osztály-konstans (biztos), vagy sztring-kulcs, amelyet egy
    /// szolgáltató `bind` / `singleton` / `scoped` hívása egyetlen osztályra köt (bizonytalan).
    fn collect_facades(
        &mut self,
        php: &[(&str, &FileGraph)],
        read: &dyn Fn(&str) -> Option<String>,
    ) {
        let base = normalize("Illuminate\\Support\\Facades\\Facade");
        let mut keyed: Vec<(String, String, BTreeSet<String>)> = Vec::new();
        for &(_, graph) in php {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            for class in &graph.containers {
                if !class.extends.iter().flatten().any(|e| normalize(e) == base) {
                    continue;
                }
                let fqn = qualify(namespace, &class.name);
                let own: BTreeSet<String> = graph
                    .methods
                    .iter()
                    .filter(|m| m.container.as_deref() == Some(class.name.as_str()))
                    .map(|m| m.name.to_ascii_lowercase())
                    .collect();
                let in_accessor = |container: &Option<String>, caller: &Option<String>| {
                    container.as_deref() == Some(class.name.as_str())
                        && caller.as_deref() == Some("getFacadeAccessor")
                };
                let class_ref = graph
                    .calls
                    .iter()
                    .filter(|c| c.kind == "class_ref" && in_accessor(&c.container, &c.caller))
                    .find_map(|c| ref_name(graph, c));
                if let Some(concrete) = class_ref {
                    self.facades.insert(
                        normalize(&fqn),
                        FacadeTarget {
                            concrete,
                            certain: true,
                            own,
                        },
                    );
                    continue;
                }
                let key = graph
                    .strings
                    .iter()
                    .find(|s| in_accessor(&s.container, &s.caller))
                    .map(|s| s.value.trim_matches(['\'', '"']).to_owned());
                if let Some(key) = key {
                    keyed.push((fqn, key, own));
                }
            }
        }
        if keyed.is_empty() {
            return;
        }
        for &(path, graph) in php {
            let containers = provider_containers(path, graph);
            if containers.is_empty() || !graph.calls.iter().any(|c| binder_of(c).is_some()) {
                continue;
            }
            let Some(text) = read(path) else { continue };
            let lines: Vec<&str> = text.lines().collect();
            for call in &graph.calls {
                if binder_of(call).is_none()
                    || !call
                        .container
                        .as_deref()
                        .is_some_and(|c| containers.iter().any(|x| x == c))
                {
                    continue;
                }
                let name = call
                    .target
                    .rsplit("::")
                    .next()
                    .unwrap_or(&call.target)
                    .to_ascii_lowercase();
                if !first_argument_is_string(&lines, call.line, &name) {
                    continue;
                }
                let end = call_end(&lines, call.line, &name);
                let range = call.line..=end;
                let Some(literal) = graph
                    .strings
                    .iter()
                    .find(|s| {
                        s.container == call.container
                            && s.caller == call.caller
                            && range.contains(&s.line)
                    })
                    .map(|s| s.value.trim_matches(['\'', '"']).to_owned())
                else {
                    continue;
                };
                // zárlat (`fn () => app(X::class)`): a hivatkozások a zárlat saját hívói; különben a hívás sorai közt
                let concrete = match closure_concrete(graph, call, end) {
                    Some(found) => found,
                    None => {
                        let refs: BTreeSet<String> = graph
                            .calls
                            .iter()
                            .filter(|c| {
                                c.kind == "class_ref"
                                    && c.container == call.container
                                    && c.caller == call.caller
                                    && range.contains(&c.line)
                            })
                            .filter_map(|c| ref_name(graph, c))
                            .collect();
                        let mut refs = refs.into_iter();
                        match (refs.next(), refs.next()) {
                            (Some(only), None) => Some(only),
                            _ => None,
                        }
                    }
                };
                let Some(concrete) = concrete else {
                    continue;
                };
                for (fqn, key, own) in &keyed {
                    if *key == literal {
                        self.facades.insert(
                            normalize(fqn),
                            FacadeTarget {
                                concrete: concrete.clone(),
                                certain: false,
                                own: own.clone(),
                            },
                        );
                    }
                }
            }
        }
    }

    /// Csak a konténer-bekötések: a `--uses` ezzel építi a táblát. `read`: a fájl forrása.
    pub(crate) fn of_bindings(
        php: &[(&str, &FileGraph)],
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Self {
        let mut wiring = Self::default();
        wiring.collect_bindings(php, read);
        wiring
    }

    /// A szolgáltatók bekötései (`$bindings` / `$singletons` tömb, `bind` / `singleton` / `scoped` / `instance`
    /// hívás). Csak a regisztrált szolgáltató számít, ha a regisztráló lista látszik (`config/app.php`,
    /// `bootstrap/providers.php`); a hívások sorait a fájl forrása adja (`read`), mert a gráfban nincs hívás-vég.
    fn collect_bindings(
        &mut self,
        php: &[(&str, &FileGraph)],
        read: &dyn Fn(&str) -> Option<String>,
    ) {
        let mut found: Vec<Binding> = Vec::new();
        for &(path, graph) in php {
            let containers = provider_containers(path, graph);
            if containers.is_empty() {
                continue;
            }
            let calls = graph.calls.iter().any(|c| binder_of(c).is_some());
            let arrays = graph
                .properties
                .iter()
                .any(|p| matches!(p.name.as_str(), "bindings" | "singletons"));
            if !calls && !arrays {
                continue;
            }
            let text = if calls { read(path) } else { None };
            provider_bindings(path, graph, &containers, text.as_deref(), &mut found);
        }
        if found.is_empty() {
            return;
        }
        match registered_providers(php) {
            Some(list) => {
                found.retain(|b| list.contains(&b.provider));
                found.sort_by_key(|b| (list.iter().position(|p| *p == b.provider), b.site.1));
            }
            None => found.sort_by(|a, b| {
                (&a.site.0, &a.provider, a.site.1).cmp(&(&b.site.0, &b.provider, b.site.1))
            }),
        }
        let mut runtime: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_abstract: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (at, binding) in found.iter().enumerate() {
            if binding.context.is_none() {
                by_abstract
                    .entry(normalize(&binding.abstract_key))
                    .or_default()
                    .push(at);
            }
        }
        for (key, list) in by_abstract {
            // szolgáltatónként az utolsó bekötés számít (a későbbi felülír)
            let mut last: Vec<usize> = Vec::new();
            for &at in &list {
                match last
                    .iter_mut()
                    .find(|slot| found[**slot].provider == found[at].provider)
                {
                    Some(slot) => *slot = at,
                    None => last.push(at),
                }
            }
            if last.iter().any(|&at| found[at].dynamic) {
                runtime.insert(key, last);
                continue;
            }
            let concretes: BTreeSet<String> = last
                .iter()
                .filter_map(|&at| found[at].concrete_key.as_deref().map(normalize))
                .collect();
            // két szolgáltató két különböző konkrét osztályra: nem egyértelmű
            if concretes.len() == 1
                && let Some(&at) = last.last()
            {
                self.bound.insert(key, at);
            } else {
                runtime.insert(key, last);
            }
        }
        self.runtime = runtime;
        self.bindings = found;
    }

    /// A JS / Vue fájlok és a PHP tesztfájlok (`$this->get('/x')`) HTTP-kérései a projekt route-táblájára illesztve.
    /// Lemezt csak akkor olvas, ha van kliens-hívás URI-alakú céllal és van route-fájl: a route-tábla
    /// projekt-gyökerenként (a `routes/` mappa szülője) épül, a kérés célja a kliens-fájl forrásából jön.
    fn collect_http(
        &mut self,
        records: &[(&str, &FileGraph)],
        classes: &HashMap<String, ClassInfo>,
    ) {
        let clients: Vec<(&str, &FileGraph)> = records
            .iter()
            .copied()
            .filter(|(path, graph)| {
                (ClientRequest::is_client_file(path) && ClientRequest::any(graph))
                    || (ClientRequest::is_test_file(path) && ClientRequest::any_test(graph))
            })
            .collect();
        if clients.is_empty() {
            return;
        }
        let mut roots: BTreeMap<&str, Vec<(&str, &FileGraph)>> = BTreeMap::new();
        for &(path, graph) in records {
            if !path.ends_with(".php") {
                continue;
            }
            if let Some(root) = routes_root(path)
                && graph.calls.iter().any(|c| c.target.starts_with("Route::"))
            {
                roots.entry(root).or_default().push((path, graph));
            }
        }
        let read = |file: &str| std::fs::read_to_string(file).ok();
        for (root, files) in &roots {
            let own: Vec<(&str, &FileGraph)> = clients
                .iter()
                .copied()
                .filter(|(path, _)| is_under(path, root))
                .collect();
            if own.is_empty() {
                continue;
            }
            let mut laravel = Laravel::new(Path::new(root));
            laravel.scan(
                files.iter().map(|&(path, graph)| (Path::new(path), graph)),
                &DiskProjectFiles,
                false,
            );
            // a tábla route-fájljai a gráfbeli útjukkal
            let paths: HashMap<String, String> = files
                .iter()
                .filter_map(|&(path, _)| Some((laravel.rel(path)?, path.to_owned())))
                .collect();
            self.http_links_of(&own, laravel.route_table(), &paths, classes, &read);
        }
    }

    /// A kliens-fájlok kérései linkként: a hívó a kérés függvénye, a cél az illő route controller-metódusa (a projekt
    /// osztályában). `routes`: a route-tábla; `paths`: a route-fájl (gyökérhez relatív) → a gráfbeli útja; `read`: a
    /// kliens-fájl forrása. A biztos egyezés a `links`-be is bekerül (a hívó-index hívóként látja), mind a `http`-be.
    fn http_links_of(
        &mut self,
        clients: &[(&str, &FileGraph)],
        routes: &[Route],
        paths: &HashMap<String, String>,
        classes: &HashMap<String, ClassInfo>,
        read: &dyn Fn(&str) -> Option<String>,
    ) {
        for &(path, graph) in clients {
            let Some(text) = read(path) else {
                continue;
            };
            let mut seen: BTreeSet<(Option<String>, Option<String>, u32, String)> = BTreeSet::new();
            for request in ClientRequest::scan(path, graph, &text) {
                for (route, sure) in request.routes(routes) {
                    let Action::Controller { class, method } = &route.action else {
                        continue;
                    };
                    let class = class.trim_start_matches('\\');
                    let known = classes
                        .get(class)
                        .is_some_and(|info| info.methods.contains(method));
                    let Some(route_file) = paths.get(&route.file).filter(|_| known) else {
                        continue;
                    };
                    let target = format!("{class}::{method}");
                    let key = (
                        request.container.clone(),
                        request.caller.clone(),
                        request.line,
                        target.clone(),
                    );
                    if !seen.insert(key) {
                        continue;
                    }
                    let link = Link {
                        file: path.to_owned(),
                        container: request.container.clone(),
                        caller: request
                            .caller
                            .clone()
                            .unwrap_or_else(|| "__top__".to_owned()),
                        line: request.line,
                        target,
                        kind: LinkKind::Http,
                        subject: ClientRequest::route_label(route),
                        event_name: None,
                    };
                    if sure {
                        self.links.push(link.clone());
                    }
                    self.http.push(HttpLink {
                        link,
                        route_file: route_file.clone(),
                        route_line: route.line,
                        unsure: !sure,
                    });
                }
            }
        }
    }

    fn collect_scopes(&mut self, php: &[(&str, &FileGraph)], classes: &HashMap<String, ClassInfo>) {
        for (class, info) in classes {
            for method in &info.methods {
                let Some(rest) = method.strip_prefix("scope") else {
                    continue;
                };
                if rest.chars().next().is_some_and(char::is_uppercase) {
                    self.scopes
                        .insert((class.clone(), rest.to_ascii_lowercase()), method.clone());
                }
            }
        }
        if self.scopes.is_empty() {
            return;
        }
        let with_scopes: BTreeSet<&str> = self
            .scopes
            .keys()
            .map(|(class, _)| class.as_str())
            .collect();
        let mut roots: HashMap<SiteKey, Vec<String>> = HashMap::new();
        for (path, graph) in php {
            for call in graph.calls.iter().filter(|call| call.kind == "static_call") {
                let Some((class, _)) = static_parts_in(graph, call) else {
                    continue;
                };
                if !with_scopes.contains(class.as_str()) {
                    continue;
                }
                let key = (
                    (*path).to_owned(),
                    call.container.clone(),
                    call.caller.clone(),
                    call.line,
                );
                let list = roots.entry(key).or_default();
                if !list.contains(&class) {
                    list.push(class);
                }
            }
        }
        self.roots = roots;
    }

    fn collect_listeners(
        &mut self,
        php: &[(&str, &FileGraph)],
        classes: &HashMap<String, ClassInfo>,
    ) {
        let handler = |class: &str| -> String {
            let info = classes.get(class);
            ["handle", "__invoke"]
                .into_iter()
                .find(|name| info.is_some_and(|info| info.methods.contains(*name)))
                .unwrap_or("handle")
                .to_owned()
        };
        let mut found: Vec<Listener> = Vec::new();
        for (path, graph) in php {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            // 1. a `Listeners` névtér `handle(Event $e)` / `__invoke(Event $e)` metódusa (auto-discovery)
            if namespace.split('\\').any(|part| part == "Listeners") {
                auto_listeners(graph, namespace, &mut found);
            }
            listen_calls(path, graph, classes, &handler, &mut found);
            // 3. az `$listen` tömb (EventServiceProvider): a kulcs (event: osztály vagy string-név) után a figyelői,
            // sorrendben
            if graph.properties.iter().any(|p| p.name == "listen") {
                listen_property(path, graph, &handler, &mut found);
            }
        }
        // egy (event, figyelő) pár egyszer: a kifejezett regisztráció előbbre való az auto-felismerésnél
        found.sort_by_key(|l| l.via.ends_with(')'));
        let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();
        found.retain(|l| seen.insert((l.event.clone(), l.class.clone(), l.method.clone())));
        self.listeners = found;
    }

    fn collect_links(&mut self, php: &[(&str, &FileGraph)], classes: &HashMap<String, ClassInfo>) {
        for (path, graph) in php {
            // `#[ObservedBy([O::class])]`: a modell osztály-sorában álló hivatkozás
            for container in &graph.containers {
                for call in graph.calls.iter().filter(|c| {
                    c.kind == "class_ref"
                        && c.caller.as_deref() == Some("__top__")
                        && c.container.as_deref() == Some(container.name.as_str())
                        && c.line == container.line
                }) {
                    let observer = call.resolved.clone().unwrap_or_else(|| call.target.clone());
                    let model = qualify(graph.namespace.as_deref().unwrap_or(""), &container.name);
                    self.observe(path, call, &model, &observer, "ObservedBy", classes);
                }
            }
            for call in &graph.calls {
                self.dispatch_links(path, graph, call, classes);
                // `Model::observe(O::class)`
                if call.kind == "static_call" && call.target.ends_with("::observe") {
                    let (Some((model, _)), Some(observer)) = (
                        static_parts_in(graph, call),
                        class_refs(graph, call).first().cloned(),
                    ) else {
                        continue;
                    };
                    self.observe(path, call, &model, &observer, "observe", classes);
                }
            }
        }
    }

    /// A route-fájlok controller-akciói, amelyeket a gráf nem köt (nincs `X::class` a route sorában). Csak az a fájl
    /// olvasódik be a lemezről, amelyben van `Route::` hívás és controller-csoport vagy `'X@m'` string.
    fn collect_routes(&mut self, php: &[(&str, &FileGraph)], classes: &HashMap<String, ClassInfo>) {
        for (path, graph) in php {
            if !needs_route_scan(graph) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            self.route_links(path, graph, &text, classes);
        }
    }

    /// Egy route-fájl (`text`: a forrása) controller-akciói linkként: a hívó a fájl `__top__`-ja a route sorában, a
    /// cél a controller-metódus. Kimarad, amit a gráf már köt (`[X::class, 'm']`: `class_ref` a metódusra; `X::class`
    /// a route sorában: invokálható / resource), és aminek a metódusa nincs a projekt osztályában.
    fn route_links(
        &mut self,
        path: &str,
        graph: &FileGraph,
        text: &str,
        classes: &HashMap<String, ClassInfo>,
    ) {
        let actions =
            crate::packages::frameworks::laravel::controller_actions(text, &graph.imports);
        let mut seen: BTreeSet<(u32, String)> = BTreeSet::new();
        for (line, class, method) in actions {
            let class = class.trim_start_matches('\\').to_owned();
            let known = classes
                .get(&class)
                .is_some_and(|info| info.methods.contains(&method));
            let target = format!("{class}::{method}");
            if !known || route_is_bound(graph, line, &class, &target) {
                continue;
            }
            if !seen.insert((line, target.clone())) {
                continue;
            }
            self.links.push(Link {
                file: path.to_owned(),
                container: None,
                caller: "__top__".to_owned(),
                line,
                target,
                kind: LinkKind::Route,
                subject: class,
                event_name: None,
            });
        }
    }

    /// A Wayfinder generált route-függvényeinek hívásai a JS / Vue fájlokban. Csak az a fájl számít, amelyik
    /// generált modult importál; a generált fájl (a `routes` importhoz) egyszer olvasódik be a lemezről.
    fn collect_wayfinder(
        &mut self,
        records: &[(&str, &FileGraph)],
        classes: &HashMap<String, ClassInfo>,
    ) {
        let mut generated: HashMap<String, Option<wayfinder::Generated>> = HashMap::new();
        let read = |file: &str| std::fs::read_to_string(file).ok();
        for &(path, graph) in records {
            if !path.ends_with(".php") {
                self.wayfinder_links(path, graph, classes, &mut generated, &read);
            }
        }
    }

    /// Egy JS / Vue fájl generált route-függvény hívásai linkként: a hívó a hívás függvénye, a cél a
    /// controller-metódus. Az `actions` importnál az út maga az osztálynév, különben (és ha az út nem a projekt
    /// osztálya) a generált fájl `@see` megjegyzése dönt (`read`: a fájl szövege). Kimarad, aminek a metódusa nincs a
    /// projekt osztályában (csomag-controller), és maguk a generált fájlok.
    fn wayfinder_links(
        &mut self,
        path: &str,
        graph: &FileGraph,
        classes: &HashMap<String, ClassInfo>,
        generated: &mut HashMap<String, Option<wayfinder::Generated>>,
        read: &dyn Fn(&str) -> Option<String>,
    ) {
        let unix = path.replace('\\', "/");
        if wayfinder::generated_dir(&unix).is_some() || !wayfinder::imports_any(&graph.imports) {
            return;
        }
        // a JS-gyökér (`…/resources/js/`) előtti rész: a generált fájlok ehhez képest állnak
        let base = unix.find("resources/js/").map(|at| &unix[..at]);
        let known = |class: &str, method: &str| {
            classes
                .get(class)
                .is_some_and(|info| info.methods.contains(method))
        };
        let mut seen: BTreeSet<(Option<String>, Option<String>, u32, String)> = BTreeSet::new();
        for call in &graph.calls {
            let Some(reference) = call
                .resolved
                .as_deref()
                .and_then(|resolved| wayfinder::reference(resolved, &graph.imports))
            else {
                continue;
            };
            let direct = reference.class().and_then(|class| {
                let method = reference
                    .methods()
                    .into_iter()
                    .find(|method| known(&class, method))?;
                Some((class, method))
            });
            let found = direct.or_else(|| {
                let base = base?;
                reference.files().into_iter().find_map(|rel| {
                    let parsed =
                        generated
                            .entry(format!("{base}{rel}"))
                            .or_insert_with_key(|file| {
                                read(file).map(|text| wayfinder::parse_generated(&text))
                            });
                    let export = parsed.as_ref()?.find(&reference)?;
                    known(&export.class, &export.method)
                        .then(|| (export.class.clone(), export.method.clone()))
                })
            });
            let Some((class, method)) = found else {
                continue;
            };
            let target = format!("{class}::{method}");
            let key = (
                call.container.clone(),
                call.caller.clone(),
                call.line,
                target.clone(),
            );
            if !seen.insert(key) {
                continue;
            }
            self.links.push(Link {
                file: path.to_owned(),
                container: call.container.clone(),
                caller: call.caller.clone().unwrap_or_else(|| "__top__".to_owned()),
                line: call.line,
                target,
                kind: LinkKind::Route,
                subject: class,
                event_name: None,
            });
        }
    }

    fn observe(
        &mut self,
        path: &str,
        site: &Call,
        model: &str,
        observer: &str,
        how: &str,
        classes: &HashMap<String, ClassInfo>,
    ) {
        let Some(info) = classes.get(observer) else {
            return;
        };
        let mut any = false;
        for method in OBSERVER_METHODS
            .iter()
            .filter(|m| info.methods.contains(**m))
        {
            any = true;
            self.links.push(Link {
                file: path.to_owned(),
                container: site.container.clone(),
                caller: site.caller.clone().unwrap_or_else(|| "__top__".to_owned()),
                line: site.line,
                target: format!("{observer}::{method}"),
                kind: LinkKind::Observer,
                subject: model.to_owned(),
                event_name: None,
            });
        }
        if any {
            self.observers.push(Observer {
                model: model.to_owned(),
                class: observer.to_owned(),
                via: format!("{how} L{}", site.line),
            });
        }
    }

    /// A kiváltó hívás (`E::dispatch`, `event(new E)`, `Job::dispatch`, `->notify(new N)`) → a keretrendszer által
    /// hívott metódus(ok).
    fn dispatch_links(
        &mut self,
        path: &str,
        graph: &FileGraph,
        call: &Call,
        classes: &HashMap<String, ClassInfo>,
    ) {
        let name = call.target.rsplit("::").next().unwrap_or(&call.target);
        let lower = name.to_ascii_lowercase();
        let subjects: Vec<String> = match call.kind.as_str() {
            "static_call" if is_dispatch(&lower) => match static_parts_in(graph, call) {
                // `Event::dispatch(new E)` / `Bus::dispatch(new J)` / egy `Dispatcher` homlokzat: az átadott objektum az alany
                Some((class, _)) => {
                    let named = ["Event", "Bus", "Dispatcher", "Queue"]
                        .iter()
                        .any(|last| class.rsplit('\\').next() == Some(*last));
                    // a projektben nem definiált osztály (homlokzat) hívásánál is a hívás sorában létrehozott objektum az alany
                    let made = if named || !classes.contains_key(&class) {
                        created(graph, call)
                    } else {
                        Vec::new()
                    };
                    if named || !made.is_empty() {
                        made
                    } else {
                        vec![class]
                    }
                }
                None => Vec::new(),
            },
            "func_call"
                if matches!(
                    lower.as_str(),
                    "event" | "dispatch" | "dispatch_sync" | "dispatch_now"
                ) =>
            {
                created(graph, call)
            }
            "method_call" if lower == "notify" || lower == "notifynow" => created(graph, call),
            // `$dispatcher->dispatch(new J)` / `dispatchNow(new J)`: a hívás sorában létrehozott objektum az alany
            "method_call" | "nullsafe_method_call"
                if is_dispatch(&lower) || lower == "dispatchnow" =>
            {
                created(graph, call)
            }
            "static_call" if lower == "send" && call.target.starts_with("Notification::") => {
                created(graph, call)
            }
            _ => Vec::new(),
        };
        self.named_event_links(path, graph, call, &lower);
        let notification = matches!(lower.as_str(), "notify" | "notifynow" | "send");
        for subject in subjects {
            let caller = call.caller.clone().unwrap_or_else(|| "__top__".to_owned());
            let mut push = |target: String, kind: LinkKind| {
                self.links.push(Link {
                    file: path.to_owned(),
                    container: call.container.clone(),
                    caller: caller.clone(),
                    line: call.line,
                    target,
                    kind,
                    subject: subject.clone(),
                    event_name: None,
                });
            };
            if notification {
                if let Some(info) = classes.get(&subject)
                    && let Some(method) = ["toMail", "toArray", "via"]
                        .into_iter()
                        .find(|name| info.methods.contains(*name))
                {
                    push(format!("{subject}::{method}"), LinkKind::Notification);
                }
                continue;
            }
            let events: Vec<&Listener> = self
                .listeners
                .iter()
                .filter(|listener| listener.event == subject)
                .collect();
            if !events.is_empty() {
                let targets: Vec<String> = events
                    .iter()
                    .map(|l| format!("{}::{}", l.class, l.method))
                    .collect();
                for target in targets {
                    push(target, LinkKind::Event);
                }
            } else if let Some(info) = classes.get(&subject)
                && info.methods.contains("handle")
                && (info.namespace.split('\\').any(|part| part == "Jobs")
                    || info
                        .implements
                        .iter()
                        .any(|name| name.contains("ShouldQueue")))
            {
                push(format!("{subject}::handle"), LinkKind::Job);
            }
        }
    }

    /// String-nevű event kiváltása (`event('order.archived', $p)`, `Event::dispatch('order.archived', ..)`,
    /// `event()->dispatch('order.archived')`): a hívással azonos sorú string-literál, amely egy figyelő nevével (vagy
    /// `order.*` mintájával) egyezik → link a figyelő metódusára. A név szerinti kapcsolatot csak a kiváltott név
    /// ismeretében lehet adni, ezért az `event_name` a kiváltott név.
    fn named_event_links(&mut self, path: &str, graph: &FileGraph, call: &Call, lower: &str) {
        let dispatches = match call.kind.as_str() {
            "func_call" => lower == "event",
            "static_call" => {
                matches!(lower, "dispatch" | "until" | "fire")
                    && static_parts_in(graph, call)
                        .is_some_and(|(class, _)| class == "Event" || class.ends_with("\\Event"))
            }
            _ => false,
        };
        if !dispatches || !self.listeners.iter().any(|l| is_event_name(&l.event)) {
            return;
        }
        let caller = call.caller.clone().unwrap_or_else(|| "__top__".to_owned());
        let mut found: Vec<(String, String, String)> = Vec::new();
        for name in strings_at(graph, call) {
            for listener in self
                .listeners
                .iter()
                .filter(|l| is_event_name(&l.event) && glob_matches(&l.event, name))
            {
                found.push((
                    listener.event.clone(),
                    format!("{}::{}", listener.class, listener.method),
                    name.to_owned(),
                ));
            }
        }
        for (subject, target, name) in found {
            let known = self.links.iter().any(|l| {
                l.kind == LinkKind::Event
                    && l.file == path
                    && l.container == call.container
                    && l.caller == caller
                    && l.line == call.line
                    && l.target == target
                    && l.subject == subject
            });
            if known {
                continue;
            }
            self.links.push(Link {
                file: path.to_owned(),
                container: call.container.clone(),
                caller: caller.clone(),
                line: call.line,
                target,
                kind: LinkKind::Event,
                subject,
                event_name: Some(name),
            });
        }
    }
}

/// A hívással azonos sorú (azonos konténer + hívó) string-literálok, forrás-sorrendben.
fn strings_at<'g>(graph: &'g FileGraph, call: &'g Call) -> impl Iterator<Item = &'g str> {
    let caller = call.caller.as_deref().unwrap_or("__top__");
    graph
        .strings
        .iter()
        .filter(move |s| {
            s.line == call.line
                && s.container == call.container
                && s.caller.as_deref() == Some(caller)
        })
        .map(|s| s.value.as_str())
}

/// String-nevű event-e (`order.archived`, `order.*`, `app:done`): szó-karakter, `.`, `:`, `-` és `*`, és van benne
/// `.`, `:` vagy `*` (az osztálynév és a metódusnév nem az).
fn is_event_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | ':' | '-' | '*'))
        && text.contains(['.', ':', '*'])
}

/// A figyelő mintája illeszkedik-e a kiváltott névre (`*` bármilyen szöveg, mint a Laravel `Str::is`-e).
fn glob_matches(pattern: &str, text: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == text;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if text.len() < first.len() + last.len() || !text.starts_with(first) || !text.ends_with(last) {
        return false;
    }
    let mut rest = &text[first.len()..text.len() - last.len()];
    for middle in &parts[1..parts.len() - 1] {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    true
}

fn is_dispatch(lower: &str) -> bool {
    matches!(
        lower,
        "dispatch"
            | "dispatchif"
            | "dispatchunless"
            | "dispatchsync"
            | "dispatchnow"
            | "dispatchafterresponse"
    )
}

/// Kell-e a route-fájl forrása: van benne `Route::` hívás, és controller-csoport (`->controller(..)`,
/// `Route::controller(..)`, a `Route::group(['controller' => ..])` kulcsa) vagy `'X@m'` alakú string.
fn needs_route_scan(graph: &FileGraph) -> bool {
    let mut route = false;
    let mut group = false;
    for call in &graph.calls {
        route |= call.target.starts_with("Route::");
        group |= call.target == "controller" || call.target == "Route::controller";
    }
    route
        && (group
            || graph.strings.iter().any(|s| {
                s.value == "controller"
                    || s.value
                        .split_once('@')
                        .is_some_and(|(class, method)| is_class_name(class) && is_word(method))
            }))
}

/// A route-fájl projekt-gyökere: a (kisbetűs) `routes` mappa szülője (`/p/routes/api.php` → `/p`, a gyökérhez relatív
/// `routes/web.php` → üres); Windowson a `\`-es úttal is. Nem `routes` alatti fájl: `None`.
fn routes_root(path: &str) -> Option<&str> {
    // a `\` → `/` csere nem tolja el a bájt-helyeket
    let unix = path.replace('\\', "/");
    if unix.starts_with("routes/") {
        return Some("");
    }
    unix.rfind("/routes/").map(|at| &path[..at])
}

/// A fájl a gyökér alatt van-e (az üres gyökér alatt minden); `\` és `/` elválasztóval is.
fn is_under(path: &str, root: &str) -> bool {
    root.is_empty()
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with(['/', '\\']))
}

/// Osztálynév-alakú-e (`X`, `App\Http\X`): nagybetűvel kezdődik, csak szó-karakter és `\`.
fn is_class_name(text: &str) -> bool {
    let name = text.trim_start_matches('\\');
    name.chars().next().is_some_and(char::is_uppercase)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '\\')
}

fn is_word(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// A gráf már köti-e a route-ot a céljához: `class_ref` a metódusra a route sorában vagy az utána következő
/// néhány sorban (több soros `[X::class, 'm']`), vagy a puszta osztályra a route sorában (invokálható, resource).
fn route_is_bound(graph: &FileGraph, line: u32, class: &str, target: &str) -> bool {
    graph.calls.iter().any(|c| {
        if c.kind != "class_ref" {
            return false;
        }
        let name = c.resolved.as_deref().unwrap_or(&c.target);
        let name = name.trim_start_matches('\\');
        (name == target && (line..=line + 3).contains(&c.line)) || (name == class && c.line == line)
    })
}

/// Az osztály teljes neve (`Ns\Osztály`).
pub(super) fn qualify(namespace: &str, name: &str) -> String {
    if namespace.is_empty() {
        name.to_owned()
    } else {
        format!("{namespace}\\{name}")
    }
}

/// A fájl osztályai: teljes név → metódusok, `implements`, névtér.
fn class_table(php: &[(&str, &FileGraph)]) -> HashMap<String, ClassInfo> {
    let mut out: HashMap<String, ClassInfo> = HashMap::new();
    for (_, graph) in php {
        let namespace = graph.namespace.as_deref().unwrap_or("");
        for container in &graph.containers {
            let info = out.entry(qualify(namespace, &container.name)).or_default();
            namespace.clone_into(&mut info.namespace);
            info.implements.extend(
                container
                    .implements
                    .iter()
                    .flatten()
                    .chain(container.extends.iter().flatten())
                    .cloned(),
            );
            info.methods.extend(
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

/// A statikus hívás osztálya (teljes név) és metódusa, a fájl `use`-aival.
fn static_parts_in(graph: &FileGraph, call: &Call) -> Option<(String, String)> {
    if let Some(resolved) = call.resolved.as_deref() {
        let (class, method) = resolved.rsplit_once("::")?;
        return Some((class.trim_start_matches('\\').to_owned(), method.to_owned()));
    }
    let (class, method) = call.target.rsplit_once("::")?;
    Some((resolve(graph, class), method.to_owned()))
}

/// Mint [`static_parts_in`], import-térkép nélkül (a hívás feloldott célja kell).
fn static_parts(call: &Call) -> Option<(String, String)> {
    let (class, method) = call.resolved.as_deref()?.rsplit_once("::")?;
    Some((class.trim_start_matches('\\').to_owned(), method.to_owned()))
}

/// A név teljes alakja a fájl névterében és `use`-aival.
pub(super) fn resolve(graph: &FileGraph, raw: &str) -> String {
    let raw = raw.trim().trim_start_matches('?');
    if let Some(full) = raw.strip_prefix('\\') {
        return full.to_owned();
    }
    let (head, rest) = match raw.split_once('\\') {
        Some((head, rest)) => (head, Some(rest)),
        None => (raw, None),
    };
    match (graph.imports.get(head), rest) {
        (Some(full), Some(rest)) => format!("{full}\\{rest}"),
        (Some(full), None) => full.to_owned(),
        (None, _) => qualify(graph.namespace.as_deref().unwrap_or(""), raw),
    }
}

/// A metódus-paraméter osztály-típusa (teljes név); skalár / unió / típus nélküli: `None`.
fn param_type(graph: &FileGraph, param: &str) -> Option<String> {
    let head = param.split_whitespace().next()?;
    if head.starts_with('$') || head.contains(['|', '&']) {
        return None;
    }
    let name = head.trim_start_matches('?');
    name.chars()
        .next()
        .is_some_and(|c| c.is_uppercase() || c == '\\')
        .then(|| resolve(graph, name))
}

/// A metódus első paraméterének rövid típusa (a `via` szövegéhez).
fn first_param_short(method: &crate::model::Method) -> String {
    method
        .params
        .first()
        .and_then(|p| p.split_whitespace().next())
        .map(|ty| ty.rsplit('\\').next().unwrap_or(ty).to_owned())
        .unwrap_or_default()
}

/// A hívással azonos sorú (azonos konténer + hívó) `X::class` hivatkozások teljes nevei, sorrendben.
fn class_refs(graph: &FileGraph, call: &Call) -> Vec<String> {
    graph
        .calls
        .iter()
        .filter(|c| {
            c.kind == "class_ref"
                && c.line == call.line
                && c.container == call.container
                && c.caller == call.caller
        })
        .map(|c| c.resolved.clone().unwrap_or_else(|| c.target.clone()))
        .collect()
}

/// A hívással azonos sorú (azonos konténer + hívó) `new X(..)` objektumok teljes osztálynevei.
fn created(graph: &FileGraph, call: &Call) -> Vec<String> {
    graph
        .calls
        .iter()
        .filter(|c| {
            c.kind == "new"
                && c.line == call.line
                && c.container == call.container
                && c.caller == call.caller
        })
        .map(|c| {
            // a feloldatlan (osztály nélküli) `resolved` puszta név is lehet: azt a `use` / névtér oldja fel
            match c.resolved.as_deref() {
                Some(full) if full.contains('\\') => full.trim_start_matches('\\').to_owned(),
                Some(short) => resolve(graph, short),
                None => resolve(graph, &c.target),
            }
        })
        .collect()
}

/// A `Listeners` névtér `handle(Event $e)` / `__invoke(Event $e)` metódusai (auto-discovery).
fn auto_listeners(graph: &FileGraph, namespace: &str, found: &mut Vec<Listener>) {
    for method in graph
        .methods
        .iter()
        .filter(|m| m.name == "handle" || m.name == "__invoke")
    {
        let Some(container) = method.container.as_deref() else {
            continue;
        };
        let Some(event) = method.params.first().and_then(|p| param_type(graph, p)) else {
            continue;
        };
        found.push(Listener {
            event,
            class: qualify(namespace, container),
            method: method.name.clone(),
            via: format!("{}({})", method.name, first_param_short(method)),
            registered: None,
        });
    }
}

/// Az `Event::listen(E::class, L::class)` hívások figyelői.
fn listen_calls(
    path: &str,
    graph: &FileGraph,
    classes: &HashMap<String, ClassInfo>,
    handler: &dyn Fn(&str) -> String,
    found: &mut Vec<Listener>,
) {
    for call in &graph.calls {
        // 2. `Event::listen(E::class, L::class)`: a két `X::class` hivatkozás ugyanazon a soron
        if call.kind == "static_call" && call.target.ends_with("Event::listen") {
            // a `[L::class, 'm']` tömb két hivatkozást ad: `L::m` (kezelő) és `L`; a sima osztályok az
            // event és a figyelő, a `X::m` alak a figyelő metódusa
            let all = class_refs(graph, call);
            let (methods, refs): (Vec<String>, Vec<String>) =
                all.into_iter().partition(|r| r.contains("::"));
            let method_of = |listener: &str| {
                methods
                    .iter()
                    .find_map(|m| {
                        m.rsplit_once("::")
                            .filter(|(class, _)| *class == listener)
                            .map(|(_, name)| name.to_owned())
                    })
                    .unwrap_or_else(|| handler(listener))
            };
            let registered = Some((path.to_owned(), call.line));
            if let [event, listener, ..] = refs.as_slice() {
                found.push(Listener {
                    event: event.clone(),
                    class: listener.clone(),
                    method: method_of(listener),
                    via: format!("Event::listen L{}", call.line),
                    registered,
                });
            } else if let [listener] = refs.as_slice() {
                // string-nevű event: `Event::listen('order.archived', [L::class, 'onArchived'])` vagy
                // `Event::listen('x', L::class)`; a closure nem linkelhető (nincs `X::class`)
                let strings: Vec<&str> = strings_at(graph, call).collect();
                let Some(event) = strings.iter().find(|s| is_event_name(s)) else {
                    continue;
                };
                let method = strings
                    .iter()
                    .find(|s| {
                        classes
                            .get(listener)
                            .is_some_and(|i| i.methods.contains(**s))
                    })
                    .map_or_else(|| method_of(listener), |m| (*m).to_owned());
                found.push(Listener {
                    event: (*event).to_owned(),
                    class: listener.clone(),
                    method,
                    via: format!("Event::listen L{}", call.line),
                    registered,
                });
            }
        }
    }
}

/// Az `$listen` tömb (EventServiceProvider): a kulcs (event: osztály vagy string-név) után a figyelői, sorrendben.
fn listen_property(
    path: &str,
    graph: &FileGraph,
    handler: &dyn Fn(&str) -> String,
    found: &mut Vec<Listener>,
) {
    // (sor, osztály-e, név); azonos sorban a kulcs-string előbb áll, mint az érték-osztály
    let mut items: Vec<(u32, bool, String)> = graph
        .calls
        .iter()
        .filter(|c| c.kind == "class_ref" && c.caller.as_deref() == Some("__top__"))
        .map(|c| {
            let class = c.resolved.clone().unwrap_or_else(|| c.target.clone());
            (c.line, true, class)
        })
        .chain(
            graph
                .strings
                .iter()
                .filter(|s| s.caller.as_deref() == Some("__top__") && is_event_name(&s.value))
                .map(|s| (s.line, false, s.value.clone())),
        )
        .collect();
    items.sort_by_key(|(line, is_class, _)| (*line, *is_class));
    let mut event: Option<String> = None;
    for (line, is_class, name) in items {
        // sztring-kulcs vagy `Events` névtérbeli osztály: új esemény kezdődik
        if !is_class || name.split('\\').any(|part| part == "Events") {
            event = Some(name);
        } else if let Some(event) = &event {
            found.push(Listener {
                event: event.clone(),
                class: name.clone(),
                method: handler(&name),
                via: format!("$listen L{line}"),
                registered: Some((path.to_owned(), line)),
            });
        }
    }
}

/// A `Providers` mappában álló fájl összes osztálya, máshol a `ServiceProvider`-ből származóké (nevek).
fn provider_containers(path: &str, graph: &FileGraph) -> Vec<String> {
    let unix = path.replace('\\', "/");
    let by_path = unix.contains("app/Providers/");
    graph
        .containers
        .iter()
        .filter(|c| {
            c.kind == "class"
                && (by_path
                    || c.extends
                        .iter()
                        .flatten()
                        .any(|parent| parent.ends_with("ServiceProvider")))
        })
        .map(|c| c.name.clone())
        .collect()
}

/// A konténer-bekötő hívás fajtája: `->bind|singleton|scoped(…)` (és `…If`), `->instance(…)` az `app` / `$app` /
/// `$this->app` fogadón, vagy az `App::` homlokzaton.
fn binder_of(call: &Call) -> Option<BindKind> {
    let facade = match call.kind.as_str() {
        "method_call" | "nullsafe_method_call" => false,
        "static_call" => true,
        _ => return None,
    };
    let name = call.target.rsplit("::").next().unwrap_or(&call.target);
    let kind = match name.to_ascii_lowercase().as_str() {
        "bind" | "bindif" => BindKind::Bind,
        "singleton" | "singletonif" => BindKind::Singleton,
        "scoped" | "scopedif" => BindKind::Scoped,
        "instance" => BindKind::Instance,
        _ => return None,
    };
    let on_app = if facade {
        let target = call.resolved.as_deref().unwrap_or(&call.target);
        target
            .rsplit_once("::")
            .is_some_and(|(class, _)| class.rsplit('\\').next() == Some("App"))
    } else {
        // `app()->scoped(…)`: a fogadó kifejezés (`<expr>`) is lehet a konténer
        call.on
            .as_deref()
            .is_none_or(|on| on == "<expr>" || on.to_ascii_lowercase().contains("app"))
    };
    on_app.then_some(kind)
}

/// Az `X::class` hivatkozás teljes neve; a `[X::class, 'm']` (`X::m`) nem osztály-hivatkozás.
fn ref_name(graph: &FileGraph, call: &Call) -> Option<String> {
    if call.target.contains("::") && call.resolved.is_none() {
        return None;
    }
    let name = match call.resolved.as_deref() {
        Some(resolved) => resolved.trim_start_matches('\\').to_owned(),
        None => resolve(graph, &call.target),
    };
    (!name.contains("::")).then_some(name)
}

/// A regisztrált szolgáltatók, sorrendben: `config/app.php`, `bootstrap/providers.php`, `bootstrap/app.php`
/// osztály-hivatkozásai és az `->register(X::class)` hívások. `None`, ha a lista nem látszik (egyik fájl sincs, vagy
/// nincs benne szolgáltató): akkor minden szolgáltató számít.
fn registered_providers(php: &[(&str, &FileGraph)]) -> Option<Vec<String>> {
    let mut list: Vec<String> = Vec::new();
    let mut listed = false;
    for &(path, graph) in php {
        let unix = path.replace('\\', "/");
        let listing = [
            "config/app.php",
            "bootstrap/providers.php",
            "bootstrap/app.php",
        ]
        .iter()
        .any(|file| unix == *file || unix.ends_with(&format!("/{file}")));
        let registers: HashSet<(Option<&str>, Option<&str>, u32)> = graph
            .calls
            .iter()
            .filter(|c| {
                c.kind == "method_call"
                    && c.target.eq_ignore_ascii_case("register")
                    && c.on
                        .as_deref()
                        .is_none_or(|on| on.to_ascii_lowercase().contains("app"))
            })
            .map(|c| (c.container.as_deref(), c.caller.as_deref(), c.line))
            .collect();
        for call in graph.calls.iter().filter(|c| c.kind == "class_ref") {
            let by_register =
                registers.contains(&(call.container.as_deref(), call.caller.as_deref(), call.line));
            if !listing && !by_register {
                continue;
            }
            let Some(name) = ref_name(graph, call) else {
                continue;
            };
            listed |= listing && name.contains("Provider");
            if !list.contains(&name) {
                list.push(name);
            }
        }
    }
    listed.then_some(list)
}

/// Egy szolgáltató-fájl bekötései: a `$bindings` / `$singletons` tömb (a `class_ref`-ek párban, a property és a
/// következő tag között), és a bind-hívások. `text`: a fájl forrása (a hívás sor-tartományához és az első
/// argumentum sztring-voltához); nélküle a hívás csak a saját sora.
fn provider_bindings(
    path: &str,
    graph: &FileGraph,
    containers: &[String],
    text: Option<&str>,
    out: &mut Vec<Binding>,
) {
    let namespace = graph.namespace.as_deref().unwrap_or("");
    fn own<'a>(containers: &[String], container: Option<&'a str>) -> Option<&'a str> {
        container.filter(|c| containers.iter().any(|x| x == c))
    }
    for prop in &graph.properties {
        let kind = match prop.name.as_str() {
            "bindings" => BindKind::Bind,
            "singletons" => BindKind::Singleton,
            _ => continue,
        };
        let Some(container) = own(containers, prop.container.as_deref()) else {
            continue;
        };
        // a tömb a következő tag soráig tart
        let end = graph
            .properties
            .iter()
            .filter(|p| p.container.as_deref() == Some(container))
            .map(|p| p.line)
            .chain(
                graph
                    .methods
                    .iter()
                    .filter(|m| m.container.as_deref() == Some(container))
                    .map(|m| m.line),
            )
            .filter(|&line| line > prop.line)
            .min()
            .unwrap_or(u32::MAX);
        let refs: Vec<(u32, String)> = graph
            .calls
            .iter()
            .filter(|c| {
                c.kind == "class_ref"
                    && c.caller.as_deref() == Some("__top__")
                    && c.container.as_deref() == Some(container)
                    && (prop.line..end).contains(&c.line)
            })
            .filter_map(|c| Some((c.line, ref_name(graph, c)?)))
            .collect();
        for pair in refs.as_chunks::<2>().0 {
            out.push(Binding {
                abstract_key: pair[0].1.clone(),
                concrete_key: Some(pair[1].1.clone()),
                context: None,
                kind,
                site: (path.to_owned(), pair[0].0),
                dynamic: false,
                names: Vec::new(),
                names_complete: false,
                closure: false,
                provider: qualify(namespace, container),
            });
        }
    }
    let lines: Vec<&str> = text.map(|t| t.lines().collect()).unwrap_or_default();
    for call in &graph.calls {
        let Some(kind) = binder_of(call) else {
            continue;
        };
        let Some(container) = own(containers, call.container.as_deref()) else {
            continue;
        };
        let name = call
            .target
            .rsplit("::")
            .next()
            .unwrap_or(&call.target)
            .to_ascii_lowercase();
        // a sztring-kulcsú bekötés (`bind('mailer', …)`) nem osztály-absztrakció
        if first_argument_is_string(&lines, call.line, &name) {
            continue;
        }
        let end = if lines.is_empty() {
            call.line
        } else {
            call_end(&lines, call.line, &name)
        };
        let refs: Vec<String> = graph
            .calls
            .iter()
            .filter(|c| {
                c.kind == "class_ref"
                    && c.container.as_deref() == Some(container)
                    && c.caller == call.caller
                    && (call.line..=end).contains(&c.line)
            })
            .filter_map(|c| ref_name(graph, c))
            .collect();
        let (abstract_key, concrete) = match (kind, refs.as_slice()) {
            (_, []) => continue,
            (BindKind::Instance, [first, ..]) => (first.clone(), None),
            (_, [first, second]) => (first.clone(), Some(second.clone())),
            (_, [first]) => match closure_concrete(graph, call, end) {
                Some(concrete) => (first.clone(), concrete),
                // `bind(A::class)`: önmagára köt, nincs mit szűkíteni
                None => continue,
            },
            (_, [first, ..]) => (first.clone(), None),
        };
        let (names, names_complete, closure) = match (concrete.is_none(), kind) {
            (true, BindKind::Instance) | (false, _) => (Vec::new(), false, false),
            (true, _) => match closure_scan(graph, call, end) {
                Some(scan) => (
                    scan.created.union(&scan.referenced).cloned().collect(),
                    !scan.opaque,
                    true,
                ),
                None => (Vec::new(), false, false),
            },
        };
        out.push(Binding {
            abstract_key,
            dynamic: concrete.is_none(),
            concrete_key: concrete,
            context: None,
            kind,
            site: (path.to_owned(), call.line),
            provider: qualify(namespace, container),
            names,
            names_complete,
            closure,
        });
    }
}

/// A bekötő hívás closure-argumentumának konkrét osztálya. `None`: nincs closure az argumentumok közt;
/// `Some(None)`: dinamikus (több vagy nincs `new`, elágazás, beágyazott closure, `->driver()` jellegű hívás);
/// `Some(Some(B))`: a closure törzse pontosan egy `new B(…)` (vagy egy `$app->make(B::class)` / `B::class`).
/// A closure-bekötés törzsének ujjlenyomata.
struct ClosureScan {
    created: BTreeSet<String>,
    referenced: BTreeSet<String>,
    /// beágyazott closure vagy idegen hívás: a megnevezett osztályok nem teljesek
    opaque: bool,
    /// elágazás is van a törzsben
    branching: bool,
    /// a deklarált visszatérési típus, ha osztály (`fn (): Foo => …`)
    declared: Option<String>,
}

fn closure_scan(graph: &FileGraph, bind: &Call, end: u32) -> Option<ClosureScan> {
    let closure = graph.methods.iter().find(|m| {
        m.kind.as_deref() == Some("closure")
            && m.container == bind.container
            && (bind.line..=end).contains(&m.line)
            && graph
                .closure_of(m.container.as_deref(), &m.name)
                .is_some_and(|meta| Some(meta.enclosing.as_str()) == bind.caller.as_deref())
    })?;
    let own: Vec<&Call> = graph
        .calls
        .iter()
        .filter(|c| {
            c.container == bind.container && c.caller.as_deref() == Some(closure.name.as_str())
        })
        .collect();
    let opaque = own.iter().any(|c| c.kind == "closure" || foreign_call(c));
    let branching = graph.control_flow.iter().any(|f| {
        f.container == bind.container && f.caller.as_deref() == Some(closure.name.as_str())
    });
    let names = |kind: &str| -> BTreeSet<String> {
        own.iter()
            .filter(|c| c.kind == kind)
            .filter_map(|c| ref_name(graph, c))
            .collect()
    };
    Some(ClosureScan {
        created: names("new"),
        referenced: names("class_ref"),
        opaque,
        branching,
        declared: closure
            .return_type
            .as_deref()
            .and_then(|t| declared_class(graph, t)),
    })
}

fn closure_concrete(graph: &FileGraph, bind: &Call, end: u32) -> Option<Option<String>> {
    let scan = closure_scan(graph, bind, end)?;
    let complex = scan.opaque || scan.branching;
    let body = match (complex, scan.created.len(), scan.referenced.len()) {
        (false, 1, _) => scan.created.into_iter().next(),
        (false, 0, 1) => scan.referenced.into_iter().next(),
        _ => None,
    };
    Some(match (body, scan.declared) {
        // eltérő típus és törzs: a törzs osztálya (a hívó bizonytalanként kezeli)
        (Some(body), _) => Some(body),
        (None, Some(declared)) if !complex => Some(declared),
        _ => None,
    })
}

/// A deklarált típus osztálynévként (beépített és összetett típusok nélkül).
fn declared_class(graph: &FileGraph, declared: &str) -> Option<String> {
    let name = declared.trim().trim_start_matches('?');
    let builtin = matches!(
        name.to_ascii_lowercase().as_str(),
        "void"
            | "int"
            | "string"
            | "bool"
            | "float"
            | "array"
            | "mixed"
            | "callable"
            | "iterable"
            | "object"
            | "self"
            | "static"
            | "parent"
            | "null"
            | "never"
            | "false"
            | "true"
            | "closure"
    );
    (!name.is_empty() && !builtin && !name.contains(['|', '&', '(']))
        .then(|| resolve(graph, name).trim_start_matches('\\').to_owned())
}

/// A closure-törzs olyan metódus- / statikus hívása, amely nem a konténer feloldása (`make`, `get`, `resolve`):
/// az eredmény nem biztos, hogy a hivatkozott osztály.
fn foreign_call(call: &Call) -> bool {
    let name = call.target.rsplit("::").next().unwrap_or(&call.target);
    let resolver = matches!(
        name.to_ascii_lowercase().as_str(),
        "make" | "makewith" | "get" | "resolve"
    );
    match call.kind.as_str() {
        "method_call" | "nullsafe_method_call" => !resolver,
        "static_call" => {
            let target = call.resolved.as_deref().unwrap_or(&call.target);
            let on_app = target
                .rsplit_once("::")
                .is_some_and(|(class, _)| class.rsplit('\\').next() == Some("App"));
            !(resolver && on_app)
        }
        _ => false,
    }
}

/// A `line` sorban kezdődő `name(` hívás első argumentuma sztring-literál-e (idézőjellel kezdődik).
fn first_argument_is_string(lines: &[&str], line: u32, name: &str) -> bool {
    let first = (line as usize).saturating_sub(1);
    let Some(text) = lines.get(first) else {
        return false;
    };
    let lower = text.to_ascii_lowercase();
    let Some(open) = lower.find(&format!("{name}(")) else {
        return false;
    };
    let rest = &text[open + name.len() + 1..];
    std::iter::once(rest)
        .chain(lines.iter().skip(first + 1).copied())
        .flat_map(str::chars)
        .find(|c| !c.is_whitespace())
        .is_some_and(|c| c == '\'' || c == '"')
}

/// A `line` sorban kezdődő `name(…)` hívás utolsó sora (a zárójelek párosításával; a string-literálok zárójelei nem
/// számítanak). Ha a hívás nem található vagy nem zárul le a korláton belül, a kezdősor.
fn call_end(lines: &[&str], line: u32, name: &str) -> u32 {
    const MAX_LINES: usize = 60;
    let first = (line as usize).saturating_sub(1);
    let Some(start) = lines.get(first).and_then(|text| {
        text.to_ascii_lowercase()
            .find(&format!("{name}("))
            .map(|at| at + name.len())
    }) else {
        return line;
    };
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (offset, text) in lines.iter().skip(first).take(MAX_LINES).enumerate() {
        let from = if offset == 0 { start } else { 0 };
        let mut escaped = false;
        for c in text[from..].chars() {
            match quote {
                Some(_) if escaped => escaped = false,
                Some(_) if c == '\\' => escaped = true,
                Some(open) if c == open => quote = None,
                Some(_) => {}
                None if c == '\'' || c == '"' => quote = Some(c),
                None if c == '(' => depth += 1,
                None if c == ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return line + offset as u32;
                    }
                }
                None => {}
            }
        }
    }
    line
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_bindings;
