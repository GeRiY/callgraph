//! Hiányzó jogosultság-ellenőrzés az adatbázist író route-okon.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::LazyLock;

use regex::Regex;

use super::mass_assign::{resolve, squeeze};
use super::middleware::{self, Verdict};
use super::owner::{Owner, Subject};
use crate::algo::effects::{self, DEFAULT_DEPTH, Effect, Entry};
use crate::algo::project::Facts;
use crate::algo::{CallGraph, Certainty, NodeId, dominators};
use crate::model::{Call, FileGraph};
use crate::packages::frameworks::laravel::{Action, Route, short_class};
use crate::packages::frameworks::trace_effects::find_starts;

/// A `Gate::` homlokzat jogosultság-hívásai.
const GATE: [&str; 7] = [
    "allows",
    "denies",
    "authorize",
    "check",
    "inspect",
    "any",
    "none",
];
/// A felhasználón hívott jogosultság-ellenőrzők.
const CAN: [&str; 3] = ["can", "cannot", "cant"];
/// A szerepkör- / jogosultság-ellenőrzők (Spatie és a szokásos `isAdmin`) a felhasználón.
const ROLES: [&str; 6] = [
    "hasRole",
    "hasAnyRole",
    "hasAllRoles",
    "hasPermissionTo",
    "hasPermission",
    "isAdmin",
];
/// A route-middleware előtagok, amelyek jogosultságot jelentenek (a `auth` / `verified` csak azonosítás).
const GUARD_PREFIXES: [&str; 6] = [
    "can:",
    "permission:",
    "role:",
    "ability:",
    "abilities:",
    "role_or_permission:",
];
/// A ismert, jogosultságot nem jelentő middleware nevek (azonosítás, korlát, kötés): a többi egyedi, bizonytalan.
const BENIGN: [&str; 12] = [
    "auth",
    "verified",
    "guest",
    "throttle",
    "web",
    "api",
    "bindings",
    "signed",
    "password.confirm",
    "cache.headers",
    "precognitive",
    "auth.session",
];

/// Egy metódus jogosultság-hívásai: van-e, és van-e feltétel nélküli (nem `if` / `match` ágban álló).
#[derive(Debug, Clone, Copy, Default)]
struct Sites {
    any: bool,
    uncond: bool,
}

/// (fájl, konténer, metódus) a gráf csomópontjához.
type Key = (String, Option<String>, String);

/// Egy hívás jogosultság-ellenőrzés-e: `$this->authorize(..)`, `authorizeForUser`, `authorizeResource`,
/// `Gate::allows|denies|authorize|check|inspect|any|none`, `->can` / `->cannot` / `->cant` (és a szerepkör-ellenőrzők)
/// felhasználó-fogadón, `abort_if` / `abort_unless` `can` / `Gate` tartalommal.
pub(crate) fn authz_call(call: &Call) -> bool {
    let name = call.target.rsplit("::").next().unwrap_or(&call.target);
    let on = call.on.as_deref().unwrap_or("");
    match call.kind.as_str() {
        "static_call" => {
            let class = call.target.rsplit_once("::").map_or("", |(class, _)| class);
            short_class(class) == "Gate" && GATE.contains(&name)
        }
        "func_call" => {
            matches!(call.target.as_str(), "abort_if" | "abort_unless")
                && call
                    .args
                    .as_ref()
                    .and_then(|a| a.first())
                    .is_some_and(|arg| {
                        let text = squeeze(arg);
                        ["->can(", "->cannot(", "->cant(", "gate::"]
                            .iter()
                            .any(|mark| text.contains(mark))
                    })
        }
        "method_call" | "nullsafe_method_call" => {
            let user = on.to_ascii_lowercase().contains("user");
            (on == "this" && matches!(name, "authorize" | "authorizeForUser" | "authorizeResource"))
                || (user && (CAN.contains(&name) || ROLES.contains(&name)))
                || (call.chain_ref().is_some()
                    && on.to_ascii_lowercase().contains("gate::")
                    && GATE.contains(&name))
        }
        _ => false,
    }
}

