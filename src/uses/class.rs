//! `--uses <Osztály>`: hol használják a (PHP) osztályt / interfészt / traitet, és mi fut mögötte — egy hívásban.
//!
//! Fajták: `def` (a deklaráció), `impl` (megvalósítók / leszármazottak, `(abstract)` jelöléssel; interfésznél a
//! megvalósított metódusok sora, a konfig-kulcs, amely alá be van kötve, és `never referenced`, ha a konkrét
//! osztályra semmi sem hivatkozik), `bind` (`$this->app->bind|singleton(X::class, …)`, és a címkézés:
//! `$this->app->tag([X::class, …], 'név')` / `tagged(X::class)`, a `tag 'név'` jelöléssel), `cfg` (konfig-érték:
//! `X::class` / `'X@metódus'`, a kulcs-úttal), `new`, `static` (`X::m()`, `X::class` máshol), `type` (paraméter /
//! property / visszatérési típus; a kimenet korlátozza).
//!
//! Az adat a projekt fájl-gráfjaiból jön (konténerek, `class_ref` / `new` / `static_call` hívások, típusjelzések) és
//! a típus-hierarchiából, nem szöveg-keresésből; a konfig-értékek a `super::config` olvasójából.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::config;
use super::text::snippet;
use super::{Item, Kind};
use crate::analysis::Analyzer;
use crate::field::rel_path;
use crate::index::{PhpWiring, TypeHierarchy, normalize_type, plain_name, same_type};
use crate::locate::ProjectSource;
use crate::model::FileGraph;

/// Egy `impl` sorban legfeljebb ennyi megvalósított metódus (`+N`).
const MAX_IMPL_METHODS: usize = 4;
/// A konténer-bekötő metódusok (kisbetűvel).
const BINDERS: &[&str] = &[
    "bind",
    "bindif",
    "singleton",
    "singletonif",
    "scoped",
    "scopedif",
    "instance",
    "extend",
    "alias",
];

/// A konténer címkéző metódusai (kisbetűvel): `tag([A::class, …], 'név')`, `tagged('név')`. Az osztály-hivatkozás
/// a hívás több sorában is állhat (soronként egy osztály), ezért a hívás sor-tartománya számít.
const TAGGERS: &[&str] = &["tag", "tagged"];
/// Egy címkéző hívás legfeljebb ennyi sort foghat át (a zárójel-párosítás korlátja).
const MAX_TAG_LINES: usize = 60;

/// Egy PHP-fájl (a Blade is: `.php`): a projekthez viszonyított, `/`-es út és a fájl-gráf.
pub(super) type PhpFile<'a> = (String, &'a FileGraph);

/// Egy deklarált PHP-típus.
pub(super) struct Decl {
    pub rel: String,
    pub line: u32,
    /// Rövid név.
    pub name: String,
    /// Teljes név, `\`-sel.
    pub fqn: String,
    /// Normalizált kulcs (`app::payments::cardgateway`).
    pub key: String,
    /// `class` | `interface` | `trait` | `enum`.
    pub kind: String,
    pub is_abstract: bool,
    extends: Vec<String>,
    implements: Vec<String>,
    /// A szülők (extends, implements, trait) normalizált kulcsai.
    parents: Vec<String>,
    /// A saját metódusok: (név, sor).
    methods: Vec<(String, u32)>,
}

impl Decl {
    /// Példányosítható-e (nem absztrakt osztály).
    fn concrete(&self) -> bool {
        self.kind == "class" && !self.is_abstract
    }

    /// `abstract class X extends A implements B`.
    fn signature(&self) -> String {
        let mut out = String::new();
        if self.is_abstract {
            out.push_str("abstract ");
        }
        out.push_str(&self.kind);
        out.push(' ');
        out.push_str(&self.name);
        for (word, list) in [("extends", &self.extends), ("implements", &self.implements)] {
            if !list.is_empty() {
                let names: Vec<&str> = list.iter().map(|name| short(name)).collect();
                out.push_str(&format!(" {word} {}", names.join(", ")));
            }
        }
        out
    }
}

