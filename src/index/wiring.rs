//! Laravel „drótozás” (F3): a keretrendszer köti össze, amit a kód nem hív közvetlenül — az event kiváltója és a
//! figyelői (`handle(Event $e)` a `Listeners` névtérben, `Event::listen(E::class, L::class)`, az `$listen` tömb),
//! az observer a modelljével (`Model::observe(O::class)`, `#[ObservedBy]`), a job / notification kiváltója és a
//! `handle` / `toMail` metódusa, és az Eloquent local scope (`Shelf::query()->stocked()` → `Shelf::scopeStocked`).
//! A bemenet a szűkített gráf (hívás-argumentum nélkül): a `class_ref` hívások sorrendje és sora adja a párokat.
//! A route → controller-metódus kötés ott, ahol a route sorában nincs `X::class` (controller-csoport:
//! `Route::controller(X::class)->group(..)` + `Route::get('/x', 'm')`, vagy `'X@m'` string): a route-fájl forrásából,
//! a Laravel route-értelmezővel (`crate::packages::frameworks::laravel::controller_actions`).

use std::collections::{BTreeSet, HashMap};

use crate::model::{Call, FileGraph};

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
    /// Route → controller-metódus (a route sorában nincs `X::class`: controller-csoport, `'X@m'`).
    Route,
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
}

/// Egy event figyelője.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listener {
    pub event: String,
    pub class: String,
    pub method: String,
    /// Hogyan derül ki: `Event::listen L19` / `$listen L12` / `handle(BookLoaned)`.
    pub via: String,
}

/// Egy observer és a modellje.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Observer {
    pub model: String,
    pub class: String,
    pub via: String,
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
        wiring
    }

    /// Az Eloquent scope-hívás célja: a lánc (`Shelf::query()->stocked()`) vagy a statikus hívás (`Shelf::stocked()`)
    /// gyökérosztályának `scopeNév` metódusa; nem scope: `None`.
    pub(crate) fn scope_target(&self, path: &str, call: &Call) -> Option<String> {
        if self.scopes.is_empty() || (call.resolved.is_some() && call.kind != "static_call") {
            return None;
        }
        match call.kind.as_str() {
            "method_call" if call.on.as_deref() == Some("<expr>") => {
                let key = (
                    path.to_owned(),
                    call.container.clone(),
                    call.caller.clone(),
                    call.line,
                );
                let name = call.target.to_ascii_lowercase();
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
        for (_, graph) in php {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            // 1. a `Listeners` névtér `handle(Event $e)` / `__invoke(Event $e)` metódusa (auto-discovery)
            if namespace.split('\\').any(|part| part == "Listeners") {
                for method in graph
                    .methods
                    .iter()
                    .filter(|m| m.name == "handle" || m.name == "__invoke")
                {
                    let Some(container) = method.container.as_deref() else {
                        continue;
                    };
                    let Some(event) = method.params.first().and_then(|p| param_type(graph, p))
                    else {
                        continue;
                    };
                    found.push(Listener {
                        event,
                        class: qualify(namespace, container),
                        method: method.name.clone(),
                        via: format!("{}({})", method.name, first_param_short(method)),
                    });
                }
            }
            for call in &graph.calls {
                // 2. `Event::listen(E::class, L::class)`: a két `X::class` hivatkozás ugyanazon a soron
                if call.kind == "static_call" && call.target.ends_with("Event::listen") {
                    let refs = class_refs(graph, call);
                    if let [event, listener, ..] = refs.as_slice() {
                        found.push(Listener {
                            event: event.clone(),
                            class: listener.clone(),
                            method: handler(listener),
                            via: format!("Event::listen L{}", call.line),
                        });
                    }
                }
            }
            // 3. az `$listen` tömb (EventServiceProvider): a kulcs (event) után a figyelői, sorrendben
            if graph.properties.iter().any(|p| p.name == "listen") {
                let mut refs: Vec<&Call> = graph
                    .calls
                    .iter()
                    .filter(|c| c.kind == "class_ref" && c.caller.as_deref() == Some("__top__"))
                    .collect();
                refs.sort_by_key(|c| c.line);
                let mut event: Option<String> = None;
                for reference in refs {
                    let class = reference
                        .resolved
                        .clone()
                        .unwrap_or_else(|| reference.target.clone());
                    if class.split('\\').any(|part| part == "Events") {
                        event = Some(class);
                    } else if let Some(event) = &event {
                        found.push(Listener {
                            event: event.clone(),
                            class: class.clone(),
                            method: handler(&class),
                            via: format!("$listen L{}", reference.line),
                        });
                    }
                }
            }
        }
        // egy (event, figyelő) pár egyszer: a kifejezett regisztráció előbbre való az auto-felismerésnél
        found.sort_by_key(|l| l.via.ends_with(')'));
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        found.retain(|l| seen.insert((l.event.clone(), l.class.clone())));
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
                // `Event::dispatch(new E)` / `Bus::dispatch(new J)`: az átadott objektum az alany
                Some((class, _)) if class.ends_with("\\Event") || class.ends_with("\\Bus") => {
                    created(graph, call)
                }
                Some((class, _)) => vec![class],
                None => Vec::new(),
            },
            "func_call" if lower == "event" || lower == "dispatch" || lower == "dispatch_sync" => {
                created(graph, call)
            }
            "method_call" if lower == "notify" || lower == "notifynow" => created(graph, call),
            "static_call" if lower == "send" && call.target.starts_with("Notification::") => {
                created(graph, call)
            }
            _ => Vec::new(),
        };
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
}

