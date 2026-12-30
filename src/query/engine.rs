//! A query facade: projektútvonalakból elemzett vagy cache-elt gráfokat ad.

mod grep_compact;
mod grep_defs;
mod grep_depth;
mod grep_flat;
mod grep_group;
mod grep_text;
mod issues;
mod json_keys;
mod layer;
mod loader;

use super::filter::{FilterChain, pattern_regex, receiver_target};
use super::hint::{self, Catalog};
use super::selector::SelectorSet;
use crate::analysis::Analyzer;
use crate::error::{CallgraphError, Result};
use crate::index::{TypeHierarchy, ViaMatcher};
use crate::io::FileWalker;
use crate::model::{Call, FileGraph, Method};
use crate::tf;
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// A `query` egy sora a `QueryResult` előtt: a fájl gráfja (a projekt-gráfból kölcsönvéve vagy saját példány) és a
/// kiválasztott metódusok.
type QueryRow<'g> = (Cow<'g, FileGraph>, Option<Vec<String>>);

pub struct QueryResult {
    pub graph: FileGraph,
    pub methods: Option<Vec<String>>,
    /// A `--grep` találatai közül azok, amelyek a mintára nem, csak rokon típuson (interfész, trait, szülő)
    /// át illeszkedtek.
    pub via: Vec<ViaCall>,
    /// A fájl jegyzetei (PILOT, `crate::notes`): csak az outline / `--body` előtt töltődik; üres = nincs kiírás.
    pub notes: Vec<crate::notes::Note>,
    /// A projekt csomagjai (`crate::packages::annotate`): csak az outline és a json előtt töltődik, és csak ha a
    /// projektnek van manifestje; `None` = a hívások nem kapnak csomagot (a kimenet a régi).
    pub(crate) packages: Option<std::sync::Arc<crate::packages::Packages>>,
    /// A framework-kötések (`crate::packages::annotate_frameworks`): csak Inertia-projektben, az outline, a json és
    /// az `inertia` nézet előtt; `None` = a kimenet a régi.
    pub(crate) inertia: Option<std::sync::Arc<crate::packages::Inertia>>,
    /// A Laravel route-tábla (`crate::packages::annotate_frameworks`): csak Laravel-projektben, és csak ha a kimenet
    /// kéri (JS `route('név')` hívás, controller-fájl, `ziggy` nézet); `None` = a kimenet a régi.
    pub(crate) laravel: Option<std::sync::Arc<crate::packages::Laravel>>,
    /// A fájltípusok közti kapcsolatok (`crate::packages::crossref`: i18n-kulcsok ↔ `$t()`, CSS-osztály ↔ sablon):
    /// csak az `i18n` / `classes` nézet és az outline (nyelvfájl, `$t()` hívás, stíluslap) előtt töltődik; `None` =
    /// a kimenet a régi.
    pub(crate) crossref: Option<std::sync::Arc<crate::packages::CrossRef>>,
    /// TS / JS route tables (`crate::packages::webroutes`): vue-router, Hono / Express route tables and the client
    /// URLs calling them; only the `routes` / `ziggy` view loads it, `None` = nothing found.
    pub(crate) web_routes: Option<std::sync::Arc<crate::packages::WebRoutes>>,
    /// The Vue component contract (`crate::packages::vuecontract`): only the `props` view loads it.
    pub(crate) vue_contract: Option<std::sync::Arc<crate::packages::VueContract>>,
    /// The Livewire components (`crate::packages::livewire`): only the `livewire` view and the outline of a component
    /// class / template load it.
    pub(crate) livewire: Option<std::sync::Arc<crate::packages::Livewire>>,
    /// The Filament resources, pages, widgets and panels (`crate::packages::filament`): only the `filament` view loads it.
    pub(crate) filament: Option<std::sync::Arc<crate::packages::Filament>>,
    /// Az outline a szabványkönyvtári / beépített hívásokat (`native_*` kategóriák) is kiírja-e. Alapból nem (a
    /// fájl végén egy `(+N std calls, --full)` sor jelzi, mennyi maradt el); a `--full` (`QueryEngine::
    /// with_std_calls`), a `--grep` és a `--category` szűrő sorain igen. A gépi formátumokat nem érinti.
    pub std_calls: bool,
}

/// Egy rokon típuson át illesztett hívás: sor + cél (a `resolved` / `target`), és a hívás típusának rövid neve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViaCall {
    pub line: u32,
    pub target: String,
    pub via: String,
}

impl QueryResult {
    pub fn new(graph: FileGraph, methods: Option<Vec<String>>) -> Self {
        Self {
            graph,
            methods,
            via: Vec::new(),
            notes: Vec::new(),
            packages: None,
            inertia: None,
            laravel: None,
            crossref: None,
            web_routes: None,
            vue_contract: None,
            livewire: None,
            filament: None,
            std_calls: false,
        }
    }

    /// Inertia render-hívásnál (string-literál page-névvel) a page-fájl; kötések nélkül mindig `None`.
    pub(crate) fn inertia_page(&self, call: &Call) -> Option<crate::packages::PageLink> {
        self.inertia.as_ref()?.link(call)
    }

