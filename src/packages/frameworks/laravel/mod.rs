//! Laravel: a projekt route-táblája (`routes/*.php`) és a JS / Vue Ziggy `route('név')` hívások kötése hozzá.
//! Facade: `Laravel` — a route-tábla (`routes.rs`, a route-fájlok forrásából: csoportok, resource-ok, nevek), és ha a
//! kérés igényli, a projekt `route(..)` hivatkozásai. A kimenetek: az outline `route::név → POST /uri · X@m` linkje a
//! JS-hívásnál (hiányzó névnél `⚠ no route`), a controller-metódus `route:` sora, a json `route` mezője és a `ziggy`
//! nézet (`view.rs`: ismeretlen route-nevek). Az Inertia `useForm` űrlap-szerződés (`forms.rs` + `rules.rs`): a küldött
//! mezők ↔ a controller validációja — `form:` sor az outline-ban, `form` mező a json-ban, `forms` nézet. Nem új
//! szekció: link — ezért kevés token. Az Eloquent-modell összefoglaló (`models.rs` + `schema.rs`): a tábla oszlopai a
//! migrációkból, fillable / casts / relációk — `table:` sor az outline-ban, a reláció célja, json `model` mező és a
//! `models` nézet.

mod cache;
mod forms;
mod http;
mod models;
mod parts;
pub(crate) mod preset;
mod route_cfg;
mod routes;
mod rule_fields;
mod rules;
mod schema;
mod table;
mod trace;
mod view;
pub(crate) mod wayfinder;

#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod forms_tests;
#[cfg(test)]
mod models_tests;
#[cfg(test)]
mod targeted_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use super::files::ProjectFiles;
use super::inertia::{Inertia, render};
use crate::core::srcscan::Dialect;
use crate::i18n::Lang;
use crate::model::{Call, FileGraph};
use crate::packages::Packages;
pub(crate) use http::ClientRequest;
pub(crate) use models::extends_model_base;
pub(crate) use models::{Model, ModelData};
use parts::{FormContracts, ModelCatalog, RouteRefs, RouteTable};
pub(crate) use routes::{Action, Route, short_class};
pub(crate) use rule_fields::rule_sources;
#[cfg(test)]
pub(crate) use schema::Column;
pub(crate) use schema::{plural, snake};
pub(crate) use trace::{AppCalls, WIRE_MARK};

/// Egy route-fájl (`text`: a forrása, `imports`: a `use`-ai) controller-akciói: (a route sora, a teljes osztálynév, a
/// metódus). A hívó-index (`crate::index::PhpWiring`) ebből köti a route-ot a controller-metódushoz ott, ahol a route
/// sorában nincs `X::class` (controller-csoport, `'X@m'`); a csoportból betöltött további fájlok nélkül.
pub(crate) fn controller_actions(
    text: &str,
    imports: &crate::model::Imports,
) -> Vec<(u32, String, String)> {
    routes::parse_file("", text, imports)
        .into_iter()
        .filter_map(|route| match route.action {
            Action::Controller { class, method } => Some((route.line, class, method)),
            _ => None,
        })
        .collect()
}

/// A framework neve a `FRAMEWORKS` regiszterben (`laravel/framework`): ez kapcsolja be a stratégiát.
pub(crate) const NAME: &str = "laravel";

/// A route-fájlok mappája a gyökérhez relatívan.
const ROUTES_DIR: &str = "routes/";
/// A controller-metódus `route:` sorában legfeljebb ennyi route (a többi `+N`).
const MAX_ROUTES: usize = 3;

/// Egy `route('név')` hivatkozás a projektben (a ziggy nézethez).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reference {
    /// A fájl a gyökérhez relatívan.
    file: String,
    line: u32,
    name: String,
    /// JS / Vue hívás (különben PHP: `route()`, `to_route()`, `redirect()->route()`).
    js: bool,
}

/// A Laravel-kötések egy projektre: a gyökér és a lemezes cache, a részek (`parts.rs`) pedig külön típusban.
#[derive(Debug, Clone)]
pub(crate) struct Laravel {
    /// A projekt gyökere, és a kanonikus alakja (a sorok útja bármelyikkel kezdődhet).
    root: PathBuf,
    canonical: Option<PathBuf>,
    /// A route-tábla (a `scan` után; előtte üres).
    table: RouteTable,
    /// A `route(..)` hivatkozások (csak a `references` kéréssel végzett `scan` után).
    refs: RouteRefs,
    /// Az ellenőrzött `useForm` küldések (csak a `scan_forms` után).
    forms: FormContracts,
    /// Az Eloquent-modellek és a migrációk sémája (csak a `scan_models` után).
    models: ModelCatalog,
    /// A lemezes cache (`cache.rs`): csak a célzott egy-fájlos betöltés alatt van bekapcsolva.
    cache: Option<cache::Handle>,
}