/// A `\`-sel tagolt név utolsó szegmense.
fn short(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

/// A projekt PHP-típusai.
pub(super) struct Classes {
    decls: Vec<Decl>,
    by_key: HashMap<String, usize>,
    /// Kisbetűs rövid név → a deklarációk.
    by_short: HashMap<String, Vec<usize>>,
}

impl Classes {
    pub(super) fn build(files: &[PhpFile<'_>]) -> Self {
        let mut classes = Self {
            decls: Vec::new(),
            by_key: HashMap::new(),
            by_short: HashMap::new(),
        };
        for (rel, graph) in files {
            let graph: &FileGraph = graph;
            let namespace = graph.namespace.as_deref().unwrap_or("");
            for container in &graph.containers {
                if !matches!(
                    container.kind.as_str(),
                    "class" | "interface" | "trait" | "enum"
                ) {
                    continue;
                }
                let name = plain_name(&container.name).to_owned();
                let fqn = if namespace.is_empty() {
                    name.clone()
                } else {
                    format!("{namespace}\\{name}")
                };
                let key = normalize_type(&fqn);
                if key.is_empty() || classes.by_key.contains_key(&key) {
                    continue;
                }
                let list = |names: &Option<Vec<String>>| names.clone().unwrap_or_default();
                let parents = [&container.extends, &container.implements, &container.traits]
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|parent| normalize_type(parent))
                    .collect();
                classes.by_key.insert(key.clone(), classes.decls.len());
                classes
                    .by_short
                    .entry(name.to_ascii_lowercase())
                    .or_default()
                    .push(classes.decls.len());
                classes.decls.push(Decl {
                    rel: rel.clone(),
                    line: container.line,
                    name,
                    fqn,
                    key,
                    kind: container.kind.clone(),
                    is_abstract: container.is_abstract == Some(true),
                    extends: list(&container.extends),
                    implements: list(&container.implements),
                    parents,
                    methods: graph
                        .methods
                        .iter()
                        .filter(|method| {
                            graph.owns(container, method.container.as_deref(), method.line)
                        })
                        .map(|method| (plain_name(&method.name).to_owned(), method.line))
                        .collect(),
                });
            }
        }
        classes
    }

    /// A beírt névre illő típusok: teljes névnél (`App\X`) az az egy, rövid névnél minden ilyen nevű.
    fn named(&self, input: &str) -> Vec<usize> {
        if input.contains('\\') {
            return self
                .by_key
                .get(&normalize_type(input))
                .copied()
                .into_iter()
                .collect();
        }
        (0..self.decls.len())
            .filter(|&at| self.decls[at].name == input)
            .collect()
    }

    /// A konfig-érték osztálya (teljes név, vagy csak rövid név egy `'X@m'` stringben): a deklarációi.
    fn of_value(&self, class: &str) -> Vec<usize> {
        let key = normalize_type(class);
        if let Some(&at) = self.by_key.get(&key) {
            return vec![at];
        }
        let short_name = key.rsplit("::").next().unwrap_or(&key);
        self.by_short
            .get(short_name)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&at| same_type(&self.decls[at].key, &key))
            .collect()
    }

    /// A `method` (kis- / nagybetűtől függetlenül) a típusban vagy valamelyik projektbeli ősében: (típus, sor).
    fn method_line(&self, at: usize, method: &str) -> Option<(usize, u32)> {
        let mut seen: HashSet<usize> = HashSet::from([at]);
        let mut queue = vec![at];
        while let Some(current) = queue.pop() {
            let decl = &self.decls[current];
            if let Some((_, line)) = decl
                .methods
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(method))
            {
                return Some((current, *line));
            }
            for parent in &decl.parents {
                if let Some(&next) = self.by_key.get(parent)
                    && seen.insert(next)
                {
                    queue.insert(0, next);
                }
            }
        }
        None
    }

    /// Ami egy konfig-érték mögött fut: `Osztály::metódus fájl:sor`. A megnevezett metódus, annak híján a `handle` /
    /// `__invoke`, különben maga az osztály; `None`, ha az osztály nincs a projektben (vagy a rövid név nem egyértelmű).
    /// A második érték: bizonytalan-e (a megnevezett metódus nincs meg a projektbeli családban).
    pub(super) fn runs(&self, class: &str, method: Option<&str>) -> Option<(String, bool)> {
        let found = self.of_value(class);
        let [at] = found[..] else {
            return None;
        };
        let decl = &self.decls[at];
        let wanted: &[&str] = match &method {
            Some(method) => std::slice::from_ref(method),
            None => &["handle", "__invoke"],
        };
        let found = wanted
            .iter()
            .find_map(|name| Some((*name, self.method_line(at, name)?)));
        Some(match (found, method) {
            (Some((name, (owner, line))), _) => {
                let owner = &self.decls[owner];
                let (rel, class) = (&owner.rel, &decl.name);
                (format!("{class}::{name} {rel}:{line}"), false)
            }
            // a megnevezett metódus nincs meg (varázsmetódus, vendor-ős): az osztály, bizonytalanul
            (None, Some(method)) => (
                format!("{}::{method} {}:{}", decl.name, decl.rel, decl.line),
                true,
            ),
            (None, None) => (format!("{} {}:{}", decl.name, decl.rel, decl.line), false),
        })
    }
}

