//! Route / action lookups for the `trace` command (`crate::packages::frameworks::trace`): which routes a target names
//! (route name, `GET:/uri`, a concrete URI, `Controller::method`), and what the controller action behind a route
//! validates and touches. Everything comes from the tables the other views already build (route table, model
//! catalogue) plus the controller's source text; nothing is parsed twice in a different way.
//!
//! A hívás-követés (`AppCalls`): a controller-akcióból (és bármely projekt-osztály belépő metódusából) feloldott
//! projekt-osztály hívások egy-két szinten, tömören — `calls CancelEventRegistration::handle  fájl:sor → models … ·
//! notifies …`. A bemenet a projekt-gráf szűkített hívásai (a feloldott cél), más nem.
//!
//! A route kliens-oldali hívói (`called from resources/js/api/refunds.ts:10 requestRefund ← Create.vue:10 submit`): a
//! JS / Vue fájlok HTTP-kérései (`super::http::ClientRequest`) a route-táblára illesztve, és egy szinttel feljebb az,
//! aki a kérést küldő függvényt hívja.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use regex::Regex;

use super::super::files::ProjectFiles;
use super::http::ClientRequest;
use super::routes::{Action, Route, short_class, strip_comments};
use super::{Laravel, has_verb, rules};
use crate::model::{Call, FileGraph};

/// Egy akció alatt legfeljebb ennyi `calls` sor (a többi egy `calls +N` sorban).
const MAX_CALL_LINES: usize = 8;
/// A hívás-követés mélysége (az akcióból hívott metódus, és amit az hív).
const MAX_CALL_DEPTH: usize = 2;
/// Egy metódusból legfeljebb ennyi hívott metódus követése szintenként.
const MAX_FOLLOWED: usize = 6;
/// Egy metódus hatásköréhez legfeljebb ennyi saját segédmetódus számít.
const MAX_HELPERS: usize = 8;
/// Egy listában (modellek, értesítések) legfeljebb ennyi név, a többi `+N`.
const MAX_EFFECT_NAMES: usize = 4;
/// Osztály-célnál legfeljebb ennyi belépő metódus és metódusonként ennyi hívó.
const MAX_ENTRIES: usize = 4;
const MAX_CALLERS: usize = 3;
/// A route `called from` sorában legfeljebb ennyi kliens-oldali hívási hely (a többi `+N`).
const MAX_CLIENT_SITES: usize = 2;
/// A szokásos belépő metódusok (akció-osztály, job, invokálható osztály).
const ENTRY_METHODS: [&str; 6] = ["handle", "__invoke", "execute", "run", "process", "perform"];
/// A névtér-szegmensek, amelyek osztálya nem követett hívás (adat, üzenet, kivétel): a hatásuk külön látszik.
const PASSIVE_SEGMENTS: [&str; 9] = [
    "Models",
    "Notifications",
    "Events",
    "Mail",
    "Jobs",
    "Enums",
    "Exceptions",
    "Requests",
    "Resources",
];

/// A sor végi jel (a sima `trace` belső jelölése, a kimenetbe nem kerül): utána a metódus osztálya (teljes név), újabb
/// jel, majd a hatáskör metódusai vesszővel. A `trace` az ilyen sor alá írja a kiváltott eventek figyelőit és az
/// indított jobokat (a hívásgráf bekötés-éleiből), a jelet pedig levágja.
pub(crate) const WIRE_MARK: char = '\u{1}';

/// Eventet válthat ki vagy jobot indíthat-e a hívás: `event(..)` / `dispatch(..)` függvény, `…dispatch…` nevű
/// metódus (`X::dispatch`, `Event::dispatch`, `$bus->dispatch`), vagy egy `Events` / `Jobs` névterű osztály
/// példányosítása. Bő becslés: csak azt dönti el, megéri-e a hívásgráfot megnyitni.
fn is_trigger(call: &Call) -> bool {
    let name = call
        .target
        .rsplit(['>', ':', '.', '\\'])
        .next()
        .unwrap_or(&call.target)
        .to_ascii_lowercase();
    match call.kind.as_str() {
        "func_call" => matches!(
            name.as_str(),
            "event" | "dispatch" | "dispatch_sync" | "broadcast"
        ),
        "method_call" | "nullsafe_method_call" | "static_call" => name.starts_with("dispatch"),
        "new" => {
            let class = call.resolved.as_deref().unwrap_or(&call.target);
            matches!(effect_label(class), Some("fires" | "dispatches"))
        }
        _ => false,
    }
}

/// Egy metódus helye az osztályában.
#[derive(Debug, Clone)]
struct MethodAt {
    name: String,
    line: u32,
    public: bool,
}

/// Egy hívás az osztály egyik metódusából: a cél osztálya (teljes név) és metódusa; `created`: `new X(..)`.
#[derive(Debug, Clone)]
struct Callee {
    caller: String,
    class: String,
    method: String,
    line: u32,
    created: bool,
}

/// Egy projekt-osztály a hívás-követéshez.
#[derive(Debug, Clone)]
struct ClassCalls {
    rel: String,
    /// `class` / `interface` / `trait` / `enum`.
    kind: String,
    line: u32,
    methods: Vec<MethodAt>,
    calls: Vec<Callee>,
    /// A metódusok, amelyek törzse eventet válthat ki vagy jobot indíthat (`is_trigger`).
    triggers: BTreeSet<String>,
}

impl ClassCalls {
    fn method(&self, name: &str) -> Option<&MethodAt> {
        self.methods.iter().find(|method| method.name == name)
    }

    /// A belépő metódusok: a szokásos nevűek (`handle`, `__invoke` …), ha nincs ilyen, minden publikus metódus.
    fn entry_methods(&self) -> Vec<&MethodAt> {
        let named: Vec<&MethodAt> = self
            .methods
            .iter()
            .filter(|method| method.public && ENTRY_METHODS.contains(&method.name.as_str()))
            .collect();
        if !named.is_empty() {
            return named;
        }
        self.methods
            .iter()
            .filter(|method| method.public && !method.name.starts_with("__"))
            .collect()
    }
}

/// Egy projekt-modulra feloldott JS-hívás: a cél (`resources/js/api/refunds.ts::requestRefund`), a hívó függvény és a
/// sor.
#[derive(Debug, Clone)]
struct ModuleUse {
    target: String,
    caller: String,
    line: u32,
}

/// Egy JS / TS / Vue fájl a route kliens-oldali hívóihoz.
#[derive(Debug, Clone)]
struct ClientFile {
    rel: String,
    /// A fájl modul-kulcsa (a projekthez relatív út, ahogy az import-célokban áll).
    module: Option<String>,
    requests: Vec<ClientRequest>,
    uses: Vec<ModuleUse>,
}