/// A hívás route-neve: Ziggy `route('név')` JS-hívás string-literál névvel (a gráf `resolved`-je `route::név`);
/// dinamikus névnél, `route()`-nál és a `route().current('x.*')` mintáknál `None`.
pub(crate) fn route_name(call: &Call) -> Option<&str> {
    if call.category != "route_helper" || call.target.contains('.') {
        return None;
    }
    let name = call.resolved.as_deref()?.strip_prefix("route::")?;
    (!name.is_empty() && !name.contains('*')).then_some(name)
}

/// A route-fájlok forrásából (`(rel, szöveg)` párok) a nevesített route-ok teljes nevei (csoport-előtaggal és a
/// resource-ok generált neveivel); a `rename route` ezzel ellenőrzi, hogy a régi név létezik és az új szabad.
pub(crate) fn route_names(files: &[(String, String)]) -> Vec<String> {
    let imports = crate::model::Imports::default();
    let sources: Vec<(&str, &str, &crate::model::Imports)> = files
        .iter()
        .map(|(rel, text)| (rel.as_str(), text.as_str(), &imports))
        .collect();
    resolve_routes(&sources, Vec::new(), &route_cfg::Configs::default())
        .into_iter()
        .flat_map(|parsed| parsed.routes)
        .filter_map(|route| route.name)
        .collect()
}

/// Egy route-fájl beolvasott route-jai.
struct ParsedFile {
    rel: String,
    routes: Vec<Route>,
    /// A legfelső szinten (üres környezettel) olvasva; `false`: egy csoport töltötte be, a csoport környezetével.
    top: bool,
    /// A konfig-ciklussal kibontott láncok sor-tartományai.
    expanded: Vec<(u32, u32)>,
}

/// A route-fájlok (`(rel, szöveg, use-ok)`) route-jai: amit egy csoport tölt be (`->group(base_path('routes/x.php'))`,
/// `require __DIR__.'/x.php'` egy csoportban; `entry`: a `bootstrap/app.php` / provider-ek ilyen csoportjai), az a
/// csoport uri-előtagjával, név-előtagjával és controllerével, a többi a legfelső szinten.
fn resolve_routes(
    files: &[(&str, &str, &crate::model::Imports)],
    entry: Vec<routes::Include>,
    configs: &route_cfg::Configs,
) -> Vec<ParsedFile> {
    let top = routes::Ctx::default();
    let defaults: Vec<routes::Parsed> = files
        .iter()
        .map(|(rel, text, imports)| routes::parse_file_cfg(rel, text, imports, &top, configs))
        .collect();
    // a csoportból betöltött fájlok: ezeket csak a csoport környezetével olvassuk (a legfelső szint hamis neveket adna)
    let targets: std::collections::BTreeSet<String> = entry
        .iter()
        .chain(defaults.iter().flat_map(|parsed| &parsed.includes))
        .map(|include| include.file.clone())
        .collect();
    let mut out = Vec::new();
    let mut queue: std::collections::VecDeque<routes::Include> = entry.into();
    for ((rel, ..), parsed) in files.iter().zip(defaults) {
        if targets.contains(*rel) {
            continue;
        }
        out.push(ParsedFile {
            rel: (*rel).to_owned(),
            routes: parsed.routes,
            top: true,
            expanded: parsed.expanded,
        });
        queue.extend(parsed.includes);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut budget = 256usize;
    while let Some(include) = queue.pop_front() {
        budget = budget.saturating_sub(1);
        if budget == 0 {
            break;
        }
        if !seen.insert((include.file.clone(), include.ctx.clone())) {
            continue;
        }
        let Some((rel, text, imports)) = files.iter().find(|(rel, ..)| *rel == include.file) else {
            continue;
        };
        let parsed = routes::parse_file_cfg(rel, text, imports, &include.ctx, configs);
        out.push(ParsedFile {
            rel: (*rel).to_owned(),
            routes: parsed.routes,
            top: false,
            expanded: parsed.expanded,
        });
        queue.extend(parsed.includes);
    }
    out
}

/// PHP-oldali route-hivatkozás hívott neve: `route(..)`, `to_route(..)`, `redirect()->route(..)`,
/// `Redirect::route(..)` / `URL::route(..)`; a `$request->route('param')` nem (az paraméter-név, nem route-név).
fn php_reference_fn(call: &Call) -> Option<&'static str> {
    let target = call.target.trim_start_matches('\\');
    match call.kind.as_str() {
        "func_call" => match target.rsplit('\\').next()?.to_ascii_lowercase().as_str() {
            "route" => Some("route"),
            "to_route" => Some("to_route"),
            _ => None,
        },
        "method_call" => (target == "route" && call.on_expr()).then_some("route"),
        "static_call" => {
            let (class, method) = target.rsplit_once("::")?;
            let class = class.rsplit('\\').next()?;
            let named = ["route", "signedroute", "temporarysignedroute"]
                .into_iter()
                .find(|m| method.eq_ignore_ascii_case(m))?;
            (class.eq_ignore_ascii_case("redirect") || class.eq_ignore_ascii_case("url"))
                .then_some(named)
        }
        _ => None,
    }
}