    /// Ziggy `route('név')` hívásnál a link az outline-hoz (` → POST /register · X@store`, hiányzó névnél
    /// ` ⚠ no route`); kötések nélkül mindig `None`.
    pub(crate) fn route_link(&self, call: &Call, lang: crate::i18n::Lang) -> Option<String> {
        self.laravel
            .as_ref()?
            .link_text(call, &self.graph.calls, self.inertia.as_deref(), lang)
    }

    /// Az outline fejléc-sora a fájlhoz (nyelvfájl: `i18n: missing in en: 3 · unused: 2`, stíluslap: `classes: unused
    /// .a, .b`); kapcsolatok nélkül vagy ha nincs mit mondani, `None`.
    pub(crate) fn crossref_header(&self, lang: crate::i18n::Lang) -> Option<String> {
        self.crossref.as_ref()?.header(&self.graph.file, lang)
    }

    /// The Livewire header lines of the outline (a component class: its template and uses; a template: its class,
    /// the actions it calls, the findings); none without the facts.
    pub(crate) fn livewire_header(&self, lang: crate::i18n::Lang) -> Vec<String> {
        self.livewire
            .as_ref()
            .map(|livewire| livewire.header(&self.graph.file, lang))
            .unwrap_or_default()
    }

    /// `$t('a.b')` hívásnál a figyelmeztetés az outline-hoz (` ⚠ missing in hu.json` / ` ⚠ no key`); kapcsolatok
    /// nélkül mindig `None`.
    pub(crate) fn i18n_link(&self, call: &Call, lang: crate::i18n::Lang) -> Option<String> {
        self.crossref.as_ref()?.i18n_link(call, lang)
    }

    /// A hívás csomagja (a hívás nyers minősítőjéből, a fájlhoz legközelebbi manifest szerint), ha a sorhoz
    /// csomagtérkép tartozik és a cél egy csomagé.
    pub(crate) fn package_of(&self, call: &Call) -> Option<crate::packages::Attribution> {
        self.packages
            .as_ref()?
            .package_of_call(Path::new(&self.graph.file), call)
    }

    /// Ha a hívás rokon típuson át illeszkedett a mintára: a típus rövid neve (`via Resolver`).
    pub fn via_of(&self, call: &Call) -> Option<&str> {
        // ugyanaz a cél, mint a `via` gyűjtésénél (a `$this->m()` a hívó típusán)
        let target = receiver_target(&self.graph, call)
            .unwrap_or_else(|| call.resolved.as_deref().unwrap_or(&call.target).to_owned());
        self.via
            .iter()
            .find(|v| v.line == call.line && v.target == target)
            .map(|v| v.via.as_str())
    }
}
pub struct QueryEngine {
    root: PathBuf,
    label: String,
    analyzer: Analyzer,
    /// A gráfok a perzisztens projekt-gráfból jönnek (`use_project_graph`), nem fájlonként a cache-ből.
    graph: bool,
    /// A sorok a szűkített tényekből (`facts.bin`) jönnek a teljes rekordok helyett (`use_slim_rows`).
    slim: bool,
    /// A réteg-kapcsolók (`with_layers`: `--layer`, `--layers`, `--by-layer`); `None` = nincs (alapértelmezés).
    layers: Option<crate::profile::LayerScope>,
    /// `--compact`: the depth view as a file-grouped list without call-site code (`with_compact`).
    compact: bool,
    /// `--full`: az outline a szabványkönyvtári / beépített hívásokat is kiírja (`with_std_calls`).
    std_calls: bool,
    /// A lekérdezés során beolvasott, szintaktikai hibás fájlok (gyökérhez relatív út, az első hiba sora), a
    /// beolvasás sorrendjében — a szűrés (`--grep`) előtt gyűjtve, a kimenet záró `⚠` sorához (`parse_issues`).
    parse_issues: std::sync::Mutex<Vec<(String, u32)>>,
    /// Warning lines (`⚠ …`) of a partly satisfied method selection: some requested methods are missing, others found.
    warnings: std::sync::Mutex<Vec<String>>,
    /// A `--grep` nulla találatánál: a lekérdezett hatókör nevei (definíciók, hívás-célok) a „erre gondoltál”
    /// javaslathoz; találatnál üres marad (`query_filtered` tölti, `grep_text` veszi ki).
    scope_catalog: std::sync::Mutex<Option<Catalog>>,
    /// A `--grep` találatok céljainak definíció-sorai (`def fájl:sor név(…)`, `grep_defs`): a `query_filtered` tölti a
    /// szűrés előtti hatókörből, a `grep_text` veszi ki a kompakt (találatonként egysoros) alakhoz.
    grep_defs: std::sync::Mutex<Vec<String>>,
}

