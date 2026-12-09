//! A projekt-szintű jelentések (`--format arch`, a mappa `--format hotspots`) közös belépője: a teljes projekt
//! hívásgráfja és fájl-gráfjai egy helyen, a projekthez viszonyított (`/`-es) útvonalakkal és a lekérdezett
//! mappa-szűrővel.
//!
//! Egyetlen gráf-zár alatt: a teljes frissítés (a mappa-lekérdezés csak a saját fájljait frissítette), a hívásgráf
//! (az oldalfájlból vagy építve) és a mentés. A gráfból számolt, drága részeredmények (`Derived`: PageRank, `arch`)
//! a gráf élettartamára megmaradnak — a hosszan futó MCP-szerver ismételt hívása nem számolja újra őket.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use super::centrality::Ranked;
use super::graph::CallGraph;
use crate::analysis::Analyzer;
use crate::locate::ProjectSource;
use crate::model::FileGraph;

/// Egy fájl: (az út a gráfban, a szűkített fájl-gráfja).
pub(crate) type Facts<'a> = (&'a str, &'a FileGraph);

/// Ennél több megjegyzett jelentésnél a tár kiürül (hatókörönként / kapcsolónként egy bejegyzés).
const MAX_REPORTS: usize = 32;

/// Egy hívásgráfból számolt, a gráf élettartamára megjegyzett eredmények (`ProjectGraph::derived`): a gráf cseréjekor
/// (bármely fájl változása) üresre cserélődik. Csak a gráf és a tények tiszta függvényei kerülhetnek ide — a kulcs
/// minden más bemenetet (hatókör, nyelv, kapcsolók, a `.callgraph-layers` tartalma) tartalmaz.
#[derive(Default)]
pub(crate) struct Derived {
    ranks: OnceLock<Vec<Ranked>>,
    reports: Mutex<HashMap<String, String>>,
}

impl Derived {
    /// A PageRank-sorrend: az első kérés számolja (`compute`), a többi a kész listát kapja.
    pub(crate) fn ranks(&self, compute: impl FnOnce() -> Vec<Ranked>) -> &[Ranked] {
        self.ranks.get_or_init(compute)
    }

    fn reports(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.reports.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Egy kész jelentés a kulcsa szerint; ha nincs, a `compute` adja (zár nélkül fut), és megjegyződik.
    pub(crate) fn report(&self, key: &str, compute: impl FnOnce() -> String) -> String {
        let known = self.reports().get(key).cloned();
        if let Some(text) = known {
            return text;
        }
        let text = compute();
        let mut reports = self.reports();
        if reports.len() >= MAX_REPORTS {
            reports.clear();
        }
        reports.insert(key.to_owned(), text.clone());
        text
    }
}

/// A projekt, amelyről a jelentés készül.
pub(crate) struct Project<'a> {
    pub graph: &'a CallGraph,
    pub facts: &'a [Facts<'a>],
    /// A `CallGraph::file` sorszámai szerint: a projekthez viszonyított, `/`-es út.
    pub rels: Vec<String>,
    /// A gráf megjegyzett részeredményei (csak a tárolt gráfnál; tesztben és tároló nélkül nincs).
    cache: Option<&'a Derived>,
    root: PathBuf,
    base: PathBuf,
}

impl<'a> Project<'a> {
    pub(crate) fn new(graph: &'a CallGraph, facts: &'a [Facts<'a>], root: &Path) -> Self {
        let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let rels = (0..graph.file_count() as u32)
            .map(|at| {
                let path = graph.file(at);
                relative(Path::new(path), root, &base).unwrap_or_else(|| slashed(Path::new(path)))
            })
            .collect();
        Self {
            graph,
            facts,
            rels,
            cache: None,
            root: root.to_path_buf(),
            base,
        }
    }

    /// A gráf megjegyzett részeredményeivel (a `ProjectGraph` tárolt gráfjához).
    pub(crate) fn with_cache(mut self, cache: &'a Derived) -> Self {
        self.cache = Some(cache);
        self
    }

    /// A megjegyzett részeredmények, ha a gráf tárolt.
    pub(crate) fn cache(&self) -> Option<&'a Derived> {
        self.cache
    }

    /// A projekt gyökere, ahogy a jelentés kérte.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Egy (a gráfban használt alakú) fájlút projekthez viszonyított, `/`-es alakja.
    pub(crate) fn rel(&self, path: &str) -> String {
        relative(Path::new(path), &self.root, &self.base)
            .unwrap_or_else(|| slashed(Path::new(path)))
    }

    /// A gráf fájlsorszámának projekthez viszonyított útja (ismeretlen: üres).
    pub(crate) fn file_rel(&self, index: u32) -> &str {
        self.rels.get(index as usize).map_or("", String::as_str)
    }

    /// `út:sor` egy hívási helyből.
    pub(crate) fn place(&self, site: (u32, u32)) -> String {
        format!("{}:{}", self.file_rel(site.0), site.1)
    }
}