impl Laravel {
    /// Csak ha a projekt Laravelt használ (a `Packages::frameworks()` szerint).
    pub(crate) fn detect(root: &Path, packages: &Packages) -> Option<Self> {
        packages
            .frameworks()
            .contains(&NAME)
            .then(|| Self::new(root))
    }

    pub(crate) fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            canonical: root.canonicalize().ok().filter(|c| c != root),
            table: RouteTable::default(),
            refs: RouteRefs::default(),
            forms: FormContracts::default(),
            models: ModelCatalog::default(),
            cache: None,
        }
    }

    /// A route-tábla a `routes/**/*.php` fájlokból (a forrásukból; az osztálynevek a fájl `use`-aiból). `references`
    /// esetén a projekt `route(..)` hivatkozásai is: a JS / Vue hívásoknál a gráf `resolved`-je, a PHP-nál a
    /// hívás sorának forrása.
    pub(crate) fn scan<'g>(
        &mut self,
        graphs: impl IntoIterator<Item = (&'g Path, &'g FileGraph)>,
        files: &dyn ProjectFiles,
        references: bool,
    ) {
        // a route-fájlok előbb csak összegyűlnek: a tábla csak a ténylegesen betöltöttekből épül (`loaded`)
        let mut route_files: Vec<(String, String, &'g FileGraph)> = Vec::new();
        // a Wayfinder generált függvényeinek hívásai: a route-nevük csak a kész táblából derül ki
        let mut generated_calls: Vec<(String, u32, wayfinder::Ref)> = Vec::new();
        for (path, graph) in graphs {
            let Some(rel) = self.relative_path(path) else {
                continue;
            };
            if rel.starts_with(ROUTES_DIR) && rel.ends_with(".php") {
                if let Some(text) = files.read(path) {
                    route_files.push((rel, text, graph));
                }
            } else {
                // route-fájlon kívüli segéd (`LocalizedRoutes::register`): a ciklusban, interpolált névvel
                // felvett route-ok nem látszanak a táblában, csak a dinamikus név gyanúja marad
                if rel.ends_with(".php")
                    && registers_routes(graph)
                    && let Some(text) = files.read(path)
                {
                    self.table.dynamic_names.extend(
                        dynamic_name_lines(&text)
                            .into_iter()
                            .map(|line| (rel.clone(), line)),
                    );
                }
                if references {
                    self.collect_references(&rel, path, graph, files, &mut generated_calls);
                }
            }
        }
        // út szerinti sorrend: a teljes projekt-bejárás és a célzott beolvasás ugyanazt a táblát (és a controller
        // `route:` sorában ugyanazt a sorrendet) adja
        route_files.sort_by(|a, b| a.0.cmp(&b.0));
        let loaded = self.loaded_route_files(&route_files, files);
        let prefix = self.api_prefix(files);
        // betöltött (`require`-olt), de a bejárásból kimaradt route-fájl — jellemzően a `.gitignore`-olt, csak helyben
        // létező, feltételesen behúzott fájl (`if (app()->isLocal()) require __DIR__.'/local.php';`): a lemezről olvassuk
        let present: std::collections::BTreeSet<&str> =
            route_files.iter().map(|(rel, ..)| rel.as_str()).collect();
        let extra: Vec<(String, String)> = loaded
            .iter()
            .flatten()
            .filter(|rel| !present.contains(rel.as_str()))
            .filter_map(|rel| Some((rel.clone(), files.read(&self.root.join(rel))?)))
            .collect();
        let no_imports = crate::model::Imports::default();
        let mut sources: Vec<(&str, &str, &crate::model::Imports)> = extra
            .iter()
            .map(|(rel, text)| (rel.as_str(), text.as_str(), &no_imports))
            .collect();
        for (rel, text) in &extra {
            self.table.dynamic_names.extend(
                dynamic_name_lines(text)
                    .into_iter()
                    .map(|line| (rel.clone(), line)),
            );
        }
        for (rel, text, graph) in &route_files {
            if loaded.as_ref().is_some_and(|loaded| !loaded.contains(rel)) {
                self.table.unloaded.push(rel.clone());
                continue;
            }
            sources.push((rel.as_str(), text.as_str(), &graph.imports));
            self.table.dynamic_names.extend(
                dynamic_name_lines(text)
                    .into_iter()
                    .map(|line| (rel.clone(), line)),
            );
        }
        sources.sort_by(|a, b| a.0.cmp(b.0));
        // a konfig-ciklusok forrása: a `config/*.php` literál tömbjei (csak ha egy route-fájl olvas konfigot)
        let configs = if sources.iter().any(|(_, text, _)| text.contains("config(")) {
            route_cfg::Configs::load(&self.root, files)
        } else {
            route_cfg::Configs::default()
        };
        let mut expanded: Vec<(String, (u32, u32))> = Vec::new();
        for mut parsed in resolve_routes(&sources, self.entry_includes(files), &configs) {
            expanded.extend(
                parsed
                    .expanded
                    .iter()
                    .map(|&range| (parsed.rel.clone(), range)),
            );
            // a `routes/api.php` route-jai elé a Laravel `/api`-t tesz (vagy a `bootstrap/app.php` `apiPrefix:`-át);
            // ha egy csoport tölti be (régi `RouteServiceProvider`), az előtagot a csoport adja
            if parsed.top && parsed.rel == "routes/api.php" {
                for route in &mut parsed.routes {
                    route.uri = if route.uri == "/" {
                        format!("/{prefix}")
                    } else {
                        format!("/{prefix}{}", route.uri)
                    };
                }
            }
            self.table.routes.extend(parsed.routes);
        }
        // a kibontott konfig-ciklus `->name($név)`-e már nem dinamikus: a nevei a táblában vannak
        self.table.dynamic_names.retain(|(file, line)| {
            !expanded
                .iter()
                .any(|(rel, (from, to))| rel == file && (*from..=*to).contains(line))
        });
        self.table.rebuild_names();
        // a generált függvény (`store()` a `@/actions/..`-ból, `edit()` a `@/routes/..`-ból) a route-ja nevére oldva
        if !generated_calls.is_empty() {
            let root = self.root.clone();
            let mut reader = wayfinder::Reader::new(&root, files);
            for (file, line, reference) in generated_calls {
                let name = reader
                    .export(&reference)
                    .and_then(|export| self.wayfinder_route(&export, None)?.name.clone());
                if let Some(name) = name {
                    self.refs.push(Reference {
                        file,
                        line,
                        name,
                        js: true,
                    });
                }
            }
        }
    }

    fn collect_references(
        &mut self,
        rel: &str,
        path: &Path,
        graph: &FileGraph,
        files: &dyn ProjectFiles,
        generated_calls: &mut Vec<(String, u32, wayfinder::Ref)>,
    ) {
        if graph.module.is_some() {
            // a generált fájlok egymás közti hívásai nem hivatkozások
            let generated =
                wayfinder::generated_dir(rel).is_none() && wayfinder::imports_any(&graph.imports);
            for call in &graph.calls {
                if let Some(name) = route_name(call) {
                    self.refs.push(Reference {
                        file: rel.to_owned(),
                        line: call.line,
                        name: name.to_owned(),
                        js: true,
                    });
                } else if generated
                    && let Some(reference) = call
                        .resolved
                        .as_deref()
                        .and_then(|resolved| wayfinder::reference(resolved, &graph.imports))
                {
                    generated_calls.push((rel.to_owned(), call.line, reference));
                }
            }
            return;
        }
        // Blade-sablon: a `route('név')` hívás `resolved`-je `route::név` (a Blade-frontend adja), mint a JS-nél
        if rel.ends_with(".blade.php") {
            for call in &graph.calls {
                if let Some(name) = route_name(call) {
                    self.refs.push(Reference {
                        file: rel.to_owned(),
                        line: call.line,
                        name: name.to_owned(),
                        js: false,
                    });
                }
            }
            return;
        }
        if !rel.ends_with(".php") {
            return;
        }
        let candidates: Vec<(&Call, &str)> = graph
            .calls
            .iter()
            .filter_map(|call| Some((call, php_reference_fn(call)?)))
            .collect();
        if candidates.is_empty() {
            return;
        }
        let Some(text) = files.read(path) else {
            return;
        };
        for (call, name) in candidates {
            let literal = render::source_args_named(&text, call.line, name, Dialect::Php)
                .and_then(|args| render::literal(args.first()?));
            // `->route(..)` csak a `redirect()` után route-hivatkozás (`$notifiable->route('mail', ..)`,
            // `$request->route('id')` nem); a `Route::has('x')`-szel őrzött hivatkozás futáskor ellenőrzött
            let real = |n: &String| {
                !n.contains('*')
                    && (call.kind != "method_call" || redirects_to(&text, n))
                    && !guarded(&text, n)
            };
            if let Some(name) = literal.filter(real) {
                self.refs.push(Reference {
                    file: rel.to_owned(),
                    line: call.line,
                    name,
                    js: false,
                });
            }
        }
    }

    /// A (sorokban álló, abszolút vagy relatív) fájl útja a gyökérhez relatívan, `/`-rel.
    pub(crate) fn rel(&self, file: &str) -> Option<String> {
        self.relative_path(Path::new(file))
    }

    fn relative_path(&self, path: &Path) -> Option<String> {
        // a gyökér levágása az abszolútság vizsgálata előtt: Windows-on a `/p/x` nem abszolút (nincs meghajtó), de
        // ugyanúgy a gyökér alatt van
        let stripped = path
            .strip_prefix(&self.root)
            .ok()
            .or_else(|| path.strip_prefix(self.canonical.as_ref()?).ok());
        let rel = match stripped {
            Some(rel) => rel,
            None if path.is_absolute() => return None,
            None => path,
        };
        let text = rel.to_string_lossy().replace('\\', "/");
        let mut text = text.as_str();
        while let Some(rest) = text.strip_prefix("./") {
            text = rest;
        }
        Some(text.to_owned())
    }

    /// A név által illesztett dinamikus nevű route (`{$code}.{$name}`) mintája, ha van ilyen a táblában.
    pub(crate) fn dynamic_pattern(&self, name: &str) -> Option<&str> {
        self.table
            .by_name
            .keys()
            .map(String::as_str)
            .find(|pattern| matches_dynamic(pattern, name))
    }

    /// A tábla route-jai (a `scan` után).
    #[cfg(test)]
    pub(crate) fn routes(&self) -> &[Route] {
        &self.table.routes
    }

    /// Egy (teljes gráfbeli) hívás route-ja: `None`, ha nem literál nevű `route(..)` hívás vagy a tábla üres;
    /// `Some(None)`, ha a név nem létezik.
    pub(crate) fn lookup(&self, call: &Call) -> Option<Option<&Route>> {
        if self.table.routes.is_empty() {
            return None;
        }
        let name = route_name(call)?;
        Some(
            self.table
                .by_name
                .get(name)
                .map(|&index| &self.table.routes[index]),
        )
    }

    /// Az outline a hívás célja után fűzött link: ` → POST /register · RegisteredUserController@store`, hiányzó
    /// névnél ` ⚠ no route`. A page-akciónál a page-fájl (`Pages/Dashboard.vue`), ha az Inertia-kötések ismerik.
    ///
    /// Ha a `route(..)` egy küldés argumentuma (`form.post(route('register'))` ugyanazon a soron, `siblings`), és a
    /// nevesített route igéje más, az azonos URI-jú, a küldés igéjével egyező route jön (a Breeze a `GET /register`-t
    /// nevezi el, a `POST /register` névtelen — az űrlap viszont oda küld).
    pub(crate) fn link_text(
        &self,
        call: &Call,
        siblings: &[Call],
        inertia: Option<&Inertia>,
        lang: Lang,
    ) -> Option<String> {
        Some(match self.lookup(call)? {
            Some(route) => format!(
                " → {}",
                describe(self.by_submit(route, call, siblings), inertia)
            ),
            // dinamikus nevű route-ok mellett csak gyanú
            None if route_name(call).is_some_and(|name| self.dynamic_pattern(name).is_some()) => {
                format!(
                    " {}",
                    lang.pick(
                        "? dynamic route, not verifiable",
                        "? dinamikus route, nem ellenőrizhető"
                    )
                )
            }
            None if !self.table.dynamic_names.is_empty() => format!(
                " {}",
                lang.pick("? no static route", "? nincs statikus route")
            ),
            None => format!(" {}", lang.pick("⚠ no route", "⚠ nincs ilyen route")),
        })
    }

    /// A küldés igéjéhez illő route (lásd `link_text`); ha nincs küldés vagy nincs ilyen route, maga a `route`.
    fn by_submit<'a>(&'a self, route: &'a Route, call: &Call, siblings: &[Call]) -> &'a Route {
        match submit_verb(call, siblings) {
            Some(verb) => self.for_verb(route, verb),
            None => route,
        }
    }

    /// A route, vagy ha az igéje nem fogadja a `verb`-et, az azonos URI-jú, az igét fogadó route (ha nincs: a `route`).
    fn for_verb<'a>(&'a self, route: &'a Route, verb: &str) -> &'a Route {
        if has_verb(&route.verb, verb) {
            return route;
        }
        self.table
            .routes
            .iter()
            .find(|other| other.uri == route.uri && has_verb(&other.verb, verb))
            .unwrap_or(route)
    }

    /// A controller-metódus `route:` sora: `route: POST /register (register), GET /x +2` (legfeljebb 3 route, a többi
    /// `+N`); ha a metódus nem route-akció: `None`. `namespace` + `container`: a controller teljes neve.
    pub(crate) fn route_line(
        &self,
        namespace: Option<&str>,
        container: &str,
        method: &str,
    ) -> Option<String> {
        let full = match namespace.filter(|ns| !ns.is_empty()) {
            Some(ns) => format!("{}\\{container}", ns.trim_matches('\\')),
            None => container.to_owned(),
        };
        let hits: Vec<&Route> = self
            .table
            .routes
            .iter()
            .filter(|route| match &route.action {
                Action::Controller { class, method: m } => {
                    m == method && (*class == full || (!class.contains('\\') && class == container))
                }
                _ => false,
            })
            .collect();
        if hits.is_empty() {
            return None;
        }
        let shown: Vec<String> = hits
            .iter()
            .take(MAX_ROUTES)
            .map(|route| match &route.name {
                Some(name) => format!("{} {} ({name})", route.verb, route.uri),
                None => format!("{} {}", route.verb, route.uri),
            })
            .collect();
        let mut line = format!("route: {}", shown.join(", "));
        if hits.len() > MAX_ROUTES {
            line.push_str(&format!(", +{}", hits.len() - MAX_ROUTES));
        }
        Some(line)
    }
}