/// A projekt PHP-osztályainak feloldott hívásai (a `trace` hívás-követéséhez): a projekt-gráf fájljaiból töltve.
#[derive(Debug, Default)]
pub(crate) struct AppCalls {
    classes: BTreeMap<String, ClassCalls>,
    /// Interfész (teljes név) → a megvalósító projekt-osztályok.
    implementers: HashMap<String, Vec<String>>,
    /// A JS / Vue fájlok HTTP-kérései és modul-hívásai (a route `called from` sorához).
    clients: Vec<ClientFile>,
    /// A sorok végére kerüljön-e a `WIRE_MARK` jel (csak a `trace` kéri, amely a jelet fel is oldja).
    mark_wires: bool,
}

/// A név teljes alakja a fájl névterében és `use`-aival.
fn qualify_in(graph: &FileGraph, namespace: &str, raw: &str) -> String {
    if let Some(full) = raw.strip_prefix('\\') {
        return full.to_owned();
    }
    let (head, rest) = match raw.split_once('\\') {
        Some((head, rest)) => (head, Some(rest)),
        None => (raw, None),
    };
    match (graph.imports.get(head), rest) {
        (Some(full), Some(rest)) => format!("{}\\{rest}", full.trim_start_matches('\\')),
        (Some(full), None) => full.trim_start_matches('\\').to_owned(),
        (None, _) if namespace.is_empty() => raw.to_owned(),
        (None, _) => format!("{namespace}\\{raw}"),
    }
}