fn is_dispatch(lower: &str) -> bool {
    matches!(
        lower,
        "dispatch" | "dispatchif" | "dispatchunless" | "dispatchsync" | "dispatchafterresponse"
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
fn qualify(namespace: &str, name: &str) -> String {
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
fn resolve(graph: &FileGraph, raw: &str) -> String {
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
            c.resolved
                .clone()
                .unwrap_or_else(|| resolve(graph, &c.target))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Call, FileGraphBuilder};

    fn graph(file: &str, namespace: &str) -> FileGraph {
        let mut graph = FileGraphBuilder::new(file).build();
        graph.namespace = Some(namespace.to_owned());
        graph
    }

    fn method(container: &str, name: &str, params: &[&str]) -> crate::model::Method {
        crate::model::Method {
            container: Some(container.to_owned()),
            name: name.to_owned(),
            line: 1,
            end_line: None,
            visibility: None,
            is_static: false,
            is_abstract: false,
            kind: None,
            params: params.iter().map(|p| (*p).to_owned()).collect(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        }
    }

    fn container(name: &str, line: u32) -> crate::model::Container {
        crate::model::Container {
            kind: "class".to_owned(),
            name: name.to_owned(),
            line,
            end_line: line + 5,
            is_abstract: None,
            is_final: None,
            extends: None,
            implements: None,
            traits: None,
            doc: None,
        }
    }

    #[test]
    fn scope_chain_resolves_to_the_scope_method() {
        let mut model = graph("app/Models/Shelf.php", "App\\Models");
        model.containers.push(container("Shelf", 3));
        model.methods.push(method("Shelf", "scopeStocked", &[]));
        let mut ctl = graph("app/Http/ShelfController.php", "App\\Http");
        let at = |call: Call| call.at(15).within(Some("C".into()), Some("index".into()));
        ctl.calls
            .push(at(Call::new("static_call", "Shelf::query", "model_use")
                .resolved(Some("App\\Models\\Shelf::query".to_owned()))));
        let mut chained = Call::new("method_call", "stocked", "external_call");
        chained.on = Some("<expr>".to_owned());
        ctl.calls.push(at(chained.clone()));
        let wiring = PhpWiring::build(&[
            ("app/Models/Shelf.php", &model),
            ("app/Http/ShelfController.php", &ctl),
        ]);
        assert_eq!(
            wiring.scope_target("app/Http/ShelfController.php", &at(chained)),
            Some("App\\Models\\Shelf::scopeStocked".to_owned())
        );
    }

    #[test]
    fn listener_is_paired_by_the_handle_type_hint() {
        let mut listener = graph("app/Listeners/Send.php", "App\\Listeners");
        listener.containers.push(container("Send", 3));
        listener
            .methods
            .push(method("Send", "handle", &["BookLoaned $event"]));
        listener.imports.insert(
            "BookLoaned".to_owned(),
            "App\\Events\\BookLoaned".to_owned(),
        );
        let mut desk = graph("app/Services/Desk.php", "App\\Services");
        desk.calls.push(
            Call::new("static_call", "BookLoaned::dispatch", "static_call")
                .resolved(Some("App\\Events\\BookLoaned::dispatch".to_owned()))
                .at(15)
                .within(Some("Desk".into()), Some("checkout".into())),
        );
        let wiring = PhpWiring::build(&[
            ("app/Listeners/Send.php", &listener),
            ("app/Services/Desk.php", &desk),
        ]);
        assert_eq!(wiring.listeners().len(), 1);
        let link = &wiring.links()[0];
        assert_eq!(link.target, "App\\Listeners\\Send::handle");
        assert_eq!((link.kind, link.line), (LinkKind::Event, 15));
    }

    /// A route-fájl gráfja: `Route::` hívások a megadott sorokban, a csoport `controller` hívása és `X::class`-a.
    fn routes_graph() -> FileGraph {
        let mut routes = FileGraphBuilder::new("/p/routes/web.php").build();
        routes.imports.insert(
            "CardController".to_owned(),
            "App\\Http\\CardController".to_owned(),
        );
        routes.imports.insert(
            "ShelfController".to_owned(),
            "App\\Http\\ShelfController".to_owned(),
        );
        let top = |call: Call, line: u32| call.at(line).within(None, Some("__top__".into()));
        routes.calls.push(top(
            Call::new("static_call", "Route::controller", "framework_use"),
            5,
        ));
        let mut class = Call::new("class_ref", "CardController", "external_call")
            .resolved(Some("App\\Http\\CardController".to_owned()));
        class.handler = Some(true);
        routes.calls.push(top(class, 5));
        for line in [6, 7, 9] {
            routes.calls.push(top(
                Call::new("static_call", "Route::get", "framework_use"),
                line,
            ));
        }
        // a tömb-alakot a gráf már köti: `class_ref` a metódusra
        let mut bound = Call::new("class_ref", "ShelfController::index", "external_call")
            .resolved(Some("App\\Http\\ShelfController::index".to_owned()));
        bound.handler = Some(true);
        routes.calls.push(top(bound, 9));
        routes
    }

    const ROUTES: &str = "<?php\n\nuse App\\Http\\CardController;\nuse App\\Http\\ShelfController;\nRoute::controller(CardController::class)->group(function () {\n    Route::get('/cards', 'index')->name('cards.index');\n    Route::delete('/cards/{card}', 'destroy');\n});\nRoute::get('/shelves', [ShelfController::class, 'index']);\n";

    fn controllers() -> FileGraph {
        let mut ctl = graph("/p/app/Http/Controllers.php", "App\\Http");
        ctl.containers.push(container("CardController", 3));
        ctl.containers.push(container("ShelfController", 20));
        ctl.methods.push(method("CardController", "index", &[]));
        ctl.methods.push(method("CardController", "destroy", &[]));
        ctl.methods.push(method("ShelfController", "index", &[]));
        ctl
    }

    #[test]
    fn controller_group_route_links_to_the_controller_method() {
        let routes = routes_graph();
        let ctl = controllers();
        assert!(needs_route_scan(&routes));
        assert!(!needs_route_scan(&ctl));
        let php = [
            ("/p/routes/web.php", &routes),
            ("/p/app/Http/Controllers.php", &ctl),
        ];
        let classes = class_table(&php);
        let mut wiring = PhpWiring::default();
        wiring.route_links("/p/routes/web.php", &routes, ROUTES, &classes);
        let links: Vec<(u32, &str, &str)> = wiring
            .links()
            .iter()
            .map(|link| (link.line, link.caller.as_str(), link.target.as_str()))
            .collect();
        // a tömb-alakú route (9. sor) nem kap második élt
        assert_eq!(
            links,
            vec![
                (6, "__top__", "App\\Http\\CardController::index"),
                (7, "__top__", "App\\Http\\CardController::destroy"),
            ]
        );
        assert!(
            wiring
                .links()
                .iter()
                .all(|link| link.kind == LinkKind::Route)
        );
    }

    #[test]
    fn controller_group_route_without_the_method_is_not_linked() {
        let routes = routes_graph();
        let mut ctl = controllers();
        ctl.methods.retain(|m| m.name != "destroy");
        let php = [
            ("/p/routes/web.php", &routes),
            ("/p/app/Http/Controllers.php", &ctl),
        ];
        let classes = class_table(&php);
        let mut wiring = PhpWiring::default();
        wiring.route_links("/p/routes/web.php", &routes, ROUTES, &classes);
        assert_eq!(wiring.links().len(), 1);
        assert_eq!(wiring.links()[0].target, "App\\Http\\CardController::index");
    }
}