/// `POST /register · RegisteredUserController@store` (a page-akciónál a page-fájl rövid alakja, ha ismert).
fn describe(route: &Route, inertia: Option<&Inertia>) -> String {
    let action = match &route.action {
        Action::Page(page) => inertia
            .and_then(|inertia| inertia.resolve(page))
            .map_or_else(|| route.action.label(), |link| link.short),
        other => other.label(),
    };
    format!("{} {} · {action}", route.verb, route.uri)
}

/// A `route(..)` hívással azonos sorú küldés igéje (`form.post(..)`, `router.put(..)`, `useForm().delete(..)`).
fn submit_verb(call: &Call, siblings: &[Call]) -> Option<&'static str> {
    siblings
        .iter()
        .filter(|other| other.line == call.line && !std::ptr::eq(*other, call))
        .find_map(|other| {
            let target = other.resolved.as_deref().unwrap_or(&other.target);
            match target
                .rsplit(['.', ':'])
                .next()?
                .to_ascii_lowercase()
                .as_str()
            {
                "post" => Some("POST"),
                "put" => Some("PUT"),
                "patch" => Some("PATCH"),
                "delete" => Some("DELETE"),
                _ => None,
            }
        })
}

/// A route igéje (`PUT|PATCH`, `ANY`) elfogadja-e a küldés igéjét.
fn has_verb(route_verb: &str, verb: &str) -> bool {
    route_verb == "ANY" || route_verb.split('|').any(|v| v == verb)
}