impl QueryEngine {
    pub fn new(project: Option<&Path>, label: Option<String>) -> Self {
        let requested = project
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let root = requested.canonicalize().unwrap_or(requested);
        let label = label.unwrap_or_else(|| {
            project
                .and_then(|p| p.to_str())
                .unwrap_or_else(|| {
                    root.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("project")
                })
                .to_owned()
        });
        Self {
            root,
            label,
            analyzer: Analyzer::with_defaults(),
            graph: false,
            slim: false,
            layers: None,
            compact: false,
            std_calls: false,
            parse_issues: std::sync::Mutex::new(Vec::new()),
            warnings: std::sync::Mutex::new(Vec::new()),
            scope_catalog: std::sync::Mutex::new(None),
            grep_defs: std::sync::Mutex::new(Vec::new()),
        }
    }
    /// A sorok a projekt-gráf szűkített tényeiből jöjjenek (`facts.bin`: egyetlen fájl a teljes hatókörre) — a
    /// `--grep` / `--depth` / `--strings` / `--const` csak ezek mezőit olvassa (`FileFacts::slim`); az egyfájlos
    /// nézetek (outline, `--body` …) a teljes rekordot kapják.
    /// `--compact`: the `--grep --depth N` output as a token-cheap, file-grouped list (default off).
    pub fn with_compact(mut self, on: bool) -> Self {
        self.compact = on;
        self
    }
    /// `--full`: a sorok outline-ja a szabványkönyvtári / beépített hívásokat (`native_*`) is kiírja (alapból a
    /// fájl végén egy `(+N std calls, --full)` sor áll helyettük).
    pub fn with_std_calls(mut self, on: bool) -> Self {
        self.std_calls = on;
        self
    }
    pub fn use_slim_rows(mut self, on: bool) -> Self {
        self.slim = on;
        self
    }
    /// A lekérdezés a projekt-gráfból olvasson: a változatlan fájlok gráfja a tárolóból jön (forrás-elemzés
    /// nélkül), a hívó-index a teljes projektre kész. `CALLGRAPH_NO_GRAPH=1` kikapcsolja (gráf nélküli út: minden
    /// fájl elemezve; a kimenet azonos — a tesztek ezzel vetik össze a kettőt).
    pub fn use_project_graph(mut self, on: bool) -> Self {
        self.graph = on && std::env::var_os("CALLGRAPH_NO_GRAPH").is_none();
        self
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    /// A (kanonikus) projekt-gyökér.
    pub fn root(&self) -> &Path {
        &self.root
    }
    /// A `--depth` 2. szinttől kezdve keresett hatókör: a teljes projektgyökér (`--project`, különben a munkamappa).
    /// A hívók hívói bárhol lehetnek a projektben, nem csak a lekérdezett mappában (pl. `app/Services` → `routes/`).
    pub fn depth_scope(&self) -> Vec<PathBuf> {
        vec![self.root.clone()]
    }
    pub fn query(&self, selectors: &SelectorSet) -> Result<Vec<QueryResult>> {
        self.with_rows(selectors, |rows| {
            Ok(rows
                .into_iter()
                .map(|(graph, methods)| {
                    let mut row = QueryResult::new(graph.into_owned(), methods);
                    row.std_calls = self.std_calls;
                    row
                })
                .collect())
        })
    }
    /// A `query` sorai kölcsönvéve: a projekt-gráfból jövő fájl gráfja nem másolódik (a tároló zárja a `visit`
    /// végéig él), saját példány csak abból lesz, amit a lekérdezés módosít (JSON kulcs-szakasz) vagy most elemzett.
    fn with_rows<R>(
        &self,
        selectors: &SelectorSet,
        visit: impl FnOnce(Vec<QueryRow<'_>>) -> Result<R>,
    ) -> Result<R> {
        let files = self.files(selectors)?;
        // a projekt-gráfból: a kiválasztott fájlok bélyege ellenőrizve (csak a változottak elemződnek), utána a
        // szűkített tényeik (`facts.bin`) vagy a teljes rekordjaik (`graph.pack`), egyetlen fájl-olvasással
        let shared = self.project_graph();
        let mut project = shared.as_ref().map(crate::graph::lock);
        if let Some(graph) = project.as_deref_mut() {
            let paths: Vec<PathBuf> = files.iter().map(|(file, _)| self.root.join(file)).collect();
            // hiányzó fájlnál a régi úton jön a „nem található” hiba
            if paths.iter().all(|path| path.is_file()) {
                graph.refresh(&paths, false, &self.analyzer)?;
                if self.slim {
                    graph.load_facts(&paths, &self.analyzer)?;
                } else {
                    graph.load_full(&paths, &self.analyzer)?;
                }
                let _ = graph.save();
            }
        }
        let project = project.as_deref();
        let mut out = Vec::new();
        for (file, methods) in files {
            let abs = self.root.join(&file);
            if !abs.is_file() {
                return Err(self.not_found(&abs));
            }
            let stored = project.and_then(|graph| {
                let key = abs.to_string_lossy();
                if self.slim {
                    graph.slim_graph(&key)
                } else {
                    graph.graph(&key)
                }
            });
            let mut graph = match stored {
                Some(graph) => Cow::Borrowed(graph),
                None => Cow::Owned(self.analyze(&abs)?),
            };
            // JSON: a kért kulcs-út (`package.json::scripts`) szakasz lesz, a forrás-soraival (a tárolt gráf nem
            // változik: itt lesz belőle saját példány)
            if let Some(names) = &methods {
                json_keys::add_key_sections(&abs, graph.to_mut(), names);
            }
            self.note_parse_issue(&abs, &graph);
            // Twig `parent()` / `block()`: a blokkot ténylegesen definiáló sablonra (a szülő-lánc olvasásával)
            if graph.file.ends_with(".twig") {
                crate::lang::twig::settle(graph.to_mut(), &abs);
            }
            if graph.binary {
                if selectors
                    .items
                    .iter()
                    .any(|input| self.root.join(&input.file) == abs)
                {
                    return Err(crate::lang::filetype::skipped_content_error(&abs));
                }
                continue;
            }
            // `Osztály.metódus` / `Osztály::metódus` → a metódus neve, ha az adott tárolóban van ilyen; a fájl más
            // tárolóinak azonos nevű metódusai ilyenkor kimaradnak a sorból (a gráf saját példányából)
            let methods = methods.map(|names| qualified_selection(&mut graph, &names));
            // `__top__` / `__module__`, ha nincs ilyen nevű metódus: a fájl top-level kódja pszeudo-metódusként
            // (procedurális PHP-nél a PHP-tagek közti HTML is); a `--body` a sávjait írja ki
            if let Some(names) = &methods {
                add_top_level(&mut graph, &abs, names);
            }
            // egy struct / enum / impl / osztály neve metódus helyett: a konténer(ek) sortartománya pszeudo-metódusként
            if let Some(names) = &methods {
                add_containers(&mut graph, &abs, names);
            }
            let methods = methods.map(|names| {
                // névegyezés: egy név több metódusra is illeszkedhet (Rust: több impl, PHP/Swift: túlterhelés),
                // ezért a hiányt név szerint nézzük, nem darabszámra
                // pontos név; ha nincs ilyen, a pont nélküli név az objektum-literál metódusára is illeszkedik
                // (`store.ts::updateSongs` → `playableStore.updateSongs`)
                let exact = |n: &String| graph.methods.iter().any(|m| &m.name == n);
                let matches = |n: &String, name: &str| {
                    name == n || (!exact(n) && !n.contains('.') && name.rsplit_once('.').is_some_and(|(_, last)| last == n))
                };
                let found = graph.methods.iter().filter(|m| names.iter().any(|n| matches(n, &m.name))).map(|m| m.name.clone()).collect::<Vec<_>>();
                let missing_all: Vec<&String> = names.iter().filter(|n| !found.iter().any(|f| matches(n, f))).collect();
                // part of the selection found: the bodies are printed and the missing names become one warning line
                if !found.is_empty() && !missing_all.is_empty() {
                    let mut seen = std::collections::BTreeSet::new();
                    let real: Vec<&str> = graph.methods.iter().map(|m| m.name.as_str()).filter(|name| seen.insert(*name)).collect();
                    let mut suggestions: Vec<String> = Vec::new();
                    for missing in &missing_all {
                        let pairs = real.iter().flat_map(|name| {
                            let last = name.rsplit_once('.').map_or(*name, |(_, last)| last);
                            [(*name, *name), (last, *name)]
                        });
                        for s in hint::closest(missing, pairs, hint::MAX_SUGGESTIONS) {
                            // a name the caller already got the body of is no suggestion
                            if !suggestions.contains(&s) && !found.contains(&s) {
                                suggestions.push(s);
                            }
                        }
                    }
                    suggestions.truncate(hint::MAX_SUGGESTIONS);
                    let list = missing_all.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ");
                    let did = if suggestions.is_empty() {
                        String::new()
                    } else {
                        tf!(
                            " — did you mean: {}",
                            " — esetleg erre gondoltál: {}",
                            suggestions.join(", ")
                        )
                    };
                    let line = tf!(
                        "⚠ no such method: {} (in {}){}",
                        "⚠ nincs ilyen metódus: {} (itt: {}){}",
                        list,
                        file.display(),
                        did
                    );
                    self.warnings.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
                    return Ok(found);
                }
                if let Some(missing) = missing_all.first().copied() {
                    let message = tf!(
                        "No such method: {}::{} (see --format outline for the file's full list)",
                        "Nincs ilyen metódus: {}::{} (lásd: --format outline a fájl teljes listájához)",
                        abs.display(),
                        missing
                    );
                    // hibás fájlnál a hiány a parser feladásából is jöhet: ne tűnjön biztos „nincs ilyen”-nek
                    let hint = graph.parse_errors.first().map(|error| tf!(
                        " — note: the file has a syntax error at L{} and may be only partly mapped; read the file directly",
                        " — megjegyzés: a fájlban szintaktikai hiba van itt: L{}, a térkép hiányos lehet; olvasd közvetlenül a fájlt",
                        error.line
                    )).unwrap_or_default();
                    // a fájl valódi metódusnevei közül a hasonlók (elgépelés, kis-/nagybetű, előtag)
                    let mut seen = std::collections::BTreeSet::new();
                    let real: Vec<&str> = graph
                        .methods
                        .iter()
                        .map(|m| m.name.as_str())
                        .filter(|name| seen.insert(*name))
                        .collect();
                    // a `Típus.metódus` (objektum-literál) nevek pontos része is számít: `(utolsó tag, teljes név)`
                    let pairs = real.iter().flat_map(|name| {
                        let last = name.rsplit_once('.').map_or(*name, |(_, last)| last);
                        [(*name, *name), (last, *name)]
                    });
                    let found = hint::closest(missing, pairs, hint::MAX_SUGGESTIONS);
                    let suggestion = match hint::did_you_mean(crate::i18n::lang(), &found) {
                        line if line.is_empty() => line,
                        line => format!("\n{line}"),
                    };
                    return Err(CallgraphError::Usage(format!("{message}{hint}{suggestion}")));
                }
                Ok(found)
            }).transpose()?;
            out.push((graph, methods));
        }
        visit(out)
    }
    pub fn query_filtered(
        &self,
        selectors: &SelectorSet,
        pattern: Option<&str>,
        categories: Option<&[String]>,
    ) -> Result<Vec<QueryResult>> {
        if pattern.is_none() && categories.is_none() {
            return self.query(selectors);
        }
        // szűrésnél a sorok csak olvasva kellenek (a szűrő új gráfot épít): a tárolt gráfok másolás nélkül
        self.with_rows(selectors, |rows| {
            self.filter_rows(&rows, pattern, categories)
        })
    }
    fn filter_rows(
        &self,
        rows: &[QueryRow<'_>],
        pattern: Option<&str>,
        categories: Option<&[String]>,
    ) -> Result<Vec<QueryResult>> {
        let invalid =
            |e: regex::Error| super::filter::invalid_pattern(&e, pattern.unwrap_or_default());
        // Interfészen át: a hatókör típus-hierarchiájából (a mintára nem illeszkedő, de rokon típuson át hívott metódus).
        let via = match pattern {
            // csak `Típus::metódus` alakú mintára van értelme (lásd `ViaMatcher::new`)
            Some(pattern) if pattern.contains("::") => {
                let regex = pattern_regex(pattern).map_err(invalid)?;
                let hierarchy = TypeHierarchy::from_graphs(rows.iter().map(|row| &*row.0));
                ViaMatcher::new(&hierarchy, pattern, &regex).map(|via| (regex, via))
            }
            _ => None,
        };
        // a `Típus::név` minta nevű definíciók alakja a hatókörben: a `?::név` (feloldatlan fogadójú) hívás csak
        // akkor találat, ha az alakja szerint hívhatja őket (`x.név()` nem hív szabad függvényt)
        let shapes = pattern.and_then(crate::index::pattern_name).map(|name| {
            crate::index::DefShapes::from_graphs(
                rows.iter().map(|row| (row.0.file.as_str(), &*row.0)),
                Some(name),
            )
        });
        let chain = FilterChain::with_shapes(
            pattern,
            categories,
            via.as_ref().map(|(_, v)| v.clone()),
            shapes,
        )
        .map_err(invalid)?;
        let mut kept_rows = Vec::new();
        for (row, _) in rows {
            let Some(graph) = chain.apply(row) else {
                continue;
            };
            // a `query` sorain a jegyzetek és a csomag-kötések még üresek (`QueryResult::new`): nincs mit átvenni
            let mut kept = QueryResult::new(graph, None);
            // szűrt nézet (`--grep` / `--category`): a találat maga is lehet beépített hívás, semmi sem marad el
            kept.std_calls = true;
            if let Some((regex, matcher)) = &via {
                kept.via = kept
                    .graph
                    .calls
                    .iter()
                    .filter_map(|call| {
                        // a saját példányon át hívott (`$this->m()`) a hívó típusán: `Ns\Osztály::m`
                        let target = receiver_target(&kept.graph, call).unwrap_or_else(|| {
                            call.resolved.as_deref().unwrap_or(&call.target).to_owned()
                        });
                        if regex.is_match(&target) {
                            return None;
                        }
                        let via = matcher.via(&target)?.to_owned();
                        Some(ViaCall {
                            line: call.line,
                            target,
                            via,
                        })
                    })
                    .collect();
            }
            kept_rows.push(kept);
        }
        // a találatok céljainak definíciói a hatókörből (a kompakt `--grep` alak `def` sorai)
        if pattern.is_some() && !kept_rows.is_empty() {
            let scope: Vec<&FileGraph> = rows.iter().map(|row| &*row.0).collect();
            *self.grep_defs.lock().unwrap_or_else(|e| e.into_inner()) =
                grep_defs::lines(&scope, &kept_rows);
        }
        // nulla találat: a hatókör nevei a „erre gondoltál” javaslathoz (a szűrés előtti gráfokból)
        if kept_rows.is_empty() && pattern.is_some() {
            let catalog = Catalog::from_graphs(rows.iter().map(|row| &*row.0));
            *self.scope_catalog.lock().unwrap_or_else(|e| e.into_inner()) = Some(catalog);
        }
        Ok(kept_rows)
    }

    /// A `query_filtered` által nulla találatnál eltett névlista (egyszer vehető ki).
    pub(super) fn take_scope_catalog(&self) -> Catalog {
        self.scope_catalog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_default()
    }

    /// A `query_filtered` által eltett definíció-sorok (egyszer vehetők ki).
    pub(super) fn take_grep_defs(&self) -> Vec<String> {
        std::mem::take(&mut *self.grep_defs.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// A szöveges kimenet útvonalai a projekt-gyökérhez relatívan: ha az abszolút gyökér legalább kétszer
    /// szerepelne, egyszer, az első sorban (`root: /abs/projekt`) áll, utána minden út relatív. Egyetlen
    /// előfordulásnál nincs `root:` sor, csak az út lesz relatív. A gépi formátumokra (json, mermaid…) nem kell.
    pub fn relativize(&self, text: &str) -> String {
        let root = self.root.to_string_lossy();
        let root = root.trim_end_matches(std::path::MAIN_SEPARATOR);
        if root.is_empty() {
            return text.to_owned();
        }
        let prefix = format!("{root}{}", std::path::MAIN_SEPARATOR);
        // Windowson a canonicalize `\\?\C:\…` alakot ad: a kiírt útból ezt elhagyjuk (az illesztés a teljes alakkal megy)
        let shown = strip_verbatim(root);
        // egyetlen előfordulásnál nincs `root:` sor, de az út akkor is relatív (a következő hívásba másolható)
        if text.matches(&prefix).count() < 2 {
            return text.replace(&prefix, "");
        }
        let branch = super::branch::root_suffix(&self.root);
        let mut out = tf!("root: {shown}{branch}\n", "gyökér: {shown}{branch}\n");
        out.push_str(&text.replace(&prefix, ""));
        out
    }
    fn files(&self, selectors: &SelectorSet) -> Result<Vec<(PathBuf, Option<Vec<String>>)>> {
        let mut result: Vec<(PathBuf, Option<Vec<String>>)> = Vec::new();
        let walker = FileWalker::for_registry(self.analyzer.registry());
        for input in &selectors.items {
            let abs = self.root.join(&input.file);
            if abs.is_file() && walker.excluded_by_ignore_file(&abs) {
                return Err(CallgraphError::Excluded(abs));
            }
        }
        if selectors.selected {
            for s in &selectors.items {
                let rel = s.file.clone();
                let entry = result.iter_mut().find(|entry| entry.0 == rel);
                if let Some((_, ms)) = entry {
                    ms.get_or_insert_with(Vec::new).extend(s.method.clone());
                } else {
                    result.push((rel, Some(vec![s.method.clone().unwrap()])));
                }
            }
        } else {
            for input in &selectors.items {
                let abs = self.root.join(&input.file);
                if abs.is_file() {
                    result.push((input.file.clone(), None));
                } else if abs.is_dir() {
                    let mut warn = |_| {};
                    let files = walker.collect(std::slice::from_ref(&abs), &mut warn);
                    for f in self.legacy_order(files) {
                        let rel = f.strip_prefix(&self.root).unwrap_or(&f).to_path_buf();
                        // `--layer`: csak a kért rétegek fájljai (szűrő nélkül mind)
                        if self.keeps_layer(&rel) {
                            result.push((rel, None));
                        }
                    }
                } else {
                    return Err(self.not_found(&abs));
                }
            }
        }
        Ok(result)
    }
    /// A „nincs ilyen fájl/mappa” hiba (a `Not found: ` / `Nem található: ` előtagot a CLI hibaosztályozója figyeli);
    /// a második sor a hasonló útvonalakat javasolja (a projekt kódfájljaiból és mappáiból).
    fn not_found(&self, abs: &Path) -> CallgraphError {
        let (path, label) = (abs.display(), &self.label);
        let mut message = tf!(
            "Not found: {path} (relative to the --project {label} root)",
            "Nem található: {path} (--project {label} gyökeréhez képest)"
        );
        let line = hint::did_you_mean(crate::i18n::lang(), &self.similar_paths(abs));
        if !line.is_empty() {
            message.push('\n');
            message.push_str(&line);
        }
        CallgraphError::Usage(message)
    }

    /// A hiányzó útvonalhoz hasonló, létező útvonalak (gyökérhez relatívan, `/`-jellel): a hatókör kódfájljai és
    /// azok mappái. Csak a hibaágon fut, ezért nem gyorsítótárazott bejárás.
    fn similar_paths(&self, abs: &Path) -> Vec<String> {
        let relative = |path: &Path| {
            path.strip_prefix(&self.root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/")
        };
        let mut known = std::collections::BTreeSet::new();
        for file in self.walk(std::slice::from_ref(&self.root)) {
            let file = relative(&file);
            let mut dir = file.as_str();
            while let Some((parent, _)) = dir.rsplit_once('/') {
                known.insert(parent.to_owned());
                dir = parent;
            }
            known.insert(file);
        }
        let known: Vec<String> = known.into_iter().collect();
        hint::similar_paths(&relative(abs), &known)
    }
}

/// `\\?\C:\x` → `C:\x` (a Windows-féle „verbatim” előtag a meghajtós utaknál; UNC- és más utak változatlanok).
pub(crate) fn strip_verbatim(path: &str) -> &str {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => path,
    }
}

/// A kért `__top__` / `__module__` pszeudo-név, ha a fájlban nincs ilyen nevű (valódi) metódus: a top-level kód
/// pszeudo-metódusa kerül a gráf saját példányába (üres top-level kódnál nem, így marad a „nincs ilyen metódus”).
fn add_top_level(graph: &mut Cow<'_, FileGraph>, abs: &Path, names: &[String]) {
    use crate::query::format::top_level;
    let mut source: Option<Vec<String>> = None;
    for name in names.iter().filter(|n| top_level::is_pseudo_name(n)) {
        if graph.methods.iter().any(|m| &m.name == name) {
            continue;
        }
        let lines = source.get_or_insert_with(|| {
            crate::io::read_source_lossy(abs)
                .map(|text| text.lines().map(str::to_owned).collect())
                .unwrap_or_default()
        });
        if let Some(method) = top_level::pseudo_method(graph, name, lines) {
            graph.to_mut().methods.push(method);
        }
    }
}

/// A kért név, ha a fájlban nincs ilyen nevű metódus, de van ilyen nevű konténer (struct, enum, trait, osztály, Rust
/// `impl`): minden ilyen konténer sortartománya egy pszeudo-metódus (a konténer fajtájával, `kind`), így a `--body`
/// és az outline úgy írja ki, mint egy metódust; több `impl`-blokkot külön tartományként.
fn add_containers(graph: &mut Cow<'_, FileGraph>, abs: &Path, names: &[String]) {
    for name in names {
        if graph.methods.iter().any(|m| &m.name == name) {
            continue;
        }
        let mut spans: Vec<Method> = graph
            .containers
            .iter()
            .filter(|c| &c.name == name && c.end_line >= c.line)
            .map(|c| pseudo_span(name, c.line, c.end_line, c.kind.clone()))
            .collect();
        // Rust `type X = …;`: típus-alias — a gráfban konstans (csak kezdősorral): a vége az első `;`-s sor
        if spans.is_empty() {
            let aliases: Vec<u32> = graph
                .constants
                .iter()
                .filter(|c| &c.name == name && c.kind == "type")
                .map(|c| c.line)
                .collect();
            if !aliases.is_empty()
                && let Ok(text) = std::fs::read_to_string(abs)
            {
                let lines: Vec<&str> = text.lines().collect();
                for line in aliases {
                    let from = line.saturating_sub(1) as usize;
                    let end = (from..lines.len().min(from + 40))
                        .find(|&at| lines[at].trim_end().ends_with(';'))
                        .map_or(line, |at| at as u32 + 1);
                    spans.push(pseudo_span(name, line, end, "type".to_owned()));
                }
            }
        }
        if !spans.is_empty() {
            graph.to_mut().methods.extend(spans);
        }
    }
}

/// Egy konténer / típus-alias sortartománya pszeudo-metódusként (`kind`: a fajtája).
fn pseudo_span(name: &str, line: u32, end_line: u32, kind: String) -> Method {
    Method {
        container: None,
        name: name.to_owned(),
        line,
        end_line: Some(end_line),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: Some(kind),
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

/// A `<fájl>::<választó>` nevei a kijelöléshez. Az `Osztály.metódus` / `Osztály::metódus` választó — ha ilyen teljes
/// nevű metódus nincs, de a `metódus` az `Osztály` tárolóban megvan — a sima metódusnévre szűkül, és a fájl más
/// tárolóinak azonos nevű metódusai (a hívásaikkal, elágazásaikkal, stringjeikkel együtt) kikerülnek a sorból: a
/// `groups.py::DynamicGroup.clean` csak a `DynamicGroup` `clean`-jét adja. Ha ugyanaz a név tároló nélkül is
/// szerepel a kijelölésben (`a.py::clean,A.clean`), nincs szűkítés. A gráfból csak szűkítéskor lesz saját példány.
fn qualified_selection(graph: &mut Cow<'_, FileGraph>, asked: &[String]) -> Vec<String> {
    // a closure-címek (`{closure@14}`, `Osztály::{closure@14}`) a csomópont teljes nevére
    let expanded = expand_closures(graph, asked);
    let names: &[String] = &expanded;
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    // (metódusnév, a kért tároló) párok
    let mut narrowed: Vec<(&str, &str)> = Vec::new();
    {
        let view: &FileGraph = graph;
        for name in names {
            match qualified_to_method(view, name) {
                Some((class, method)) => {
                    narrowed.push((method, class));
                    out.push(method.to_owned());
                }
                None => out.push(name.clone()),
            }
        }
    }
    // a tároló nélkül is kért név minden tárolóban marad
    narrowed.retain(|(method, _)| !names.iter().any(|name| name.as_str() == *method));
    if narrowed.is_empty() {
        return out;
    }
    // kívül esik-e a (tároló, metódus) a kijelölésen: a neve szűkített, de egyik kért tárolója sem ez
    let dropped = |container: Option<&str>, method: &str| -> bool {
        let mut named = false;
        for (name, class) in &narrowed {
            if method_is(method, name) {
                if container_is(container, class) {
                    return false;
                }
                named = true;
            }
        }
        named
    };
    let other = graph
        .methods
        .iter()
        .any(|m| dropped(m.container.as_deref(), &m.name));
    if !other {
        return out;
    }
    let own = graph.to_mut();
    own.methods
        .retain(|m| !dropped(m.container.as_deref(), &m.name));
    own.calls.retain(|c| {
        c.caller
            .as_deref()
            .is_none_or(|caller| !dropped(c.container.as_deref(), caller))
    });
    own.control_flow.retain(|c| {
        c.caller
            .as_deref()
            .is_none_or(|caller| !dropped(c.container.as_deref(), caller))
    });
    own.strings.retain(|s| {
        s.caller
            .as_deref()
            .is_none_or(|caller| !dropped(s.container.as_deref(), caller))
    });
    own.comments.retain(|c| {
        c.caller
            .as_deref()
            .is_none_or(|caller| !dropped(c.container.as_deref(), caller))
    });
    own.writes
        .retain(|w| !dropped(w.container.as_deref(), &w.caller));
    out
}

/// `{closure@14}` / `Osztály::{closure@14}` (a befoglaló nélküli rövid cím) → a teljes csomópont-név(ek)
/// (`register.{closure@14}`); a pontos névvel megtalálható és minden más név változatlan.
fn expand_closures(graph: &FileGraph, names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let exact = graph.methods.iter().any(|m| &m.name == name);
        if exact || !name.contains(crate::model::CLOSURE_MARK) {
            out.push(name.clone());
            continue;
        }
        let (class, short) = name
            .rsplit_once("::")
            .map_or((None, name.as_str()), |(class, short)| (Some(class), short));
        let tail = format!(".{short}");
        let hits: Vec<&str> = graph
            .methods
            .iter()
            .filter(|m| graph.closure_of(m.container.as_deref(), &m.name).is_some())
            .filter(|m| m.name == short || m.name.ends_with(&tail))
            .filter(|m| class.is_none_or(|class| container_is(m.container.as_deref(), class)))
            .map(|m| m.name.as_str())
            .collect();
        if hits.is_empty() {
            out.push(name.clone());
        }
        for hit in hits {
            if !out.iter().any(|seen| seen == hit) {
                out.push(hit.to_owned());
            }
        }
    }
    out
}

/// A metódus neve a kért név-e: pontosan, vagy az objektum-literál metódusának utolsó tagja (`store.update`).
fn method_is(name: &str, wanted: &str) -> bool {
    name == wanted
        || name
            .rsplit_once('.')
            .is_some_and(|(_, last)| last == wanted)
}

/// A tároló a kért osztály-e: a teljes neve, vagy a rövid (névtér / külső osztály nélküli) nevük egyezik.
fn container_is(container: Option<&str>, class: &str) -> bool {
    container.is_some_and(|c| c == class || last_segment(c) == last_segment(class))
}

/// Egy típusnév utolsó tagja (a névtér / a külső osztály nélkül): `App\Models\User` → `User`.
fn last_segment(name: &str) -> &str {
    name.rsplit(['.', ':', '\\']).next().unwrap_or(name)
}

/// `Osztály.metódus` / `Osztály::metódus` választó: ha nincs ilyen nevű metódus, de a `metódus` az `Osztály`
/// tárolóban megvan, az (osztály, metódus) pár; különben `None` (a név változatlan, a szokásos hibaág dönt).
fn qualified_to_method<'n>(graph: &FileGraph, name: &'n str) -> Option<(&'n str, &'n str)> {
    if graph.methods.iter().any(|m| m.name == name) {
        return None;
    }
    let (class, method) = name.rsplit_once("::").or_else(|| name.rsplit_once('.'))?;
    graph
        .methods
        .iter()
        .any(|m| method_is(&m.name, method) && container_is(m.container.as_deref(), class))
        .then_some((class, method))
}

#[cfg(test)]
mod verbatim_tests {
    #[test]
    fn strips_only_the_drive_verbatim_prefix() {
        assert_eq!(super::strip_verbatim(r"\\?\C:\Users\x"), r"C:\Users\x");
        assert_eq!(
            super::strip_verbatim(r"\\?\UNC\srv\share"),
            r"\\?\UNC\srv\share"
        );
        assert_eq!(super::strip_verbatim("/home/x"), "/home/x");
    }
}