/// Egy fájl névfeloldása: a leírt típusnév lehetséges normalizált kulcsai.
struct Names<'a> {
    graph: &'a FileGraph,
}

impl Names<'_> {
    /// A leírt név (`X`, `Sub\X`, `\App\X`) kulcs-jelöltjei: az import / a névtér szerint feloldva, és változatlanul
    /// (a frontend néhol már a teljes nevet adja).
    fn keys(&self, written: &str) -> Vec<String> {
        let written = written.trim();
        if let Some(full) = written.strip_prefix('\\') {
            return vec![normalize_type(full)];
        }
        let (head, tail) = written.split_once('\\').unwrap_or((written, ""));
        let mut out = vec![normalize_type(written)];
        let resolved = match (
            self.graph.imports.get(head),
            self.graph.namespace.as_deref(),
        ) {
            (Some(full), _) if tail.is_empty() => full.to_owned(),
            (Some(full), _) => format!("{full}\\{tail}"),
            (None, Some(namespace)) if !namespace.is_empty() => format!("{namespace}\\{written}"),
            (None, _) => return out,
        };
        // a feloldott alak az első: a pontosabb
        out.insert(0, normalize_type(&resolved));
        out
    }

    /// Egy típusjelzés (`?Foo`, `Foo|Bar`, `Foo $x`, `Foo ...$rest`) típusneveinek kulcs-jelöltjei.
    fn hint_keys(&self, hint: &str) -> Vec<String> {
        let types = hint.split('$').next().unwrap_or(hint);
        types
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '\\'))
            .filter(|part| part.starts_with(|c: char| c.is_ascii_uppercase() || c == '\\'))
            .flat_map(|part| self.keys(part))
            .collect()
    }
}

/// A fájlok forrássorai (a környezet-szöveghez), fájlonként egyszer olvasva.
#[derive(Default)]
pub(super) struct Lines {
    files: HashMap<String, Vec<String>>,
}