impl Laravel {
    /// A ténylegesen betöltött route-fájlok: a belépési pontok (`bootstrap/app.php` `withRouting(web: …, api: …)`,
    /// vagy bárhol ott / az `app/Providers` alatt `base_path('routes/x.php')`), és amit ezek `require`-ral
    /// (`require __DIR__.'/auth.php'`, `base_path('routes/x.php')`) tranzitívan behúznak. `None`: nincs felismerhető
    /// belépési pont (régi / szokatlan projekt) — akkor minden `routes/` fájl számít.
    fn loaded_route_files(
        &self,
        route_files: &[(String, String, &FileGraph)],
        files: &dyn ProjectFiles,
    ) -> Option<std::collections::BTreeSet<String>> {
        // `__DIR__.'/../routes/web.php'`, `base_path('routes/admin.php')`: a `routes/` utáni rész
        static ENTRY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"routes/([\w/.-]+\.php)").expect("valid regex")
        });
        // 1: a beemelő fájl mappájához relatív (`require __DIR__.'/auth.php'`); 2: `base_path('routes/x.php')`
        static REQUIRE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(
                r#"(?:(?:require|include)(?:_once)?\s*\(?|group\(\s*)\s*__DIR__\s*\.\s*['"]/([\w/.-]+\.php)|base_path\(\s*['"]routes/([\w/.-]+\.php)"#,
            )
            .expect("valid regex")
        });
        let mut sources: Vec<String> = Vec::new();
        if let Some(text) = files.read(&self.root.join("bootstrap/app.php")) {
            sources.push(text);
        }
        for path in files.files_under(&self.root.join("app/Providers")) {
            if let Some(text) = files.read(&path) {
                sources.push(text);
            }
        }
        let mut loaded: std::collections::BTreeSet<String> = sources
            .iter()
            .flat_map(|text| {
                ENTRY
                    .captures_iter(text)
                    .map(|caps| format!("{ROUTES_DIR}{}", &caps[1]))
            })
            .collect();
        loaded.extend(dynamic_route_files(&sources, route_files));
        if loaded.is_empty() {
            return None;
        }
        // tranzitív `require`: amíg nő a halmaz
        loop {
            let before = loaded.len();
            for (rel, text, _) in route_files {
                if !loaded.contains(rel) {
                    continue;
                }
                let dir = rel.rsplit_once('/').map_or("", |(dir, _)| dir);
                let clean = routes::strip_comments(text);
                let found: Vec<String> = REQUIRE
                    .captures_iter(&clean)
                    .filter_map(|caps| match (caps.get(1), caps.get(2)) {
                        (Some(relative), _) => Some(format!("{dir}/{}", relative.as_str())),
                        (None, Some(rooted)) => Some(format!("{ROUTES_DIR}{}", rooted.as_str())),
                        (None, None) => None,
                    })
                    .collect();
                loaded.extend(found);
            }
            if loaded.len() == before {
                break;
            }
        }
        Some(loaded)
    }

    /// A belépési pontok (`bootstrap/app.php`, `app/Providers/*`) csoportjai, amelyek egy route-fájlt töltenek be
    /// (`Route::prefix('admin')->name('admin.')->group(base_path('routes/admin.php'))`, a `then:` closure-ben is).
    fn entry_includes(&self, files: &dyn ProjectFiles) -> Vec<routes::Include> {
        let imports = crate::model::Imports::default();
        let mut paths = vec![self.root.join("bootstrap/app.php")];
        paths.extend(files.files_under(&self.root.join("app/Providers")));
        let top = routes::Ctx::default();
        paths
            .iter()
            .filter_map(|path| Some((self.relative_path(path)?, files.read(path)?)))
            .flat_map(|(rel, text)| routes::parse_file_in(&rel, &text, &imports, &top).1)
            .collect()
    }

    /// Az API-route-ok előtagja: a `bootstrap/app.php` `apiPrefix: 'x'`-e, különben a Laravel alapértéke, `api`.
    fn api_prefix(&self, files: &dyn ProjectFiles) -> String {
        static PREFIX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r#"apiPrefix\s*:\s*['"]/?([^'"]+?)/?['"]"#).expect("valid regex")
        });
        files
            .read(&self.root.join("bootstrap/app.php"))
            .and_then(|text| PREFIX.captures(&text).map(|caps| caps[1].to_owned()))
            .unwrap_or_else(|| "api".to_owned())
    }
}

