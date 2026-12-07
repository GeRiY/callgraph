//! A projekt-szintű jelentések (`--format arch`, a mappa `--format hotspots`) közös belépője: a teljes projekt
//! hívásgráfja és fájl-gráfjai egy helyen, a projekthez viszonyított (`/`-es) útvonalakkal és a lekérdezett
//! mappa-szűrővel.
//!
//! A zárolási sorrend számít: előbb a teljes frissítés (a mappa-lekérdezés csak a saját fájljait frissítette), a
//! gráf-zár csak utána jön (a zár nem újrabelépő).

use std::path::{Path, PathBuf};

use super::graph::CallGraph;
use crate::analysis::Analyzer;
use crate::locate::ProjectSource;
use crate::model::FileGraph;

/// Egy fájl: (az út a gráfban, a szűkített fájl-gráfja).
pub(crate) type Facts<'a> = (&'a str, &'a FileGraph);

/// A projekt, amelyről a jelentés készül.
pub(crate) struct Project<'a> {
    pub graph: &'a CallGraph,
    pub facts: &'a [Facts<'a>],
    /// A `CallGraph::file` sorszámai szerint: a projekthez viszonyított, `/`-es út.
    pub rels: Vec<String>,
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
            root: root.to_path_buf(),
            base,
        }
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

/// A jelentést kérő függvény.
pub(crate) type Ask<'a, R> = &'a dyn Fn(&Project<'_>) -> R;

/// A projekt gráfja a jelentéshez; `None`, ha a projekt nem olvasható.
pub(crate) fn open<R>(root: &Path, ask: Ask<'_, R>) -> Option<R> {
    let analyzer = Analyzer::shared();
    if std::env::var_os("CALLGRAPH_NO_GRAPH").is_none() {
        // teljes frissítés (a zárat a bejárás végén elengedi), utána a gráf-zár
        let _ = ProjectSource::new(root, analyzer).with_files(|_| ());
        if let Some(shared) = crate::graph::shared(root) {
            let mut guard = crate::graph::lock(&shared);
            if guard.call_graph(analyzer).is_ok() {
                let stored = &*guard;
                if let Some(graph) = stored.built_call_graph() {
                    let facts: Vec<Facts<'_>> = stored.slim_graphs().collect();
                    return Some(ask(&Project::new(graph, &facts, root)));
                }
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