impl Lines {
    /// A `rel` fájl sorai (egyszer olvasva; üres, ha nem olvasható).
    fn of(&mut self, root: &Path, rel: &str) -> &[String] {
        self.files.entry(rel.to_owned()).or_insert_with(|| {
            std::fs::read(root.join(rel))
                .map(|bytes| {
                    String::from_utf8_lossy(&bytes)
                        .lines()
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// A `rel` fájl `line` sora rövidítve (üres, ha nem olvasható).
    pub(super) fn snippet(&mut self, root: &Path, rel: &str, line: u32) -> String {
        self.of(root, rel)
            .get((line as usize).saturating_sub(1))
            .map(|text| snippet(text.trim()))
            .unwrap_or_default()
    }

    /// A `line` sorban kezdődő `name(…)` hívás utolsó sora (a zárójelek párosításával; a string-literálok zárójelei
    /// nem számítanak). Ha a hívás nem található vagy nem zárul le a korláton belül, a kezdősor.
    fn call_end(&mut self, root: &Path, rel: &str, line: u32, name: &str) -> u32 {
        let lines = self.of(root, rel);
        let first = (line as usize).saturating_sub(1);
        let Some(start) = lines.get(first).and_then(|text| {
            let lower = text.to_ascii_lowercase();
            lower.find(&format!("{name}(")).map(|at| at + name.len())
        }) else {
            return line;
        };
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        for (offset, text) in lines.iter().skip(first).take(MAX_TAG_LINES).enumerate() {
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
}

/// Egy címkéző hívás (`tag` / `tagged`): a hívó, a hívás sor-tartománya és a címke, ahogy le van írva (`'gateways'`,
/// `Gateway::class`; üres, ha nem olvasható ki).
struct Tagging<'a> {
    caller: Option<&'a str>,
    lines: std::ops::RangeInclusive<u32>,
    name: String,
}

impl Tagging<'_> {
    /// A hivatkozás sorának szövege: a forrássor, elé a `tag 'név'`, ha a sorból magából nem derül ki (a több soros
    /// lista egy eleme: `CardGateway::class,`).
    fn text(&self, source: String) -> String {
        let told = source.to_ascii_lowercase().contains("->tag")
            && (self.name.is_empty() || source.contains(&self.name));
        if told {
            return source;
        }
        let label = format!("tag {}", self.name);
        format!("{} · {source}", label.trim_end())
    }
}

/// A `tag([...], címke)` hívás záró sorának utolsó argumentuma (`], PaymentGateway::class);` → `PaymentGateway::class`);
/// üres, ha a sorban nincs vessző (a címke nem ebben a sorban áll).
fn last_argument(text: &str) -> String {
    let body = text.rfind(')').map_or(text, |end| &text[..end]);
    body.rsplit_once(',')
        .map(|(_, last)| last.trim().trim_matches(['\'', '"']).to_owned())
        .unwrap_or_default()
}

/// A hívás célosztályának kulcsa: a feloldott név (a `::metódus` nélkül), annak híján a leírt név az importokkal.
/// (`class_ref`: `X` vagy `X::metódus`; `static_call`: `X::metódus`; `new`: `X`.)
fn call_class(names: &Names<'_>, call: &crate::model::Call) -> Vec<String> {
    let class = |target: &str| -> String {
        target
            .rsplit_once("::")
            .map_or(target, |(class, _)| class)
            .to_owned()
    };
    match &call.resolved {
        Some(resolved) => vec![normalize_type(&class(resolved))],
        None => names.keys(&class(&call.target)),
    }
}

/// A `keys` kulcs-jelöltek a `container` (a hivatkozás helyének osztálya) saját típusára mutatnak-e.
fn is_own(names: &Names<'_>, container: Option<&str>, keys: &[String]) -> bool {
    container.is_some_and(|container| {
        let own = names.keys(plain_name(container));
        own.first().is_some_and(|own| keys.contains(own))
    })
}

/// A hívás fogadója a konténer lehet-e (`$this->app`, `$app`, `app()`; fogadó nélkül is).
fn on_container(call: &crate::model::Call) -> bool {
    call.on
        .as_deref()
        .is_none_or(|on| on.to_ascii_lowercase().contains("app"))
}

/// Az osztály-mód találatai.
struct Found {
    items: Vec<Item>,
    note: Option<String>,
}

fn collect(root: &Path, files: &[PhpFile<'_>], input: &str) -> Option<Found> {
    let classes = Classes::build(files);
    let targets = classes.named(input);
    if targets.is_empty() {
        return None;
    }
    let target_keys: HashSet<&str> = targets
        .iter()
        .map(|&at| classes.decls[at].key.as_str())
        .collect();
    let hits = |keys: &[String]| keys.iter().any(|key| target_keys.contains(key.as_str()));
    let hierarchy = TypeHierarchy::from_graphs(files.iter().map(|(_, graph)| *graph));
    let configs = config::load_all(root);
    // a szolgáltatók bekötései (a `$bindings` tömb és a bind-hívások): a bind-sor megmondja a konkrét osztályt
    let records: Vec<(&str, &FileGraph)> = files
        .iter()
        .map(|(rel, graph)| (rel.as_str(), *graph))
        .collect();
    let wiring = PhpWiring::of_bindings(&records, &|rel| {
        std::fs::read_to_string(root.join(rel)).ok()
    });
    let binding_at = |rel: &str, line: u32| {
        wiring
            .bindings()
            .iter()
            .find(|b| b.site.1 == line && b.site.0 == rel)
    };
    let mut lines = Lines::default();
    let mut items: Vec<Item> = Vec::new();
    // amire van `new` / `::class` / statikus hívás / konfig-érték / típusjelzés (a konténer ebből példányosít)
    let mut referenced: HashSet<String> = HashSet::new();

    // konfig-értékek: a cél-osztály `cfg` sorai, és osztályonként a kulcsok (az `impl` sorokhoz)
    let mut config_keys: HashMap<usize, Vec<String>> = HashMap::new();
    let mut config_sites: HashSet<(String, u32)> = HashSet::new();
    for file in &configs {
        for entry in &file.entries {
            let Some((class, method)) = entry.target() else {
                continue;
            };
            let key = entry.key(&file.name);
            for at in classes.of_value(class) {
                let decl = &classes.decls[at];
                referenced.insert(decl.key.clone());
                config_keys.entry(at).or_default().push(key.clone());
                if target_keys.contains(decl.key.as_str()) {
                    config_sites.insert((file.file.clone(), entry.line));
                    items.push(Item {
                        kind: Kind::Cfg,
                        file: file.file.clone(),
                        line: entry.line,
                        text: match method {
                            Some(method) => format!("{key} → {}::{method}", decl.name),
                            None => key.clone(),
                        },
                        unsure: false,
                    });
                }
            }
        }
    }

    for (rel, graph) in files {
        let graph: &FileGraph = graph;
        let names = Names { graph };
        // a konténer-bekötések sorai: (hívó, sor)
        let binders: HashSet<(Option<&str>, u32)> = graph
            .calls
            .iter()
            .filter(|call| {
                BINDERS.contains(&call.target.to_ascii_lowercase().as_str()) && on_container(call)
            })
            .map(|call| (call.caller.as_deref(), call.line))
            .collect();
        // a címkézések (`tag([...], 'név')`, `tagged('név')`): a hívás sorai és a címke
        let mut taggings: Vec<Tagging<'_>> = Vec::new();
        for call in graph.calls.iter().filter(|call| on_container(call)) {
            let target = call.target.to_ascii_lowercase();
            if !TAGGERS.contains(&target.as_str()) {
                continue;
            }
            let args = call.args.as_deref().unwrap_or_default();
            // `tag(osztályok, címke)`: az utolsó argumentum; `tagged(címke)`: az első
            let name = if target == "tag" {
                args.last().filter(|_| args.len() > 1)
            } else {
                args.first()
            };
            let end = lines.call_end(root, rel, call.line, &target);
            // nem sztring címke (`X::class`): a hívás záró sorából, az utolsó vessző és a `)` közül
            let name = match name {
                Some(name) => name.clone(),
                None if target == "tag" => lines
                    .of(root, rel)
                    .get((end as usize).saturating_sub(1))
                    .map(|text| last_argument(text))
                    .unwrap_or_default(),
                None => String::new(),
            };
            taggings.push(Tagging {
                caller: call.caller.as_deref(),
                lines: call.line..=end,
                name,
            });
        }
        for call in &graph.calls {
            let tagging = taggings.iter().find(|tagging| {
                call.kind == "class_ref"
                    && tagging.caller == call.caller.as_deref()
                    && tagging.lines.contains(&call.line)
            });
            let kind = match call.kind.as_str() {
                "class_ref" => {
                    if tagging.is_some()
                        || binders.contains(&(call.caller.as_deref(), call.line))
                        || binding_at(rel, call.line).is_some()
                    {
                        Kind::Bind
                    } else {
                        Kind::Static
                    }
                }
                "new" => Kind::New,
                "static_call" => Kind::Static,
                _ => continue,
            };
            let keys = call_class(&names, call);
            // a saját osztályon belüli `self::` / `new static` / `self::class` nem használat
            if is_own(&names, call.container.as_deref(), &keys) {
                continue;
            }
            referenced.extend(keys.iter().cloned());
            if !hits(&keys) || config_sites.contains(&(rel.clone(), call.line)) {
                continue;
            }
            let source = lines.snippet(root, rel, call.line);
            let mut text = match tagging {
                Some(tagging) => tagging.text(source),
                None => source,
            };
            // az absztrakció bind-sora: a feloldott konkrét osztály (`⇒ StripeGateway`), ha a sor nem mondja
            if matches!(kind, Kind::Bind)
                && tagging.is_none()
                && let Some(binding) = binding_at(rel, call.line)
                && !binding.dynamic
                && let Some(concrete) = &binding.concrete_key
                && hits(&[normalize_type(&binding.abstract_key)])
                && !text.contains(plain_name(concrete))
            {
                text.push_str(&format!(
                    " ⇒ {}{}",
                    plain_name(concrete),
                    binding.kind.label()
                ));
            }
            items.push(Item {
                kind,
                text,
                file: rel.clone(),
                line: call.line,
                unsure: false,
            });
        }
        for lit in &graph.strings {
            // osztálynév-string (`'App\X'`, `'X@m'`): hivatkozás az osztályra
            let value = lit.value.trim();
            let class = value
                .split_once('@')
                .or_else(|| value.split_once("::"))
                .map_or(value, |(class, _)| class);
            if class.contains('\\') || class != value {
                for at in classes.of_value(class) {
                    referenced.insert(classes.decls[at].key.clone());
                }
            }
        }
        let mut hint = |keys: Vec<String>, line: u32, text: String, items: &mut Vec<Item>| {
            referenced.extend(keys.iter().cloned());
            if hits(&keys) {
                items.push(Item {
                    kind: Kind::Type,
                    file: rel.clone(),
                    line,
                    text,
                    unsure: false,
                });
            }
        };
        for method in &graph.methods {
            let owner = method.container.as_deref().map(plain_name).unwrap_or("");
            let name = plain_name(&method.name);
            let label = if owner.is_empty() {
                name.to_owned()
            } else {
                format!("{owner}::{name}")
            };
            // a saját típusára mutató jelzés (`: Foo` a `Foo`-ban) nem használat
            let container = method.container.as_deref();
            for param in &method.params {
                let keys = names.hint_keys(param);
                if !is_own(&names, container, &keys) {
                    hint(keys, method.line, format!("{label}({param})"), &mut items);
                }
            }
            if let Some(ret) = &method.return_type {
                let keys = names.hint_keys(ret);
                if !is_own(&names, container, &keys) {
                    hint(keys, method.line, format!("{label}(): {ret}"), &mut items);
                }
            }
        }
        for property in &graph.properties {
            let Some(type_hint) = &property.type_hint else {
                continue;
            };
            let keys = names.hint_keys(type_hint);
            if is_own(&names, property.container.as_deref(), &keys) {
                continue;
            }
            let owner = property.container.as_deref().map(plain_name).unwrap_or("");
            let text = format!("{owner}::${}: {type_hint}", property.name);
            hint(keys, property.line, text, &mut items);
        }
    }
    // egy hivatkozott osztály az őseit is élővé teszi (a leszármazott példánya az ős kódját futtatja)
    let mut live = referenced.clone();
    for key in &referenced {
        live.extend(hierarchy.ancestors(key).into_iter().map(|(name, _)| name));
    }
    let lang = crate::i18n::lang();
    let dead = crate::tfl!(lang, "never referenced", "sehol sem hivatkozott");

    for &at in &targets {
        let decl = &classes.decls[at];
        let mut text = decl.signature();
        if decl.concrete() && !live.contains(&decl.key) {
            text.push_str(&format!(" · {dead}"));
        }
        items.push(Item {
            kind: Kind::Def,
            file: decl.rel.clone(),
            line: decl.line,
            text,
            unsure: false,
        });
        // a leszármazottak: a család az ősök és a típus maga nélkül
        let ancestors: HashSet<String> = hierarchy
            .ancestors(&decl.key)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        for key in hierarchy.family(&decl.key) {
            if key == decl.key || ancestors.contains(&key) || target_keys.contains(key.as_str()) {
                continue;
            }
            let Some(&child_at) = classes.by_key.get(&key) else {
                continue;
            };
            let child = &classes.decls[child_at];
            let mut text = child.name.clone();
            if child.is_abstract {
                text.push_str(" (abstract)");
            }
            if let Some(parent) = child.extends.first().filter(|_| child.kind != "interface") {
                text.push_str(&format!(" extends {}", short(parent)));
            }
            if child.concrete() && !live.contains(&child.key) {
                text.push_str(&format!(" · {dead}"));
            } else {
                // a cél metódusai közül amit ez a típus maga definiál
                let own: Vec<&(String, u32)> = child
                    .methods
                    .iter()
                    .filter(|(name, _)| {
                        decl.methods
                            .iter()
                            .any(|(wanted, _)| wanted.eq_ignore_ascii_case(name))
                    })
                    .collect();
                for (name, line) in own.iter().take(MAX_IMPL_METHODS) {
                    text.push_str(&format!(" · :{line} {name}"));
                }
                if own.len() > MAX_IMPL_METHODS {
                    text.push_str(&format!(" +{}", own.len() - MAX_IMPL_METHODS));
                }
                if let Some(keys) = config_keys.get(&child_at) {
                    text.push_str(&format!(" · cfg {}", keys.join(", ")));
                }
            }
            items.push(Item {
                kind: Kind::Impl,
                file: child.rel.clone(),
                line: child.line,
                text,
                unsure: false,
            });
        }
    }
    let note = (targets.len() > 1).then(|| {
        let count = targets.len();
        let list = targets
            .iter()
            .map(|&at| {
                let decl = &classes.decls[at];
                format!("{} ({}:{})", decl.fqn, decl.rel, decl.line)
            })
            .collect::<Vec<_>>()
            .join(", ");
        crate::tfl!(
            lang,
            "{count} classes named {input}, merged below: {list} · the full name picks one\n",
            "{count} {input} nevű osztály, alább összevonva: {list} · a teljes név választ közülük\n"
        )
    });
    Some(Found { items, note })
}

/// A beírt név osztálynév-alakú-e: `\`-sel tagolt azonosítók, az utolsó nagybetűvel kezdődik.
fn class_shaped(input: &str) -> bool {
    let ident = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !part.starts_with(|c: char| c.is_ascii_digit())
    };
    input.split('\\').all(ident) && short(input).starts_with(|c: char| c.is_ascii_uppercase())
}

/// A projekt fájljaival (`ProjectSource`: a projekt-gráfból, annak híján elemzéssel); `None`, ha nem olvasható.
pub(super) fn with_project<R>(root: &Path, visit: impl FnOnce(&[PhpFile<'_>]) -> R) -> Option<R> {
    ProjectSource::new(root, Analyzer::shared())
        .with_files(|files| {
            let php: Vec<PhpFile<'_>> = files
                .iter()
                .map(|file| (rel_path(root, file.path), file.graph))
                .filter(|(rel, _)| rel.to_ascii_lowercase().ends_with(".php"))
                .collect();
            visit(&php)
        })
        .ok()
}

/// A `--uses <Osztály>` találatai és a több azonos nevű osztály jegyzete; `None`, ha a név nem osztálynév-alakú,
/// vagy nem deklarált PHP-típus (akkor a név-mód válaszol).
pub(super) fn run(root: &Path, input: &str) -> Option<(Vec<Item>, Option<String>)> {
    let name = input.trim().trim_start_matches('\\');
    if !class_shaped(name) {
        return None;
    }
    let found = with_project(root, |files| collect(root, files, name))??;
    Some((found.items, found.note))
}