/// A futásidőben összerakott route-fájl nevek (`base_path(sprintf('routes/%s.base.php', $type))`,
/// `"routes/{$type}.php"`): a kitöltetlen rész bármely fájlnév-darab.
fn dynamic_route_files(
    sources: &[String],
    route_files: &[(String, String, &FileGraph)],
) -> Vec<String> {
    static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"routes/((?:[\w.-]|%s|\{\$\w+\}|\$\w+)+\.php)").expect("valid regex")
    });
    static HOLE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"%s|\{\$\w+\}|\$\w+").expect("valid regex"));
    let mut out = Vec::new();
    for caps in sources.iter().flat_map(|text| PATTERN.captures_iter(text)) {
        let name = &caps[1];
        if !HOLE.is_match(name) {
            continue;
        }
        let parts: Vec<String> = HOLE.split(name).map(regex::escape).collect();
        let pattern = format!("^{ROUTES_DIR}{}$", parts.join(r"[\w.-]+"));
        let Ok(pattern) = regex::Regex::new(&pattern) else {
            continue;
        };
        out.extend(
            route_files
                .iter()
                .filter(|(rel, ..)| pattern.is_match(rel))
                .map(|(rel, ..)| rel.clone()),
        );
    }
    out
}

/// Hív-e a fájl `Route::` homlokzatot (route-regisztráló segéd lehet).
fn registers_routes(graph: &FileGraph) -> bool {
    graph.calls.iter().any(|call| {
        call.target.starts_with("Route::")
            || call.resolved.as_deref().is_some_and(|resolved| {
                resolved.starts_with("Illuminate\\Support\\Facades\\Route::")
            })
    })
}