/// A konstruktor hívása az egész controllert védi-e: `$this->authorizeResource(..)`, `$this->middleware('can:..')`.
fn ctor_guard(call: &Call) -> bool {
    if call.on.as_deref() != Some("this") {
        return false;
    }
    match call.target.as_str() {
        "authorizeResource" => true,
        "middleware" => call
            .args
            .as_ref()
            .and_then(|a| a.first())
            .is_some_and(|arg| guarding(&arg.trim_matches(['\'', '"']).to_ascii_lowercase())),
        _ => false,
    }
}

/// Jogosultságot jelentő middleware-név-e (`can:update,post`, `permission:..`, `role:..`, `…\Authorize`).
fn guarding(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    GUARD_PREFIXES.iter().any(|p| lower.starts_with(p))
        || lower.ends_with("\\authorize")
        || (lower.contains('\\') && (lower.contains("permission") || lower.contains("\\role")))
}

/// Ismert, jogosultságot nem jelentő middleware-e (azonosítás, korlát, kötés).
fn benign(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let head = lower.split(':').next().unwrap_or(&lower);
    BENIGN.contains(&head) || lower.starts_with("illuminate\\")
}

static COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/|//[^\n]*").expect("valid regex"));

/// A FormRequest `authorize()` törzse nem több, mint `return true;` (vagy puszta bejelentkezés-ellenőrzés)?
fn trivial(source: &str, from: u32, to: u32) -> bool {
    let from = from.max(1);
    let body: String = source
        .lines()
        .skip(from as usize - 1)
        .take((to.max(from) - from + 1) as usize)
        .collect::<Vec<_>>()
        .join("\n");
    // a törzs az első `{`-tól a párjáig (a sorok a következő metódusba is átnyúlhatnak)
    let inner = body.split_once('{').map_or("", |(_, rest)| {
        let mut depth = 1usize;
        let end = rest
            .char_indices()
            .find_map(|(at, ch)| {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(at);
                        }
                    }
                    _ => {}
                }
                None
            })
            .unwrap_or(rest.len());
        &rest[..end]
    });
    let flat = squeeze(&COMMENT.replace_all(inner, ""));
    matches!(
        flat.as_str(),
        "" | "returntrue;"
            | "returnauth()->check();"
            | "returnauth::check();"
            | "return(bool)auth()->user();"
            | "return(bool)$this->user();"
            | "return$this->user()!==null;"
            | "return$this->user()!=null;"
    )
}

/// Egy osztály a fájljával (a FormRequest- és a property-keresésnek).
pub(super) struct ClassRef<'a> {
    pub path: &'a str,
    pub graph: &'a FileGraph,
    pub name: &'a str,
    pub parent: Option<String>,
}

/// Az útvonal-elemzés eredménye egy controller-akcióra.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    /// Nincs biztos adatbázis-írás az akció alatt.
    NoWrite,
    Authorized,
    Partial,
    Missing,
}

#[derive(Debug, Clone)]
struct Analysis {
    status: Status,
    /// `Order::create` (más metódusban: `Order::create (OrderService::place)`).
    write: String,
    /// A kezdő metódus fájlja (a hatókörhöz).
    file: String,
    /// Több kezdő metódus (felülírt / azonos nevű akció): bizonytalan.
    ambiguous: bool,
    /// A hiányzó ellenőrzésű írások gazdája.
    subject: Subject,
    /// Több kezdő metódus esetén a számuk (a `?` indoklásához).
    methods: usize,
}

/// Egy hiányzó (vagy részleges) jogosultság-ellenőrzés egy író route-on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthzFinding {
    pub verb: String,
    pub uri: String,
    pub name: Option<String>,
    /// `OrderController@store`.
    pub action: String,
    pub write: String,
    /// A controller fájlja a gráfbeli alakban.
    pub file: String,
    /// Csak egyes útvonalakon van ellenőrzés.
    pub partial: bool,
    /// Bizonytalan: a `doubts` nem üres.
    pub guess: bool,
    pub doubts: Vec<Doubt>,
}