/// A gráf egy hívása követhető alakban; ami nem osztály-metódus hívás vagy nem oldható fel: `None`.
fn callee_of(graph: &FileGraph, namespace: &str, own: &str, call: &Call) -> Option<Callee> {
    let caller = call.caller.clone()?;
    let (class, method, created) = match call.kind.as_str() {
        "new" => {
            let class = match call.resolved.as_deref() {
                Some(resolved) => resolved.trim_start_matches('\\').to_owned(),
                None => qualify_in(graph, namespace, &call.target),
            };
            (class, String::new(), true)
        }
        "method_call" | "nullsafe_method_call" | "static_call" => {
            if let Some((class, method)) = call
                .resolved
                .as_deref()
                .and_then(|resolved| resolved.rsplit_once("::"))
            {
                (
                    class.trim_start_matches('\\').to_owned(),
                    method.to_owned(),
                    false,
                )
            } else if call.kind == "static_call" {
                let (class, method) = call.target.rsplit_once("::")?;
                let class = match class {
                    "self" | "static" => own.to_owned(),
                    "parent" => return None,
                    other => qualify_in(graph, namespace, other),
                };
                (class, method.to_owned(), false)
            } else if call.category == "internal_helper" {
                // `$this->segéd()`: a saját osztály metódusa
                let method = call.target.rsplit(['>', '.', ':']).next()?;
                (own.to_owned(), method.to_owned(), false)
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(Callee {
        caller,
        class,
        method,
        line: call.line,
        created,
    })
}

/// A létrehozott / kiváltott osztály hatása a névtere szerint (`notifies`, `fires`, `dispatches`, `mails`).
fn effect_label(class: &str) -> Option<&'static str> {
    class.split('\\').find_map(|segment| match segment {
        "Notifications" => Some("notifies"),
        "Events" => Some("fires"),
        "Jobs" => Some("dispatches"),
        "Mail" => Some("mails"),
        _ => None,
    })
}

/// Legfeljebb `MAX_EFFECT_NAMES` név, a többi `, +N`.
fn listed(names: &[String]) -> String {
    let mut text = names
        .iter()
        .take(MAX_EFFECT_NAMES)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > MAX_EFFECT_NAMES {
        text.push_str(&format!(", +{}", names.len() - MAX_EFFECT_NAMES));
    }
    text
}

impl AppCalls {
    /// Egy PHP-fájl (a gyökérhez relatív út és a gráfja) osztályai és hívásaik; névtér nélküli fájl és a `vendor/`
    /// kimarad (csak a projekt saját osztályai követhetők).
    pub(crate) fn add_file(&mut self, rel: &str, graph: &FileGraph) {
        let Some(namespace) = graph.namespace.as_deref() else {
            return;
        };
        if rel.starts_with("vendor/") {
            return;
        }
        let namespace = namespace.trim_matches('\\');
        for container in &graph.containers {
            let name = container.name.as_str();
            let full = format!("{namespace}\\{name}");
            let methods = graph
                .methods
                .iter()
                .filter(|method| method.container.as_deref() == Some(name))
                .map(|method| MethodAt {
                    name: method.name.clone(),
                    line: method.line,
                    public: method
                        .visibility
                        .as_deref()
                        .is_none_or(|visibility| visibility == "public"),
                })
                .collect();
            let calls = graph
                .calls
                .iter()
                .filter(|call| call.container.as_deref() == Some(name))
                .filter_map(|call| callee_of(graph, namespace, &full, call))
                .collect();
            let triggers = graph
                .calls
                .iter()
                .filter(|call| call.container.as_deref() == Some(name) && is_trigger(call))
                .filter_map(|call| call.caller.clone())
                .collect();
            for interface in container.implements.iter().flatten() {
                // a gráf már teljes nevet ad; a puszta név a fájl névterében és `use`-aival értendő
                let interface = if interface.contains('\\') {
                    interface.trim_start_matches('\\').to_owned()
                } else {
                    qualify_in(graph, namespace, interface)
                };
                let list = self.implementers.entry(interface).or_default();
                if !list.contains(&full) {
                    list.push(full.clone());
                }
            }
            self.classes.insert(
                full,
                ClassCalls {
                    rel: rel.to_owned(),
                    kind: container.kind.clone(),
                    line: container.line,
                    methods,
                    calls,
                    triggers,
                },
            );
        }
    }

    /// Innentől a hatás-sorok végére `WIRE_MARK` jel kerül, ha a metódus eventet válthat ki / jobot indíthat (a
    /// hívó oldja fel és vágja le: `trace`).
    pub(crate) fn mark_wires(&mut self) {
        self.mark_wires = true;
    }

    /// A `WIRE_MARK` jel a metódus sorának végére: `\u{1}Teljes\Osztály\u{1}metódus,segéd`; üres, ha a jelölés nincs
    /// bekapcsolva, az osztály ismeretlen, vagy a metódus hatásköre biztosan nem vált ki eventet / jobot.
    pub(crate) fn wire_mark(&self, class: &str, method: &str) -> String {
        if !self.mark_wires {
            return String::new();
        }
        let Some(class) = self.find_class(class) else {
            return String::new();
        };
        let Some(info) = self.classes.get(class) else {
            return String::new();
        };
        let scope = self.scope(class, method);
        if !scope.iter().any(|name| info.triggers.contains(name)) {
            return String::new();
        }
        format!("{WIRE_MARK}{class}{WIRE_MARK}{}", scope.join(","))
    }

    /// Egy JS / TS / Vue fájl (a gyökérhez relatív út, a lemezbeli út és a gráfja): a HTTP-kérései — a forrásából,
    /// csak ha van kliens-hívása URI-alakú céllal — és a projekt-modulra feloldott hívásai. Más fájl és a
    /// `node_modules/` kimarad.
    pub(crate) fn add_client(
        &mut self,
        rel: &str,
        path: &std::path::Path,
        graph: &FileGraph,
        files: &dyn ProjectFiles,
    ) {
        if !ClientRequest::is_client_file(rel) || rel.contains("node_modules/") {
            return;
        }
        let requests = if ClientRequest::any(graph) {
            files
                .read(path)
                .map(|text| ClientRequest::scan(rel, graph, &text))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let uses: Vec<ModuleUse> = graph
            .calls
            .iter()
            .filter(|call| matches!(call.kind.as_str(), "func_call" | "method_call"))
            .filter_map(|call| {
                let resolved = call.resolved.as_deref()?;
                let (file, _) = resolved.rsplit_once("::")?;
                // csak a projekt saját modulja (fájl-kulcs: kiterjesztéssel), a csomag nem
                ClientRequest::is_client_file(file).then(|| ModuleUse {
                    target: resolved.replace('\\', "/"),
                    caller: call.caller.clone().unwrap_or_default(),
                    line: call.line,
                })
            })
            .collect();
        if requests.is_empty() && uses.is_empty() {
            return;
        }
        self.clients.push(ClientFile {
            rel: rel.to_owned(),
            module: graph
                .module
                .as_ref()
                .map(|module| module.replace('\\', "/")),
            requests,
            uses,
        });
    }

    /// Aki a `module` fájl `name` függvényét hívja (az első ilyen hely): `Create.vue:10 submit`.
    fn client_caller(&self, module: &str, name: &str) -> Option<String> {
        let target = format!("{module}::{name}");
        self.clients.iter().find_map(|file| {
            let used = file.uses.iter().find(|used| used.target == target)?;
            let base = file.rel.rsplit('/').next().unwrap_or(&file.rel);
            Some(if used.caller.is_empty() || used.caller == "__top__" {
                format!("{base}:{}", used.line)
            } else {
                format!("{base}:{} {}", used.line, used.caller)
            })
        })
    }

    /// A cél osztálya teljes névvel: a teljes név maga, vagy a rövid név, ha a projektben egyetlen ilyen osztály van.
    fn find_class(&self, name: &str) -> Option<&str> {
        let name = name.trim_start_matches('\\');
        if let Some((full, _)) = self.classes.get_key_value(name) {
            return Some(full.as_str());
        }
        if name.is_empty() || name.contains('\\') {
            return None;
        }
        let mut hits = self.classes.keys().filter(|full| short_class(full) == name);
        let first = hits.next()?;
        hits.next().is_none().then_some(first.as_str())
    }

    /// Az interfész egyetlen megvalósítója (a konténer ezt adja be); más esetben maga az osztály.
    fn concrete<'a>(&'a self, class: &'a str) -> &'a str {
        let interface = self
            .classes
            .get(class)
            .is_some_and(|info| info.kind == "interface");
        match self.implementers.get(class).map(Vec::as_slice) {
            Some([only]) if interface => only.as_str(),
            _ => class,
        }
    }

    /// A metódus hatásköre: maga és a belőle (tranzitívan) hívott saját segédmetódusok.
    fn scope(&self, class: &str, method: &str) -> Vec<String> {
        let mut out = vec![method.to_owned()];
        let Some(info) = self.classes.get(class) else {
            return out;
        };
        let mut at = 0;
        while at < out.len() {
            let current = out[at].clone();
            for callee in &info.calls {
                if out.len() < MAX_HELPERS
                    && !callee.created
                    && callee.caller == current
                    && callee.class == class
                    && info.method(&callee.method).is_some()
                    && !out.contains(&callee.method)
                {
                    out.push(callee.method.clone());
                }
            }
            at += 1;
        }
        out
    }

    /// A metódus hatásköréből hívott, követhető projekt-metódusok (osztály, metódus) a hívás sora szerint: más
    /// projekt-osztály létező metódusa; a modellek, üzenet-osztályok, enumok és kivételek nem (`is_model`: a
    /// modell-katalógus szerint modell-e).
    fn followed(
        &self,
        class: &str,
        method: &str,
        is_model: &dyn Fn(&str) -> bool,
    ) -> Vec<(String, String)> {
        let Some(info) = self.classes.get(class) else {
            return Vec::new();
        };
        let scope = self.scope(class, method);
        let mut calls: Vec<&Callee> = info
            .calls
            .iter()
            .filter(|callee| !callee.created && scope.contains(&callee.caller))
            .collect();
        calls.sort_by_key(|callee| callee.line);
        let mut out: Vec<(String, String)> = Vec::new();
        for callee in calls {
            let target = self.concrete(&callee.class);
            let passive = target
                .split('\\')
                .any(|segment| PASSIVE_SEGMENTS.contains(&segment));
            if target == class || passive || is_model(target) {
                continue;
            }
            let known = self.classes.get(target).is_some_and(|other| {
                other.kind != "enum"
                    && other.kind != "interface"
                    && other.method(&callee.method).is_some()
            });
            let pair = (target.to_owned(), callee.method.clone());
            if known && !out.contains(&pair) {
                out.push(pair);
            }
        }
        out.truncate(MAX_FOLLOWED);
        out
    }

    /// A metódus hatásköréből létrehozott / kiváltott üzenet-osztályok hatásonként (`notifies X`), a hívás
    /// sorrendjében.
    fn effects(&self, class: &str, method: &str) -> Vec<String> {
        let Some(info) = self.classes.get(class) else {
            return Vec::new();
        };
        let scope = self.scope(class, method);
        let mut groups: Vec<(&'static str, Vec<String>)> = Vec::new();
        for callee in &info.calls {
            let fired =
                callee.created || callee.method.to_ascii_lowercase().starts_with("dispatch");
            if !fired || !scope.contains(&callee.caller) {
                continue;
            }
            let Some(label) = effect_label(&callee.class) else {
                continue;
            };
            let name = short_class(&callee.class).to_owned();
            match groups.iter().position(|(have, _)| *have == label) {
                Some(at) => {
                    if !groups[at].1.contains(&name) {
                        groups[at].1.push(name);
                    }
                }
                None => groups.push((label, vec![name])),
            }
        }
        groups
            .into_iter()
            .map(|(label, names)| format!("{label} {}", listed(&names)))
            .collect()
    }

    /// Akik a metódust hívják: (osztály, metódus) párok, osztálynév szerint; az interfészen át hívók is.
    fn callers(&self, class: &str, method: &str) -> Vec<(&str, &str)> {
        let mut out: Vec<(&str, &str)> = Vec::new();
        for (other, info) in &self.classes {
            if other == class {
                continue;
            }
            for callee in &info.calls {
                let pair = (other.as_str(), callee.caller.as_str());
                if !callee.created
                    && callee.method == method
                    && self.concrete(&callee.class) == class
                    && !out.contains(&pair)
                {
                    out.push(pair);
                }
            }
        }
        out
    }
}

/// A `calls` sorok gyűjtője egy akcióra (mélységi bejárás, a már látott metódus nem ismétlődik).
struct Walk<'a> {
    laravel: &'a Laravel,
    calls: &'a AppCalls,
    files: &'a dyn ProjectFiles,
    seen: BTreeSet<(String, String)>,
    lines: Vec<String>,
}

impl Walk<'_> {
    fn visit(&mut self, class: &str, method: &str, depth: usize) {
        let (laravel, calls) = (self.laravel, self.calls);
        let is_model = |name: &str| laravel.is_model_class(name);
        for (next_class, next_method) in calls.followed(class, method, &is_model) {
            if !self.seen.insert((next_class.clone(), next_method.clone())) {
                continue;
            }
            let Some(info) = calls.classes.get(&next_class) else {
                continue;
            };
            let line = info.method(&next_method).map_or(info.line, |at| at.line);
            let indent = "  ".repeat(depth.saturating_sub(1));
            let effects = laravel.effect_text(calls, &next_class, &next_method, self.files);
            self.lines.push(format!(
                "{indent}calls {}::{next_method}  {}:{line}{effects}",
                short_class(&next_class),
                info.rel
            ));
            if depth < MAX_CALL_DEPTH {
                self.visit(&next_class, &next_method, depth + 1);
            }
        }
    }
}

/// What one controller action validates and touches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ActionFacts {
    /// The controller file (project-relative) and the line of the method.
    pub file: String,
    pub line: u32,
    /// The FormRequest classes (short names) the action takes.
    pub requests: Vec<String>,
    /// The validation fields with the required flag (inline rules and FormRequests merged).
    pub rules: Vec<(String, bool)>,
    /// The Eloquent models the action mentions, `Shelf(shelves)`.
    pub models: Vec<String>,
}

/// Does the route URI pattern (`/events/{event}`) accept the concrete (or equally written) URI?
fn uri_fits(pattern: &str, uri: &str) -> bool {
    let a: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let b: Vec<&str> = uri.split('/').filter(|s| !s.is_empty()).collect();
    a.len() == b.len()
        && a.iter()
            .zip(&b)
            .all(|(p, u)| p == u || (p.starts_with('{') && p.ends_with('}')))
}

/// The line (1-based) of `function <method>` in the source, 1 when not found.
fn method_line(text: &str, method: &str) -> u32 {
    let needle = format!("function {method}");
    text.lines()
        .position(|line| {
            line.find(&needle).is_some_and(|at| {
                !line[at + needle.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
        })
        .and_then(|index| u32::try_from(index + 1).ok())
        .unwrap_or(1)
}

impl Laravel {
    /// The `composer.json` PSR-4 map for the class lookup (call once before `action_facts`).
    pub(crate) fn load_psr4(&mut self, files: &dyn ProjectFiles) {
        self.forms.psr4 = super::forms::composer_psr4(&self.root, files);
    }

    /// The routes a target names: a route name (`password.reset`, `route::password.reset`), a verb and URI
    /// (`route:GET:/events/{event}`, `GET:/events/1`), a URI (`/events/{event}`), or a controller action
    /// (`EventController::show`, `EventController@show`, `EventController`).
    pub(crate) fn find_routes(&self, target: &str) -> Vec<&Route> {
        let target = target.trim();
        let name = target
            .strip_prefix("route::")
            .or_else(|| target.strip_prefix("route:"))
            .unwrap_or(target);
        if let Some(&index) = self.table.by_name.get(name) {
            return vec![&self.table.routes[index]];
        }
        if let Some((verb, uri)) = name.split_once(':')
            && !verb.is_empty()
            && verb.chars().all(|c| c.is_ascii_uppercase())
            && uri.starts_with('/')
        {
            return self
                .table
                .routes
                .iter()
                .filter(|route| has_verb(&route.verb, verb) && uri_fits(&route.uri, uri))
                .collect();
        }
        if name.starts_with('/') {
            return self
                .table
                .routes
                .iter()
                .filter(|route| uri_fits(&route.uri, name))
                .collect();
        }
        let (class, method) = match name.split_once("::").or_else(|| name.split_once('@')) {
            Some((class, method)) => (class, Some(method)),
            None => (name, None),
        };
        let class = short_class(class);
        self.table
            .routes
            .iter()
            .filter(|route| {
                matches!(&route.action, Action::Controller { class: c, method: m }
                    if short_class(c) == class && method.is_none_or(|want| want == m))
            })
            .collect()
    }

    /// A route-tábla route-jai (a `scan` után), a tábla sorrendjében.
    pub(crate) fn route_table(&self) -> &[Route] {
        &self.table.routes
    }

    /// A route kliens-oldali hívói egy sorban: `called from resources/js/api/refunds.ts:10 requestRefund ←
    /// Create.vue:10 submit` — a kérés helye és függvénye, és aki azt hívja. Legfeljebb `MAX_CLIENT_SITES` hely (a
    /// többi `+N`), a biztosak elöl; a nem biztos egyezés (sablon-literál URI, előtag-eltérés) előtt `?`. Nincs hívó:
    /// `None`.
    pub(crate) fn called_from(&self, calls: &AppCalls, route: &Route) -> Option<String> {
        let mut sites: Vec<(bool, String)> = Vec::new();
        for file in &calls.clients {
            for request in &file.requests {
                let found = request.routes(&self.table.routes);
                let Some(&(_, sure)) = found.iter().find(|(other, _)| *other == route) else {
                    continue;
                };
                let name = request
                    .caller
                    .as_deref()
                    .filter(|name| *name != "__top__")
                    .unwrap_or("");
                let mut text = format!("{}:{}", file.rel, request.line);
                if !name.is_empty() {
                    text.push(' ');
                    text.push_str(name);
                    // egy szinttel feljebb: aki a kérést küldő függvényt hívja
                    if let Some(module) = &file.module
                        && let Some(up) = calls.client_caller(module, name)
                    {
                        text.push_str(" ← ");
                        text.push_str(&up);
                    }
                }
                if !sure {
                    text.insert_str(0, "? ");
                }
                if !sites.iter().any(|(_, known)| *known == text) {
                    sites.push((sure, text));
                }
            }
        }
        if sites.is_empty() {
            return None;
        }
        // a biztosak elöl (stabil rendezés: azon belül a fájlok sorrendje)
        sites.sort_by_key(|(sure, _)| !*sure);
        let shown: Vec<&str> = sites
            .iter()
            .take(MAX_CLIENT_SITES)
            .map(|(_, text)| text.as_str())
            .collect();
        let mut line = format!("called from {}", shown.join(" · "));
        if sites.len() > MAX_CLIENT_SITES {
            line.push_str(&format!(" +{}", sites.len() - MAX_CLIENT_SITES));
        }
        Some(line)
    }

    /// The routes of one controller action (short class name and method).
    pub(crate) fn routes_of_action(&self, class: &str, method: &str) -> Vec<&Route> {
        self.table
            .routes
            .iter()
            .filter(|route| {
                matches!(&route.action, Action::Controller { class: c, method: m }
                    if short_class(c) == short_class(class) && m == method)
            })
            .collect()
    }

    /// The routes whose handler is the Inertia page (`Route::inertia` and config-generated pages).
    pub(crate) fn routes_of_page(&self, page: &str) -> Vec<&Route> {
        self.table
            .routes
            .iter()
            .filter(|route| {
                matches!(&route.action, Action::Page(p) if p == page)
                    || route.page.as_deref() == Some(page)
            })
            .collect()
    }

    /// Every name a target could have been (for the "did you mean" hint): route names, `VERB /uri`, controller
    /// actions.
    pub(crate) fn trace_candidates(&self) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for route in &self.table.routes {
            if let Some(name) = &route.name {
                out.insert(format!("route::{name}"));
            }
            out.insert(format!("route:{}:{}", route.verb, route.uri));
            if let Action::Controller { class, method } = &route.action {
                out.insert(format!("{}::{method}", short_class(class)));
            }
        }
        out.into_iter().collect()
    }

    /// The source text of a class: the first readable candidate path and its text.
    fn read_class(
        &self,
        class: &str,
        classes: &HashMap<String, String>,
        files: &dyn ProjectFiles,
    ) -> Option<(String, String)> {
        self.class_rels(class, classes).into_iter().find_map(|rel| {
            let text = files.read(&self.root.join(&rel))?;
            Some((rel, text))
        })
    }

    /// What the controller action validates and touches; `None`: the controller file was not found.
    pub(crate) fn action_facts(
        &self,
        class: &str,
        method: &str,
        classes: &HashMap<String, String>,
        files: &dyn ProjectFiles,
    ) -> Option<ActionFacts> {
        let (file, text) = self.read_class(class, classes, files)?;
        let mut facts = ActionFacts {
            line: method_line(&text, method),
            file,
            ..ActionFacts::default()
        };
        let clean = strip_comments(&text);
        let Some((params, body)) = rules::method_parts(&clean, method) else {
            return Some(facts);
        };
        let (imports, namespace) = rules::imports_of(&clean);
        let mut validation = rules::body_validation(&body);
        for ty in rules::param_types(&params) {
            let Some(full) = rules::qualify(&ty, &imports, namespace.as_deref()) else {
                continue;
            };
            let Some((_, request)) = self.read_class(&full, classes, files) else {
                continue;
            };
            let from_request = rules::request_validation(&request);
            if from_request.found {
                facts.requests.push(short_class(&full).to_owned());
                validation.merge(from_request);
            }
        }
        facts.rules = validation
            .rules
            .iter()
            .map(|(field, flags)| (field.clone(), flags.required))
            .collect();
        facts.models = self.models_in(&format!("{params} {body}"));
        Some(facts)
    }

    /// Modell-e az osztály (teljes név) a modell-katalógus szerint.
    fn is_model_class(&self, class: &str) -> bool {
        self.models.data.as_ref().is_some_and(|data| {
            data.models
                .iter()
                .any(|model| model.class.trim_start_matches('\\') == class)
        })
    }

    /// A metódus hatásainak szövege a sor végére: ` → models Event(events) · notifies EventChanged`; hatás nélkül
    /// üres. A modellek a metódus (és saját segédmetódusai) forrásszövegéből, a többi a hívásokból.
    fn effect_text(
        &self,
        calls: &AppCalls,
        class: &str,
        method: &str,
        files: &dyn ProjectFiles,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(info) = calls.classes.get(class)
            && let Some(text) = files.read(&self.root.join(&info.rel))
        {
            let clean = strip_comments(&text);
            let source: String = calls
                .scope(class, method)
                .iter()
                .filter_map(|name| rules::method_parts(&clean, name))
                .map(|(params, body)| format!("{params} {body}\n"))
                .collect();
            let models = self.models_in(&source);
            if !models.is_empty() {
                parts.push(format!("models {}", listed(&models)));
            }
        }
        parts.extend(calls.effects(class, method));
        // a sor végi jel: a `trace` ide írja a figyelők / jobok sorait
        let mark = calls.wire_mark(class, method);
        if parts.is_empty() {
            mark
        } else {
            format!(" → {}{mark}", parts.join(" · "))
        }
    }

    /// A controller-akcióból (vagy bármely projekt-metódusból) hívott projekt-metódusok sorai, legfeljebb két
    /// szinten és `MAX_CALL_LINES` sorban: `calls X::handle  fájl:sor → models … · notifies …`, a második szint két
    /// szóközzel beljebb. `class`: teljes vagy (egyértelmű) rövid név; ismeretlen osztálynál üres.
    pub(crate) fn call_lines(
        &self,
        calls: &AppCalls,
        class: &str,
        method: &str,
        files: &dyn ProjectFiles,
    ) -> Vec<String> {
        let Some(class) = calls.find_class(class) else {
            return Vec::new();
        };
        let mut walk = Walk {
            laravel: self,
            calls,
            files,
            seen: BTreeSet::from([(class.to_owned(), method.to_owned())]),
            lines: Vec::new(),
        };
        walk.visit(class, method, 1);
        let mut lines = walk.lines;
        if lines.len() > MAX_CALL_LINES {
            let rest = lines.len() - (MAX_CALL_LINES - 1);
            lines.truncate(MAX_CALL_LINES - 1);
            lines.push(format!("calls +{rest}"));
        }
        lines
    }

    /// Egy projekt-osztály (`CancelEventRegistration`, `App\Actions\X`, `X::handle`, `X@handle`) nyoma: a fejsor,
    /// belépő metódusonként a hatások, a hívott projekt-metódusok és a hívók (controller-akciónál a route-tal).
    /// `None`: a cél nem a projekt osztálya (vagy a rövid név nem egyértelmű), illetve nincs ilyen metódusa.
    pub(crate) fn class_trace(
        &self,
        calls: &AppCalls,
        target: &str,
        files: &dyn ProjectFiles,
    ) -> Option<Vec<String>> {
        let target = target.trim();
        if target.contains(['/', ' ']) {
            return None;
        }
        let (name, wanted) = match target.split_once("::").or_else(|| target.split_once('@')) {
            Some((name, method)) => (name, Some(method)),
            None => (target, None),
        };
        let class = calls.find_class(name)?;
        let info = calls.classes.get(class)?;
        let entries: Vec<&MethodAt> = match wanted {
            Some(method) => vec![info.method(method)?],
            None => info.entry_methods(),
        };
        let mut lines = vec![format!(
            "{} {}  {}:{}",
            info.kind,
            short_class(class),
            info.rel,
            info.line
        )];
        for entry in entries.iter().take(MAX_ENTRIES) {
            let effects = self.effect_text(calls, class, &entry.name, files);
            lines.push(format!(
                "entry {}  {}:{}{effects}",
                entry.name, info.rel, entry.line
            ));
            lines.extend(self.call_lines(calls, class, &entry.name, files));
            let callers = calls.callers(class, &entry.name);
            for (other, caller) in callers.iter().take(MAX_CALLERS) {
                let mut line = format!("called by {}@{caller}", short_class(other));
                if let Some(route) = self.routes_of_action(other, caller).first() {
                    line.push_str(&format!("  {} {}", route.verb, route.uri));
                }
                lines.push(line);
            }
            if callers.len() > MAX_CALLERS {
                lines.push(format!("called by +{}", callers.len() - MAX_CALLERS));
            }
        }
        if entries.len() > MAX_ENTRIES {
            lines.push(format!("entry +{}", entries.len() - MAX_ENTRIES));
        }
        Some(lines)
    }

    /// The known Eloquent models (`Shelf(shelves)`) named in a piece of PHP text, in catalogue order.
    pub(crate) fn models_in(&self, text: &str) -> Vec<String> {
        static IDENT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\b[A-Z][A-Za-z0-9_]*\b").expect("valid regex"));
        let Some(data) = self.models.data.as_ref() else {
            return Vec::new();
        };
        let used: BTreeSet<&str> = IDENT.find_iter(text).map(|m| m.as_str()).collect();
        let mut seen = BTreeSet::new();
        data.models
            .iter()
            .filter(|model| used.contains(short_class(&model.class)) && seen.insert(&model.class))
            .map(|model| format!("{}({})", short_class(&model.class), model.table))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_pattern_accepts_params_and_trailing_slashes() {
        assert!(uri_fits("/events/{event}", "/events/7"));
        assert!(uri_fits("/events/{event}/", "/events/{event}"));
        assert!(!uri_fits("/events/{event}", "/events"));
        assert!(!uri_fits("/events/new", "/events/7"));
    }

    #[test]
    fn method_line_needs_the_whole_name() {
        let text = "<?php\nclass A {\n  function showAll() {}\n  public function show() {}\n}";
        assert_eq!(method_line(text, "show"), 4);
        assert_eq!(method_line(text, "gone"), 1);
    }

    use super::super::tests::{MemFiles, call, graph, root};
    use crate::model::{Container, Method};

    /// Egy PHP-osztály gráfja: (metódus, sor, láthatóság) hármasok és a hívások.
    fn class_graph(
        rel: &str,
        namespace: &str,
        name: &str,
        kind: &str,
        methods: &[(&str, u32, &str)],
        calls: Vec<Call>,
    ) -> FileGraph {
        let mut out = graph(&format!("/p/{rel}"), None, &[], calls);
        out.namespace = Some(namespace.to_owned());
        out.containers.push(Container {
            kind: kind.to_owned(),
            name: name.to_owned(),
            line: 5,
            end_line: 90,
            is_abstract: None,
            is_final: None,
            extends: None,
            implements: None,
            traits: None,
            doc: None,
        });
        for (method, line, visibility) in methods {
            out.methods.push(Method {
                container: Some(name.to_owned()),
                name: (*method).to_owned(),
                line: *line,
                end_line: None,
                visibility: Some((*visibility).to_owned()),
                is_static: false,
                is_abstract: false,
                kind: None,
                params: Vec::new(),
                return_type: None,
                doc_types: None,
                doc: None,
                body: None,
            });
        }
        out
    }

    /// Egy hívás a `class` osztály `method` metódusából.
    fn from(
        class: &str,
        method: &str,
        kind: &str,
        target: &str,
        resolved: Option<&str>,
        line: u32,
    ) -> Call {
        let category = if resolved.is_none() && kind == "method_call" {
            "internal_helper"
        } else {
            "external_call"
        };
        let mut out = call(kind, target, resolved, category, line);
        out.container = Some(class.to_owned());
        out.caller = Some(method.to_owned());
        out
    }

    const CONTROLLER: &str = "App\\Http\\Controllers\\RegistrationController";

    /// Controller → akció-osztály → (statikus segéd, interfészen át hívott service), értesítéssel és jobbal.
    fn app_calls() -> AppCalls {
        let controller = class_graph(
            "app/Http/Controllers/RegistrationController.php",
            "App\\Http\\Controllers",
            "RegistrationController",
            "class",
            &[("destroy", 10, "public"), ("event", 18, "private")],
            vec![
                from(
                    "RegistrationController",
                    "destroy",
                    "method_call",
                    "event",
                    None,
                    11,
                ),
                from(
                    "RegistrationController",
                    "destroy",
                    "method_call",
                    "handle",
                    Some("App\\Actions\\CancelRegistration::handle"),
                    12,
                ),
                from(
                    "RegistrationController",
                    "destroy",
                    "method_call",
                    "user",
                    Some("Illuminate\\Http\\Request::user"),
                    12,
                ),
                // a saját segédmetódus hívása az akció hatásköréhez tartozik
                from(
                    "RegistrationController",
                    "event",
                    "static_call",
                    "Audit::log",
                    Some("App\\Services\\Audit::log"),
                    20,
                ),
            ],
        );
        let action = class_graph(
            "app/Actions/CancelRegistration.php",
            "App\\Actions",
            "CancelRegistration",
            "class",
            &[("handle", 9, "public"), ("guard", 30, "private")],
            vec![
                from(
                    "CancelRegistration",
                    "handle",
                    "method_call",
                    "hasStarted",
                    Some("App\\Models\\Event::hasStarted"),
                    11,
                ),
                from(
                    "CancelRegistration",
                    "handle",
                    "static_call",
                    "NotifyOrganizers::send",
                    Some("App\\Actions\\NotifyOrganizers::send"),
                    14,
                ),
                from(
                    "CancelRegistration",
                    "handle",
                    "new",
                    "RegistrationChanged",
                    Some("App\\Notifications\\RegistrationChanged"),
                    14,
                ),
                from(
                    "CancelRegistration",
                    "handle",
                    "method_call",
                    "deliver",
                    Some("App\\Contracts\\Mailer::deliver"),
                    16,
                ),
            ],
        );
        let mut notify = class_graph(
            "app/Actions/NotifyOrganizers.php",
            "App\\Actions",
            "NotifyOrganizers",
            "class",
            &[("send", 7, "public")],
            // feloldatlan statikus hívás: az osztály a fájl `use`-aiból
            vec![from(
                "NotifyOrganizers",
                "send",
                "static_call",
                "PingJob::dispatch",
                None,
                8,
            )],
        );
        notify
            .imports
            .insert("PingJob".to_owned(), "App\\Jobs\\PingJob".to_owned());
        let contract = class_graph(
            "app/Contracts/Mailer.php",
            "App\\Contracts",
            "Mailer",
            "interface",
            &[("deliver", 6, "public")],
            Vec::new(),
        );
        let mut mailer = class_graph(
            "app/Services/SmtpMailer.php",
            "App\\Services",
            "SmtpMailer",
            "class",
            &[("deliver", 8, "public")],
            Vec::new(),
        );
        mailer.containers[0].implements = Some(vec!["App\\Contracts\\Mailer".to_owned()]);
        let audit = class_graph(
            "app/Services/Audit.php",
            "App\\Services",
            "Audit",
            "class",
            &[("log", 6, "public")],
            Vec::new(),
        );
        let job = class_graph(
            "app/Jobs/PingJob.php",
            "App\\Jobs",
            "PingJob",
            "class",
            &[("handle", 6, "public")],
            Vec::new(),
        );
        let mut calls = AppCalls::default();
        for (rel, graph) in [
            (
                "app/Http/Controllers/RegistrationController.php",
                &controller,
            ),
            ("app/Actions/CancelRegistration.php", &action),
            ("app/Actions/NotifyOrganizers.php", &notify),
            ("app/Contracts/Mailer.php", &contract),
            ("app/Services/SmtpMailer.php", &mailer),
            ("app/Services/Audit.php", &audit),
            ("app/Jobs/PingJob.php", &job),
            // a `vendor/` osztályai nem követhetők
            ("vendor/acme/Audit.php", &audit),
        ] {
            calls.add_file(rel, graph);
        }
        calls
    }

    fn laravel_with_route() -> (Laravel, MemFiles) {
        let web = "<?php\nRoute::delete('registrations/{id}', [RegistrationController::class, 'destroy'])->name('registrations.destroy');\n";
        let files = MemFiles::new(&[("routes/web.php", web)]);
        let routes = graph(
            "/p/routes/web.php",
            None,
            &[("RegistrationController", CONTROLLER)],
            Vec::new(),
        );
        let path = root().join("routes/web.php");
        let mut laravel = Laravel::new(&root());
        laravel.scan([(path.as_path(), &routes)], &files, false);
        (laravel, files)
    }

    #[test]
    fn an_action_follows_resolved_project_calls_two_levels_deep() {
        let calls = app_calls();
        let (laravel, files) = laravel_with_route();
        let lines = laravel.call_lines(&calls, CONTROLLER, "destroy", &files);
        assert_eq!(
            lines,
            vec![
                "calls CancelRegistration::handle  app/Actions/CancelRegistration.php:9 → notifies RegistrationChanged",
                "  calls NotifyOrganizers::send  app/Actions/NotifyOrganizers.php:7 → dispatches PingJob",
                "  calls SmtpMailer::deliver  app/Services/SmtpMailer.php:8",
                "calls Audit::log  app/Services/Audit.php:6",
            ]
        );
        // a rövid név is jó, ha egyértelmű; ismeretlen osztálynál nincs sor
        assert_eq!(
            laravel.call_lines(&calls, "RegistrationController", "destroy", &files),
            lines
        );
        assert!(
            laravel
                .call_lines(&calls, "Nope", "destroy", &files)
                .is_empty()
        );
    }

    #[test]
    fn the_wire_mark_is_only_on_lines_of_methods_that_may_fire_and_only_when_asked() {
        let mut calls = app_calls();
        let (laravel, files) = laravel_with_route();
        // jelölés nélkül (alapállapot) nincs jel
        assert_eq!(calls.wire_mark("NotifyOrganizers", "send"), "");
        calls.mark_wires();
        // a jobot indító metódus sora: jel, az osztály teljes neve, jel, a hatáskör metódusai
        assert_eq!(
            calls.wire_mark("NotifyOrganizers", "send"),
            "\u{1}App\\Actions\\NotifyOrganizers\u{1}send"
        );
        // értesítés-példányosítás nem event / job; ismeretlen osztálynál sincs jel
        assert_eq!(calls.wire_mark("CancelRegistration", "handle"), "");
        assert_eq!(calls.wire_mark("Nope", "handle"), "");
        let lines = laravel.call_lines(&calls, CONTROLLER, "destroy", &files);
        assert_eq!(
            lines[1],
            "  calls NotifyOrganizers::send  app/Actions/NotifyOrganizers.php:7 → dispatches PingJob\u{1}App\\Actions\\NotifyOrganizers\u{1}send"
        );
        assert!(!lines[0].contains(WIRE_MARK), "{lines:?}");
    }

    #[test]
    fn triggers_are_event_and_dispatch_calls_and_event_or_job_instances() {
        let trigger = |kind: &str, target: &str, resolved: Option<&str>| {
            is_trigger(&from("X", "run", kind, target, resolved, 5))
        };
        assert!(trigger("func_call", "event", None));
        assert!(trigger("func_call", "dispatch", None));
        assert!(trigger("static_call", "PingJob::dispatch", None));
        assert!(trigger("static_call", "Event::dispatch", None));
        assert!(trigger("method_call", "dispatchSync", None));
        assert!(trigger("new", "Placed", Some("App\\Events\\Placed")));
        assert!(!trigger(
            "new",
            "Changed",
            Some("App\\Notifications\\Changed")
        ));
        assert!(!trigger("func_call", "config", None));
        assert!(!trigger("method_call", "save", None));
    }

    #[test]
    fn a_class_target_traces_its_entry_methods_and_callers() {
        let calls = app_calls();
        let (laravel, files) = laravel_with_route();
        let expected = [
            "class CancelRegistration  app/Actions/CancelRegistration.php:5",
            "entry handle  app/Actions/CancelRegistration.php:9 → notifies RegistrationChanged",
            "calls NotifyOrganizers::send  app/Actions/NotifyOrganizers.php:7 → dispatches PingJob",
            "calls SmtpMailer::deliver  app/Services/SmtpMailer.php:8",
            "called by RegistrationController@destroy  DELETE /registrations/{id}",
        ];
        for target in [
            "CancelRegistration",
            "App\\Actions\\CancelRegistration",
            "CancelRegistration::handle",
            "CancelRegistration@handle",
        ] {
            assert_eq!(
                laravel.class_trace(&calls, target, &files),
                Some(expected.iter().map(|line| (*line).to_owned()).collect()),
                "{target}"
            );
        }
        // az interfészen át hívott megvalósító hívója is látszik
        let mailer = laravel.class_trace(&calls, "SmtpMailer", &files).unwrap();
        assert_eq!(
            mailer,
            vec![
                "class SmtpMailer  app/Services/SmtpMailer.php:5",
                "entry deliver  app/Services/SmtpMailer.php:8",
                "called by CancelRegistration@handle",
            ]
        );
        assert_eq!(
            laravel.class_trace(&calls, "CancelRegistration::nope", &files),
            None
        );
        assert_eq!(laravel.class_trace(&calls, "Nope", &files), None);
        assert_eq!(laravel.class_trace(&calls, "Pages/Home.vue", &files), None);
    }

    #[test]
    fn call_lines_are_capped() {
        let mut calls = AppCalls::default();
        let mut hub_calls = Vec::new();
        for n in 0..10u32 {
            let service = format!("S{n}");
            let target = format!("App\\Services\\S{n}::go");
            hub_calls.push(from(
                "Hub",
                "run",
                "method_call",
                "go",
                Some(&target),
                10 + n,
            ));
            let leaf = format!("App\\Services\\T{n}::go");
            let graph = class_graph(
                &format!("app/Services/S{n}.php"),
                "App\\Services",
                &service,
                "class",
                &[("go", 6, "public")],
                vec![from(&service, "go", "method_call", "go", Some(&leaf), 7)],
            );
            calls.add_file(&format!("app/Services/S{n}.php"), &graph);
            let graph = class_graph(
                &format!("app/Services/T{n}.php"),
                "App\\Services",
                &format!("T{n}"),
                "class",
                &[("go", 6, "public")],
                Vec::new(),
            );
            calls.add_file(&format!("app/Services/T{n}.php"), &graph);
        }
        let hub = class_graph(
            "app/Hub.php",
            "App",
            "Hub",
            "class",
            &[("run", 8, "public")],
            hub_calls,
        );
        calls.add_file("app/Hub.php", &hub);
        let laravel = Laravel::new(&root());
        let lines = laravel.call_lines(&calls, "App\\Hub", "run", &MemFiles::new(&[]));
        // szintenként legfeljebb 6 követett hívás (6 + 6 sor), ebből 7 marad és egy összegző sor
        assert_eq!(lines.len(), MAX_CALL_LINES);
        assert_eq!(lines[0], "calls S0::go  app/Services/S0.php:6");
        assert_eq!(lines[1], "  calls T0::go  app/Services/T0.php:6");
        assert_eq!(lines.last().map(String::as_str), Some("calls +5"));
    }

    #[test]
    fn a_route_names_its_client_callers_certain_first() {
        let (laravel, _) = laravel_with_route();
        let rel = "resources/js/api/registrations.ts";
        let source = "import axios from 'axios';\nexport const drop = (id) => axios.delete(`/registrations/${id}`);\nexport const dropFirst = () => axios.delete('/registrations/1');\n";
        let files = MemFiles::new(&[(rel, source)]);
        let http = |caller: &str, line: u32| {
            Call::new("method_call", "axios.delete", "http_call")
                .at(line)
                .within(Some("registrations".to_owned()), Some(caller.to_owned()))
                .resolved(Some("axios::axios.delete".to_owned()))
        };
        let mut client = graph(
            &format!("/p/{rel}"),
            Some(rel),
            &[],
            vec![http("drop", 2), http("dropFirst", 3)],
        );
        // a szűkített gráfban a hívás sorának string-literálja jelzi, hogy van mit kiolvasni a forrásból
        for line in [2, 3] {
            client.strings.push(crate::model::StringLit {
                container: Some("registrations".to_owned()),
                caller: None,
                line,
                end_line: None,
                value: "/registrations/1".to_owned(),
                inline: false,
            });
        }
        let page_rel = "resources/js/Pages/List.vue";
        let page = graph(
            &format!("/p/{page_rel}"),
            Some(page_rel),
            &[],
            vec![
                Call::new("func_call", "dropFirst", "module_use")
                    .at(9)
                    .within(Some("List".to_owned()), Some("remove".to_owned()))
                    .resolved(Some(format!("{rel}::dropFirst"))),
            ],
        );
        let mut calls = AppCalls::default();
        calls.add_client(rel, &root().join(rel), &client, &files);
        calls.add_client(page_rel, &root().join(page_rel), &page, &files);
        let route = &laravel.route_table()[0];
        // a literál szegmens a `{id}` helyén biztos (elöl, a hívójával), a sablon-literál `?`
        assert_eq!(
            laravel.called_from(&calls, route).as_deref(),
            Some(
                "called from resources/js/api/registrations.ts:3 dropFirst ← List.vue:9 remove · ? resources/js/api/registrations.ts:2 drop"
            )
        );
        // kliens-hívó nélkül nincs sor
        assert_eq!(laravel.called_from(&AppCalls::default(), route), None);
    }
}