/// Illeszkedik-e a név a dinamikus route-névmintára (`{$code}.{$name}` / `$a.x`: a változók `.+`-ként)?
pub(super) fn matches_dynamic(pattern: &str, name: &str) -> bool {
    static VAR: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\{\$[^}]*\}|\$\w+").expect("valid regex"));
    if !VAR.is_match(pattern) {
        return false;
    }
    let mut re = String::from("^");
    let mut last = 0;
    for found in VAR.find_iter(pattern) {
        re.push_str(&regex::escape(&pattern[last..found.start()]));
        re.push_str(".+");
        last = found.end();
    }
    re.push_str(&regex::escape(&pattern[last..]));
    re.push('$');
    regex::Regex::new(&re).is_ok_and(|re| re.is_match(name))
}

/// A route-fájl dinamikus nevű route-jainak sorai (`->name($name)`, `->name($prefix . 'x')`), kommentek nélkül.
fn dynamic_name_lines(text: &str) -> Vec<u32> {
    // `->name($n)`, `->name("{$code}.x")`, `->name('x.' . $n)`
    static DYNAMIC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"->\s*name\(\s*(?:\$|[A-Za-z_\\][\w\\:]*\s*\(|"[^")]*\$|'[^')]*'\s*\.\s*(?:\$|[A-Za-z_\\][\w\\:]*\s*\())"#)
            .expect("valid regex")
    });
    routes::strip_comments(text)
        .lines()
        .enumerate()
        .filter(|(_, line)| DYNAMIC.is_match(line))
        .filter_map(|(index, _)| u32::try_from(index + 1).ok())
        .collect()
}

/// Van-e a fájlban `redirect()->route('név'` (több soron át is): a `->route(..)` metódushívás csak így
/// route-hivatkozás.
fn redirects_to(text: &str, name: &str) -> bool {
    regex::Regex::new(&format!(
        r#"redirect\(\s*\)\s*->\s*route\(\s*['"]{}['"]"#,
        regex::escape(name)
    ))
    .is_ok_and(|re| re.is_match(text))
}

/// Őrzi-e a fájlban `Route::has('név')` a hivatkozást (futáskor ellenőrzött, nem hiba).
fn guarded(text: &str, name: &str) -> bool {
    regex::Regex::new(&format!(
        r#"Route::has\(\s*['"]{}['"]"#,
        regex::escape(name)
    ))
    .is_ok_and(|re| re.is_match(text))
}