/// Miért `?` egy találat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doubt {
    /// Az egyedi middleware osztálya nem oldható fel.
    Unresolved(String),
    /// Az egyedi middleware `handle()`-je nem utasít vissza semmit.
    NoAbort(String),
    /// Az akció ennyi metódusra oldódik.
    Ambiguous(usize),
    /// Az írt rekord gazdája ismeretlen.
    Owner,
}

/// Jogosultság nélkül is rendben lévő író route (nem találat, csak számoljuk).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Skip {
    /// `POST /api/me ProfileController@update`.
    pub route: String,
    pub file: String,
    /// Nincs auth middleware (különben: saját hatókörű írás).
    pub public: bool,
}

/// A jelentés: a találatok, a kihagyottak és a vizsgált író route-ok száma.
#[derive(Debug, Default)]
pub(crate) struct AuthzReport {
    pub findings: Vec<AuthzFinding>,
    pub skipped: Vec<Skip>,
    pub checked: usize,
    /// Egyedi middleware védi (a `--full` lábléc számolja).
    pub guarded: usize,
}

struct Analyzer<'a> {
    graph: &'a CallGraph,
    sites: HashMap<Key, Sites>,
    /// (fájl, osztály): a konstruktor az egész controllert védi.
    ctor: HashSet<(String, String)>,
    classes: HashMap<String, ClassRef<'a>>,
    by_path: HashMap<&'a str, &'a FileGraph>,
    read: &'a dyn Fn(&str) -> Option<String>,
    /// Middleware-alias → osztály (kisbetűs teljes név).
    aliases: HashMap<String, String>,
}