/// A lekérdezett hatókör: projekthez viszonyított útvonal-előtagok (üres vagy `""` elem: az egész projekt).
#[derive(Debug, Clone, Default)]
pub(crate) struct Scope(Vec<String>);

impl Scope {
    /// A parancssori út-argumentumokból (a gyökérhez viszonyítva vagy abszolút; `\` és `/` egyaránt).
    pub(crate) fn from_paths(root: &Path, paths: &[PathBuf]) -> Self {
        let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let prefixes = paths
            .iter()
            .map(|path| {
                let text = if path.is_absolute() {
                    relative(path, root, &base).unwrap_or_else(|| slashed(path))
                } else {
                    slashed(path)
                };
                let text = text.trim_start_matches("./").trim_matches('/');
                // `.` = a projekt gyökere
                if text == "." {
                    String::new()
                } else {
                    text.to_owned()
                }
            })
            .collect();
        Self(prefixes)
    }

    /// A kiírt név: az előtagok vesszővel, az egész projekt `.`.
    pub(crate) fn label(&self) -> String {
        let named: Vec<&str> = self
            .0
            .iter()
            .map(String::as_str)
            .filter(|prefix| !prefix.is_empty())
            .collect();
        if named.is_empty() || named.len() < self.0.len() {
            ".".to_owned()
        } else {
            named.join(", ")
        }
    }

    /// Az egész projekt.
    pub(crate) fn all() -> Self {
        Self(Vec::new())
    }

    /// Benne van-e a (`/`-es, projekthez viszonyított) fájl.
    pub(crate) fn contains(&self, rel: &str) -> bool {
        self.0.is_empty()
            || self.0.iter().any(|prefix| {
                prefix.is_empty()
                    || rel
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    }
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// A projekthez viszonyított, `/`-es út (a gyökér vagy a kanonikus gyökér előtagját levágva). Windowson a `\`
/// elválasztós utak is `/`-esek lesznek (a `strip_prefix` a komponenseken dolgozik).
pub(crate) fn relative(path: &Path, root: &Path, base: &Path) -> Option<String> {
    let stripped = path
        .strip_prefix(root)
        .ok()
        .or_else(|| path.strip_prefix(base).ok())?;
    Some(slashed(stripped))
}

/// A tárolt hívásgráf (`calls.bin`) olvasásának indítása a háttérben, mielőtt a hívó a tényeket betölti: a kettő
/// így párhuzamosan fut. Tároló nélkül (`CALLGRAPH_NO_GRAPH=1`, írásvédett projekt) semmit sem tesz. A gráf-zárat
/// csak az indítás idejére veszi föl.
pub(crate) fn prefetch(root: &Path) {
    if std::env::var_os("CALLGRAPH_NO_GRAPH").is_none()
        && let Some(shared) = crate::graph::shared(root)
    {
        crate::graph::lock(&shared).prefetch_call_graph();
    }
}

/// A jelentést kérő függvény.
pub(crate) type Ask<'a, R> = &'a dyn Fn(&Project<'_>) -> R;

/// A projekt gráfja a jelentéshez; `None`, ha a projekt nem olvasható.
pub(crate) fn open<R>(root: &Path, ask: Ask<'_, R>) -> Option<R> {
    let analyzer = Analyzer::shared();
    if std::env::var_os("CALLGRAPH_NO_GRAPH").is_none()
        && let Some(shared) = crate::graph::shared(root)
    {
        // egy zár alatt: teljes frissítés (a hibája nem akasztja meg: a gráf a legutóbbi ismert állapotból jön), a
        // hívásgráf, majd a mentés (a hibája — pl. írásvédetté vált tároló — sem akasztja meg a választ)
        let mut guard = crate::graph::lock(&shared);
        let _ = crate::graph::project_files(&mut guard, root, analyzer);
        let built = guard.call_graph(analyzer).is_ok();
        let _ = guard.save();
        if built {
            let stored = &*guard;
            if let Some(graph) = stored.built_call_graph() {
                let facts: Vec<Facts<'_>> = stored.slim_graphs().collect();
                let project = Project::new(graph, &facts, root).with_cache(stored.derived());
                return Some(ask(&project));
            }
        }
    }
    // tároló nélkül (írásvédett projekt, `CALLGRAPH_NO_GRAPH=1`): a gráf egyszer, a fájlokból
    ProjectSource::new(root, analyzer)
        .with_files(|files| {
            let owned: Vec<(String, &FileGraph)> = files
                .iter()
                .filter(|file| file.code)
                .map(|file| (file.path.to_string_lossy().into_owned(), file.graph))
                .collect();
            let facts: Vec<Facts<'_>> = owned
                .iter()
                .map(|(path, graph)| (path.as_str(), *graph))
                .collect();
            let graph = CallGraph::build(facts.iter().copied());
            ask(&Project::new(&graph, &facts, root))
        })
        .ok()
}