impl<'a> Analyzer<'a> {
    fn new(
        graph: &'a CallGraph,
        facts: &'a [Facts<'a>],
        read: &'a dyn Fn(&str) -> Option<String>,
    ) -> Self {
        let mut sites: HashMap<Key, Sites> = HashMap::new();
        let mut ctor: HashSet<(String, String)> = HashSet::new();
        let mut classes: HashMap<String, ClassRef<'a>> = HashMap::new();
        let mut by_path: HashMap<&'a str, &'a FileGraph> = HashMap::new();
        for &(path, file) in facts.iter().filter(|(path, _)| path.ends_with(".php")) {
            by_path.insert(path, file);
            for container in &file.containers {
                let key = match file.namespace.as_deref().map(|ns| ns.trim_matches('\\')) {
                    Some(ns) if !ns.is_empty() => {
                        format!("{ns}\\{}", container.name).to_ascii_lowercase()
                    }
                    _ => container.name.to_ascii_lowercase(),
                };
                classes.insert(
                    key,
                    ClassRef {
                        path,
                        graph: file,
                        name: container.name.as_str(),
                        parent: container
                            .extends
                            .as_ref()
                            .and_then(|e| e.first())
                            .map(|e| resolve(file, e)),
                    },
                );
            }
            for call in &file.calls {
                let caller = call.caller.as_deref().unwrap_or("__top__");
                if caller.eq_ignore_ascii_case("__construct")
                    && ctor_guard(call)
                    && let Some(container) = call.container.as_deref()
                {
                    ctor.insert((path.to_owned(), container.to_owned()));
                }
                if !authz_call(call) {
                    continue;
                }
                // a closure (`->each(fn ($x) => $this->authorize(..))`) a befoglaló metódus ellenőrzése
                let owner = caller
                    .split_once(".{closure@")
                    .map_or(caller, |(owner, _)| owner);
                let conditional = file.control_flow.iter().any(|flow| {
                    flow.container == call.container
                        && (flow.caller == call.caller || flow.caller.as_deref() == Some(owner))
                        && flow
                            .branches
                            .iter()
                            .any(|b| b.start_line <= call.line && call.line <= b.end_line)
                });
                let entry = sites
                    .entry((path.to_owned(), call.container.clone(), owner.to_owned()))
                    .or_default();
                entry.any = true;
                entry.uncond |= !conditional;
            }
        }
        let mut aliases = HashMap::new();
        for (path, file) in &by_path {
            // Windowson a gyűjtött út `\`-es: az összevetés `/`-re hozva történik
            let unix = path.replace('\\', "/");
            if (unix.ends_with("bootstrap/app.php") || unix.ends_with("Http/Kernel.php"))
                && let Some(text) = read(path)
            {
                aliases.extend(
                    middleware::aliases(&text)
                        .into_iter()
                        .map(|(alias, class)| (alias, resolve(file, &class))),
                );
            }
        }
        Self {
            graph,
            sites,
            ctor,
            classes,
            by_path,
            aliases,
            read,
        }
    }

    /// Egy egyedi middleware ítélete: visszautasít-e a `$next` előtt (ős-osztályban örökölt `handle` is).
    fn verdict(&self, name: &str) -> Verdict {
        let head = name.split(':').next().unwrap_or(name);
        let mut key = self
            .aliases
            .get(head)
            .cloned()
            .unwrap_or_else(|| head.trim_start_matches('\\').to_ascii_lowercase());
        for _ in 0..4 {
            let Some(class) = self.classes.get(&key) else {
                break;
            };
            let handle = class
                .graph
                .methods
                .iter()
                .find(|m| m.container.as_deref() == Some(class.name) && m.name == "handle");
            if let Some(handle) = handle {
                let Some(text) = (self.read)(class.path) else {
                    break;
                };
                let end = handle.end_line.unwrap_or(handle.line);
                return middleware::verdict(&text, handle.line, end);
            }
            match &class.parent {
                Some(parent) => key.clone_from(parent),
                None => break,
            }
        }
        Verdict::Unresolved
    }

    fn key(&self, node: NodeId) -> Key {
        let def = self.graph.node(node);
        (
            self.graph.node_file(node).to_owned(),
            def.container.as_deref().map(str::to_owned),
            def.name.to_string(),
        )
    }

    fn sites_of(&self, node: NodeId) -> Sites {
        self.sites.get(&self.key(node)).copied().unwrap_or_default()
    }

    /// A kezdő metódus FormRequest-paramétere nem-triviális `authorize()`-t ad (Laravel az akció előtt futtatja).
    fn form_request(&self, start: NodeId) -> bool {
        let (path, container, name) = self.key(start);
        let Some(file) = self.by_path.get(path.as_str()) else {
            return false;
        };
        let Some(method) = file
            .methods
            .iter()
            .find(|m| m.container == container && m.name == name)
        else {
            return false;
        };
        for param in &method.params {
            let Some(ty) = param.split_whitespace().next() else {
                continue;
            };
            let ty = ty.trim_start_matches('?');
            if ty.starts_with('$') || (!ty.contains('\\') && ty.starts_with(char::is_lowercase)) {
                continue;
            }
            let mut key = resolve(file, ty);
            for _ in 0..4 {
                let Some(class) = self.classes.get(&key) else {
                    break;
                };
                let own = class.graph.methods.iter().find(|m| {
                    m.container.as_deref() == Some(class.name)
                        && m.name.eq_ignore_ascii_case("authorize")
                });
                if let Some(authorize) = own {
                    // nem olvasható forrásnál nem riasztunk
                    let plain = (self.read)(class.path).is_none_or(|text| {
                        trivial(
                            &text,
                            authorize.line,
                            authorize.end_line.unwrap_or(authorize.line),
                        )
                    });
                    if !plain {
                        return true;
                    }
                    break;
                }
                match &class.parent {
                    Some(parent) => key.clone_from(parent),
                    None => break,
                }
            }
        }
        false
    }

    /// Van-e a kezdő metódusokból elérhető (biztos élen, `DEFAULT_DEPTH` mélyen) jogosultság-hívás.
    fn reachable_authz(&self, starts: &[NodeId], owner: &Owner<'_, '_>) -> bool {
        let mut seen: HashSet<NodeId> = starts.iter().copied().collect();
        let mut queue: VecDeque<(NodeId, usize)> = starts.iter().map(|&s| (s, 0)).collect();
        while let Some((node, depth)) = queue.pop_front() {
            if self.sites_of(node).any || owner.guard(node).is_some() {
                return true;
            }
            if depth >= DEFAULT_DEPTH || seen.len() > 2000 {
                continue;
            }
            for edge in self.graph.callees(node) {
                if self.graph.node(edge.to).is_leaf() || edge.certainty == Certainty::Guess {
                    continue;
                }
                if seen.insert(edge.to) {
                    queue.push_back((edge.to, depth + 1));
                }
            }
        }
        false
    }

    /// A controller (vagy őse) maga köt middleware-t (`$this->middleware(..)`, `middleware()` metódus)?
    fn own_middleware(&self, class: &str) -> bool {
        let mut key = class.trim_start_matches('\\').to_ascii_lowercase();
        for _ in 0..4 {
            let Some(class) = self.classes.get(&key) else {
                break;
            };
            let here = |container: Option<&str>| container == Some(class.name);
            if class
                .graph
                .methods
                .iter()
                .any(|m| here(m.container.as_deref()) && m.name == "middleware")
                || class.graph.calls.iter().any(|c| {
                    here(c.container.as_deref())
                        && c.on.as_deref() == Some("this")
                        && c.target == "middleware"
                })
            {
                return true;
            }
            match &class.parent {
                Some(parent) => key.clone_from(parent),
                None => break,
            }
        }
        false
    }

    fn analyse(&self, class: &str, method: &str) -> Analysis {
        let none = |file: String| Analysis {
            status: Status::NoWrite,
            write: String::new(),
            file,
            ambiguous: false,
            subject: Subject::Other,
            methods: 0,
        };
        let starts = find_starts(self.graph, &[(class.to_owned(), method.to_owned())], "");
        let Some(&start) = starts.first() else {
            return none(String::new());
        };
        let file = self.graph.node_file(start).to_owned();
        let holders = effects::holders(self.graph, &starts, DEFAULT_DEPTH, Effect::DbWrite);
        let certain: Vec<(NodeId, Entry)> = holders
            .iter()
            .flat_map(|(holder, entries)| {
                entries
                    .iter()
                    .filter(|e| !e.guess)
                    .map(|e| (*holder, e.clone()))
            })
            .collect();
        if certain.is_empty() {
            return none(file);
        }
        let (path, container, _) = self.key(start);
        let controller_guard = container
            .as_ref()
            .is_some_and(|c| self.ctor.contains(&(path, c.clone())));
        let owner = Owner::new(self.graph, &self.by_path, &self.classes, self.read, &starts);
        let status = if controller_guard || self.form_request(start) {
            Status::Authorized
        } else {
            let targets: Vec<NodeId> = certain.iter().map(|(holder, _)| *holder).collect();
            let mut chain: Vec<NodeId> = starts.clone();
            if let Some(must) = dominators::must_pass(self.graph, &starts, &targets) {
                chain.extend(must.iter().map(|m| m.node));
            }
            if chain
                .iter()
                .any(|&n| self.sites_of(n).uncond || owner.guard(n) == Some(true))
            {
                Status::Authorized
            } else if chain.iter().any(|&n| self.sites_of(n).any)
                || self.reachable_authz(&starts, &owner)
            {
                Status::Partial
            } else {
                Status::Missing
            }
        };
        // a legsúlyosabb gazdájú írás a jelentett (egyenlőknél az első)
        let mut shown = &certain[0];
        let mut subject = Subject::Other;
        if matches!(status, Status::Missing | Status::Partial) {
            subject = Subject::Own;
            for (at, write) in certain.iter().enumerate() {
                let found = owner.subject(write.0, &write.1);
                if at == 0 || found > subject {
                    subject = found;
                    shown = write;
                }
            }
        }
        let (holder, entry) = shown;
        let write = if starts.contains(holder) {
            entry.label.clone()
        } else {
            let def = self.graph.node(*holder);
            format!(
                "{} ({}::{})",
                entry.label,
                def.container.as_deref().map_or("", short_class),
                def.name
            )
        };
        Analysis {
            status,
            write,
            file,
            ambiguous: starts.len() > 1,
            methods: starts.len(),
            subject,
        }
    }
}

/// Aláírt URL-t követelő middleware: maga a jogosultság.
fn signed(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("signed") || lower.contains("validatesignature")
}

/// Bejelentkezést követelő middleware.
fn authenticating(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("auth")
        || lower.starts_with("verified")
        || lower.starts_with("password.confirm")
        || lower.contains("sanctum")
        || lower.contains("\\auth")
}

/// Író (POST / PUT / PATCH / DELETE) route-e.
fn writes(verb: &str) -> bool {
    verb.split('|')
        .any(|v| matches!(v.trim(), "POST" | "PUT" | "PATCH" | "DELETE"))
}

/// A controller-route-ok közül az adatbázist író, jogosultság nélküliek. `rel` nem kell: a hatókört a hívó szűri.
pub(crate) fn scan(
    graph: &CallGraph,
    facts: &[Facts<'_>],
    routes: &[Route],
    read: &dyn Fn(&str) -> Option<String>,
) -> AuthzReport {
    let analyzer = Analyzer::new(graph, facts, read);
    let mut cache: HashMap<(String, String), Analysis> = HashMap::new();
    let mut report = AuthzReport::default();
    for route in routes {
        let Action::Controller { class, method } = &route.action else {
            continue;
        };
        if !writes(&route.verb) || route.middleware.iter().any(|m| guarding(m) || signed(m)) {
            continue;
        }
        let analysis = cache
            .entry((class.clone(), method.clone()))
            .or_insert_with(|| analyzer.analyse(class, method));
        if analysis.status == Status::NoWrite {
            continue;
        }
        report.checked += 1;
        let partial = match analysis.status {
            Status::Missing => false,
            Status::Partial => true,
            _ => continue,
        };
        let custom: Vec<(&String, Verdict)> = route
            .middleware
            .iter()
            .filter(|m| !benign(m))
            .map(|m| (m, analyzer.verdict(m)))
            .collect();
        if custom.iter().any(|(_, v)| *v == Verdict::Guard) {
            report.guarded += 1;
            continue;
        }
        let action = format!("{}@{method}", short_class(class));
        // vendég-route-on nincs kit jogosítani; ismeretlen middleware nem számít vendégnek
        let public = route
            .middleware
            .iter()
            .all(|m| benign(m) && !authenticating(m))
            && !analyzer.own_middleware(class);
        if public || analysis.subject == Subject::Own {
            report.skipped.push(Skip {
                route: format!("{} {} {action}", route.verb, route.uri),
                file: analysis.file.clone(),
                public,
            });
            continue;
        }
        let mut doubts: Vec<Doubt> = custom
            .iter()
            .map(|(name, verdict)| match verdict {
                Verdict::Unresolved => Doubt::Unresolved((*name).clone()),
                _ => Doubt::NoAbort((*name).clone()),
            })
            .collect();
        if analysis.ambiguous {
            doubts.push(Doubt::Ambiguous(analysis.methods));
        }
        if analysis.subject == Subject::Unknown {
            doubts.push(Doubt::Owner);
        }
        report.findings.push(AuthzFinding {
            verb: route.verb.clone(),
            uri: route.uri.clone(),
            name: route.name.clone(),
            action,
            write: analysis.write.clone(),
            file: analysis.file.clone(),
            partial,
            guess: !doubts.is_empty(),
            doubts,
        });
    }
    report
}
