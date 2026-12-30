//! `callgraph impact`: what does the current change affect? The git diff (working tree + index vs `HEAD`, `--staged`,
//! a revision range, or a unified diff on stdin) is mapped to the innermost changed symbols through the project
//! graph's line ranges; each symbol gets its callers (the `--grep '(^|::|\.|->)name$'` search, restricted to the
//! container, `--depth` levels), the framework links the index already knows (routes, Inertia pages, FormRequests)
//! and the tests among the callers. The tests to run come from the call graph too (`test_reach.rs`: every test that
//! reaches the symbol, any number of hops), with a ready command line when the runner is known (`run_cmd.rs`).
//! Output: `render.rs`; diff input: `diff.rs`; line → symbol: `map.rs`.

mod diff;
mod links;
mod map;
mod render;
mod run_cmd;
pub(crate) mod test_reach;

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::algo::{CallGraph, FLAG_SYNTHETIC, NodeId};
use crate::analysis::Analyzer;
use crate::error::Result;
use crate::graph::ProjectGraph;
use crate::index::{CallerRow, Uncertain};
use crate::lang::LanguageRole;
use crate::project::ProjectStore;

pub use diff::DiffSource;
use diff::{FileDiff, Status};
use map::{Kind, Touched};
use test_reach::Traversal;

/// The deepest caller level (`--depth`).
pub const MAX_DEPTH: usize = 3;

/// At most this many symbols get a caller search (a refactor touching hundreds must not take minutes).
const MAX_SEARCHED: usize = 80;

/// At most this many name-only callers are added per changed method.
const MAX_NAME_ONLY: usize = 10;

/// At most this many untracked files are taken as new files.
const MAX_UNTRACKED: usize = 200;

/// What to report and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub source: DiffSource,
    /// Caller levels, 1..=`MAX_DEPTH`.
    pub depth: usize,
    /// One line per changed symbol.
    pub compact: bool,
    /// A structured object instead of text.
    pub json: bool,
    /// Lifts the 400-line cap.
    pub full: bool,
    /// Names the files that usually change together with a changed file (`--no-cochange` turns it off).
    pub cochange: bool,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            source: DiffSource::WorkingTree,
            depth: 1,
            compact: false,
            json: false,
            cochange: true,
            full: false,
        }
    }
}

/// A caller (or a test) of a changed symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Caller {
    /// Project-relative file.
    pub file: String,
    pub container: Option<String>,
    pub name: String,
    /// The line of the call.
    pub line: u32,
    /// 1 = calls the symbol, 2 = calls a level-1 caller, … (a test: the hops to the symbol; 0 = the changed test)
    pub level: usize,
    /// A name-only match (receiver type unknown): shown with `?`.
    pub uncertain: bool,
    /// The qualified name (`App\Booking\Repository::find`, `module.Type::name`), the file for top-level code.
    pub fqn: String,
    /// The link is a reference (`Foo::bar(...)`, `[Foo::class, 'bar']`), not a call: JSON `"via": "reference"`, text `(ref)`.
    pub reference: bool,
    /// The PHP attributes of the test method (`#[Test]`, `#[Dataset(..)]`): JSON `attributes`; empty: none.
    pub attributes: Vec<crate::model::Attribute>,
    /// A Pest-teszt-closure leírása (`test('cancellation')`): a `{closure@N}` helyett ez látszik; különben `None`.
    pub label: Option<String>,
}

impl Caller {
    /// `Type::method`, `function`, or the file for top-level code.
    pub(crate) fn who(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        if self.name == "__top__" {
            return self.file.clone();
        }
        match &self.container {
            Some(container) => format!("{container}::{}", self.name),
            None => self.name.clone(),
        }
    }

    /// `file::name` (a test), `file` for top-level code.
    pub(crate) fn who_in_file(&self) -> String {
        if self.name == "__top__" {
            return self.file.clone();
        }
        format!(
            "{}::{}",
            self.file,
            self.label.as_deref().unwrap_or(&self.name)
        )
    }
}

/// A changed symbol with everything the report says about it.
pub(crate) struct SymbolReport {
    pub touched: Touched,
    /// Callers outside the test files, by level.
    pub callers: Vec<Caller>,
    /// Callers in test files (any level) and the tests reaching the symbol in the call graph: by hops, certain first.
    pub tests: Vec<Caller>,
    /// References from route files (`Route::get(.., [X::class, 'm'])`): the route entry, not a caller.
    pub route_entries: usize,
    pub facts: links::Facts,
    /// The qualified name of the symbol (the file for file-level code).
    pub fqn: String,
    /// The PHP attributes of the changed class / method: JSON `attributes`; empty: none.
    pub attributes: Vec<crate::model::Attribute>,
    /// Why the caller / test search stopped early (empty: complete).
    pub traversal: Traversal,
}

/// A changed file the index knows.
pub(crate) struct FileReport {
    pub path: String,
    pub old_path: Option<String>,
    pub status: Status,
    /// First syntax error line: the map of the file may be partial.
    pub syntax_error: Option<u32>,
    pub symbols: Vec<SymbolReport>,
    pub page: Option<links::PageFact>,
    /// Files that usually change together with this one but are not in the diff (`cochange`), at most `MAX_TOGETHER`.
    pub together: Vec<Together>,
}
/// A file the history says usually changes together with a changed one: `together` of its `of` commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Together {
    pub file: String,
    pub together: u32,
    pub of: u32,
}

/// A changed file the report could not analyze (`unsupported`, `unmapped`; a syntax error is on the `FileReport`).
pub(crate) struct Unanalyzed {
    pub file: String,
    pub reason: &'static str,
}

/// The whole answer.
pub(crate) struct Report {
    pub root: PathBuf,
    pub files: Vec<FileReport>,
    /// Changed files callgraph cannot map (documents, data, binary, ignored).
    pub other: Vec<String>,
    /// Deleted code files (their callers are not searched: the old symbols are gone from the index).
    pub deleted: Vec<String>,
    pub depth: usize,
    /// The command lines running the tests of the change (only for a known test runner).
    pub run: Vec<String>,
    /// Changed files without a (full) analysis, with the reason.
    pub unanalyzed: Vec<Unanalyzed>,
}

/// The qualified name of a symbol: `ns\Class::method` (PHP), `ns.Class::method` / `ns::Class::method` (others); with
/// nothing better known `Class::method`; no name (file-level code): the file.
pub(crate) fn qualified(
    file: &str,
    namespace: Option<&str>,
    container: Option<&str>,
    name: &str,
) -> String {
    if name.is_empty() || name == "__top__" {
        return file.to_owned();
    }
    let namespace = namespace
        .map(|space| space.trim_matches('\\'))
        .filter(|space| !space.is_empty());
    let sep = if crate::lang::filetype::is_php_path(file) {
        "\\"
    } else if namespace.is_some_and(|space| space.contains("::")) {
        "::"
    } else {
        "."
    };
    let head = match (namespace, container) {
        (Some(space), Some(class)) => format!("{space}{sep}{class}"),
        (Some(space), None) => space.to_owned(),
        (None, Some(class)) => class.to_owned(),
        (None, None) => String::new(),
    };
    match (head.is_empty(), container.is_some()) {
        (true, _) => name.to_owned(),
        (false, true) => format!("{head}::{name}"),
        (false, false) => format!("{head}{sep}{name}"),
    }
}

/// The stable symbol id: `<file>#<fqn>` (the file alone for file-level code).
pub(crate) fn symbol_id(file: &str, fqn: &str) -> String {
    if fqn == file {
        file.to_owned()
    } else {
        format!("{file}#{fqn}")
    }
}
/// The project-relative, `/`-separated path of an indexed file.
fn relative(root: &Path, file: &str) -> String {
    let path = Path::new(file);
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The caller-search pattern of a symbol: calls of `Container::name` (a `?::name` receiver-less call matches by name
/// too), of a function by its name wherever it is called; for a class its instantiations and references.
fn pattern_of(symbol: &Touched) -> Option<String> {
    let name = regex::escape(&symbol.name);
    match (symbol.kind, &symbol.container) {
        (Kind::File, _) => None,
        // case-sensitive: the struct `Callers` is not the function `callers`
        (Kind::Class, _) => Some(format!(r"(?-i)(^|\W){name}$")),
        // a constructor is reached through the class itself (`new X`, `X(…)`)
        (Kind::Method, Some(class))
            if matches!(symbol.name.as_str(), "__construct" | "__init__") =>
        {
            let class = regex::escape(class);
            Some(format!(r"(^|\W){class}(::{name})?$"))
        }
        (Kind::Method, Some(class)) => {
            let class = regex::escape(class);
            Some(format!(r"(?-i)(^|\W){class}::{name}$"))
        }
        (Kind::Method, None) => Some(format!(r"(^|::|\.|->|\\){name}$")),
    }
}

/// The callers of a symbol, split into code callers and tests; self-recursion and route-file registrations dropped.
fn sort_rows(
    root: &Path,
    rows: Vec<CallerRow>,
    own_file: &str,
    symbol: &Touched,
) -> (Vec<Caller>, Vec<Caller>, usize) {
    let mut callers: Vec<Caller> = Vec::new();
    let mut tests: Vec<Caller> = Vec::new();
    let mut route_entries = 0;
    for row in rows {
        let file = relative(root, &row.file);
        let own = row.file == own_file
            && symbol.kind == Kind::Method
            && row.caller == symbol.name
            && row.container == symbol.container;
        if own {
            continue;
        }
        // `Route::post('/x', [X::class, 'm'])`: the route entry (shown as the route), not a caller
        if (row.caller == "__top__" || crate::model::is_closure_name(&row.caller))
            && (file.starts_with("routes/") || file.contains("/routes/"))
        {
            route_entries += 1;
            continue;
        }
        let entry = Caller {
            file,
            container: row.container.clone(),
            name: row.caller.clone(),
            line: row.line,
            level: row.level,
            uncertain: row.guessed,
            fqn: String::new(),
            reference: row.reference,
            attributes: Vec::new(),
            label: None,
        };
        let in_test_module = entry
            .container
            .as_deref()
            .is_some_and(|c| c == "tests" || c.starts_with("tests_") || c.ends_with("_tests"));
        let list = if crate::locate::rank::is_test_path(&entry.file) || in_test_module {
            &mut tests
        } else {
            &mut callers
        };
        // one entry per caller and level: the first call line; a certain call beats a name-only one
        let same = list.iter().position(|seen| {
            seen.file == entry.file
                && seen.container == entry.container
                && seen.name == entry.name
                && seen.level == entry.level
        });
        match same {
            Some(at) => {
                list[at].uncertain &= entry.uncertain;
                list[at].reference &= entry.reference;
            }
            None => list.push(entry),
        }
    }
    (callers, tests, route_entries)
}

/// The mapped files of the diff with their callers (one pass over the project graph; the lock is released on return).
fn analyse(
    root: &Path,
    analyzer: &Analyzer,
    code: &[FileDiff],
    depth: usize,
) -> Result<(Vec<FileReport>, Vec<String>)> {
    let store = ProjectStore::at_root(root);
    store.ensure()?;
    let shared = crate::graph::shared(root);
    let mut guard = shared.as_ref().map(crate::graph::lock);
    let mut owned = None;
    let graph: &mut ProjectGraph = match guard.as_deref_mut() {
        Some(graph) => graph,
        None => owned.insert(ProjectGraph::open(store.dir().to_path_buf())),
    };
    // the stored call graph (tests to run) is read in the background while the facts load
    graph.prefetch_call_graph();
    // warm MCP: no walk and no stamp check on an unchanged project
    crate::graph::project_files(graph, root, analyzer)?;
    graph.ensure_callers(analyzer)?;
    // the call graph for the tests to run; unavailable: only the tests among the callers
    let calls_ok = graph.call_graph(analyzer).is_ok();
    // a failed save (read-only store) does not stop the answer
    let _ = graph.save();
    let calls = graph.built_call_graph().filter(|_| calls_ok);
    let nodes = calls
        .map(|calls| nodes_by_file(root, calls, code))
        .unwrap_or_default();
    let mut reports = Vec::new();
    let mut unmapped = Vec::new();
    let mut searched = 0;
    let mut spaces: HashMap<String, Option<String>> = HashMap::new();
    for file in code {
        let key = root.join(&file.path).to_string_lossy().into_owned();
        let Some(file_graph) = graph.slim_graph(&key) else {
            unmapped.push(file.path.clone());
            continue;
        };
        if file_graph.binary {
            unmapped.push(file.path.clone());
            continue;
        }
        let mut symbols = Vec::new();
        let own_ns = file_graph.namespace.clone();
        for touched in map::touched(file_graph, &file.added, &file.removed_after) {
            let mut traversal = Traversal::default();
            let rows = match pattern_of(&touched) {
                Some(pattern) if searched < MAX_SEARCHED => {
                    searched += 1;
                    let index = graph.caller_index();
                    // a `?::name` (unknown receiver) call matches by name, shown with `?` — but only as a fallback:
                    // when the symbol has a certain caller the name-only rows are dropped (in every language), so a
                    // common name (`build`, `text`, `of`) does not flood a symbol that has real callers
                    let mut rows = index
                        .callers_filtered(&pattern, depth, false, Uncertain::UnlessCertain)
                        .unwrap_or_default();
                    // nothing at all: the calls of the name with a variable / unknown receiver (`cart.total`,
                    // `$cart->total`), in the same language family (a Vue template's own `destroy()` is not a call
                    // of the PHP controller's `destroy`), and only in a call form that can reach this definition
                    // (`x.name()` never calls a free function or an associated function without `self`)
                    if touched.kind == Kind::Method
                        && touched.container.is_some()
                        && !touched.name.starts_with("__")
                        && rows.is_empty()
                    {
                        let extra = index.name_matches(&pattern, &touched.name, &file.path);
                        if extra.len() > MAX_NAME_ONLY {
                            traversal.note("max_name_only");
                        }
                        rows.extend(extra.into_iter().take(MAX_NAME_ONLY));
                    }
                    rows
                }
                Some(_) => {
                    traversal.note("max_searched");
                    Vec::new()
                }
                _ => Vec::new(),
            };
            let (mut callers, mut tests, route_entries) = sort_rows(root, rows, &key, &touched);
            if let (Some(calls), Some(own)) = (calls, nodes.get(&file.path)) {
                let sources = sources_of(calls, own, &touched);
                let (found, walk) = graph_tests(root, calls, &sources);
                traversal.merge(&walk);
                merge_tests(&mut tests, found);
            }
            // a változott tesztfájl többi metódusa nem „tesztje” (egy tesztosztály nem a saját tesztje) — de maga a
            // változott teszt (metódus vagy Pest-closure) igen: azt kell futtatni
            if crate::locate::rank::is_test_path(&file.path) {
                // a tesztosztály életciklus-/segéd-metódusának (setUp, adatszolgáltató) tesztjei az osztály saját tesztjei
                if let Some(own) = own_class_tests(file_graph, &file.path, &touched) {
                    tests = own;
                } else {
                    tests.retain(|test| {
                        test.file != file.path
                            || (test.name == touched.name && test.container == touched.container)
                    });
                }
            } else if let Some(spec) = sibling_spec(root, &file.path) {
                // a komponens saját tesztje (`Foo.vue` ↔ `Foo.spec.ts`): biztos, a név szerinti találgatás nélkül
                if !tests.iter().any(|test| test.file == spec) {
                    tests.insert(0, spec_caller(spec));
                }
            }
            spaces
                .entry(file.path.clone())
                .or_insert_with(|| own_ns.clone());
            for caller in callers.iter_mut().chain(tests.iter_mut()) {
                let space = spaces
                    .entry(caller.file.clone())
                    .or_insert_with(|| {
                        graph
                            .slim_graph(&root.join(&caller.file).to_string_lossy())
                            .and_then(|other| other.namespace.clone())
                    })
                    .clone();
                caller.fqn = qualified(
                    &caller.file,
                    space.as_deref(),
                    caller.container.as_deref(),
                    &caller.name,
                );
                if crate::model::is_closure_name(&caller.name) {
                    caller.label = graph
                        .slim_graph(&root.join(&caller.file).to_string_lossy())
                        .and_then(|other| {
                            other.closure_of(caller.container.as_deref(), &caller.name)
                        })
                        .filter(|meta| meta.role.as_deref() == Some("test"))
                        .map(|meta| meta.display().to_owned());
                }
            }
            for test in tests.iter_mut() {
                test.attributes = graph
                    .slim_graph(&root.join(&test.file).to_string_lossy())
                    .map(|other| {
                        other.attributes_named("method", test.container.as_deref(), &test.name)
                    })
                    .unwrap_or_default();
            }
            let fqn = qualified(
                &file.path,
                own_ns.as_deref(),
                touched.container.as_deref(),
                &touched.name,
            );
            let attributes = match touched.kind {
                Kind::Method => file_graph.attributes_named(
                    "method",
                    touched.container.as_deref(),
                    &touched.name,
                ),
                Kind::Class => file_graph.attributes_named("class", None, &touched.name),
                Kind::File => Vec::new(),
            };
            symbols.push(SymbolReport {
                touched,
                callers,
                tests,
                route_entries,
                fqn,
                traversal,
                facts: links::Facts::default(),
                attributes,
            });
        }
        reports.push(FileReport {
            path: file.path.clone(),
            old_path: file.old_path.clone(),
            status: file.status,
            syntax_error: file_graph.parse_errors.first().map(|error| error.line),
            symbols,
            page: None,
            together: Vec::new(),
        });
    }
    Ok((reports, unmapped))
}

/// The definitions of the diff's files in the call graph: project-relative path → nodes.
fn nodes_by_file(
    root: &Path,
    calls: &CallGraph,
    code: &[FileDiff],
) -> HashMap<String, Vec<NodeId>> {
    let wanted: HashSet<&str> = code.iter().map(|file| file.path.as_str()).collect();
    let mut files: HashMap<u32, String> = HashMap::new();
    for at in 0..calls.file_count() as u32 {
        let rel = relative(root, calls.file(at));
        if wanted.contains(rel.as_str()) {
            files.insert(at, rel);
        }
    }
    let mut out: HashMap<String, Vec<NodeId>> = HashMap::new();
    if files.is_empty() {
        return out;
    }
    for node in calls.ids() {
        let info = calls.node(node);
        if info.is_leaf() || info.has(FLAG_SYNTHETIC) {
            continue;
        }
        if let Some(rel) = files.get(&info.file) {
            out.entry(rel.clone()).or_default().push(node);
        }
    }
    out
}

/// A tesztosztály nem-teszt metódusa (`setUp`, `tearDown`, adatszolgáltató, segéd): az osztály saját tesztmetódusai.
/// `None`, ha a változott szimbólum maga teszt, nem osztály-metódus, vagy nincs ilyen teszt (marad a hívók szerinti lista).
fn own_class_tests(
    graph: &crate::model::FileGraph,
    file: &str,
    touched: &Touched,
) -> Option<Vec<Caller>> {
    let class = touched.container.as_deref()?;
    if touched.kind != Kind::Method || crate::model::is_closure_name(&touched.name) {
        return None;
    }
    let is_test = |name: &str| {
        name.to_ascii_lowercase().starts_with("test")
            || graph
                .attributes_named("method", Some(class), name)
                .iter()
                .any(crate::model::is_test_attribute)
    };
    if is_test(&touched.name) {
        return None;
    }
    let mut tests: Vec<Caller> = Vec::new();
    for method in &graph.methods {
        if method.container.as_deref() != Some(class)
            || !is_test(&method.name)
            || tests.iter().any(|seen| seen.name == method.name)
        {
            continue;
        }
        tests.push(Caller {
            file: file.to_owned(),
            container: Some(class.to_owned()),
            name: method.name.clone(),
            line: method.line,
            level: 1,
            uncertain: false,
            fqn: String::new(),
            reference: false,
            attributes: Vec::new(),
            label: None,
        });
    }
    (!tests.is_empty()).then_some(tests)
}

/// A komponensfájl (`Foo.vue`, `.svelte`, `.tsx`, `.jsx`) saját tesztfájlja: `Foo.spec.ts|test.ts|spec.js|…` ugyanabban a
/// mappában vagy a `__tests__`-ben.
fn sibling_spec(root: &Path, file: &str) -> Option<String> {
    let path = Path::new(file);
    if !matches!(
        path.extension()?.to_str()?,
        "vue" | "svelte" | "tsx" | "jsx"
    ) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    for base in [dir.to_path_buf(), dir.join("__tests__")] {
        for kind in ["spec", "test"] {
            for ext in ["ts", "js", "tsx", "jsx"] {
                let candidate = base.join(format!("{stem}.{kind}.{ext}"));
                if root.join(&candidate).is_file() {
                    return Some(candidate.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    None
}

/// A komponens tesztfájlja fájl-szintű (`__top__`), biztos tesztként.
fn spec_caller(file: String) -> Caller {
    Caller {
        file,
        container: None,
        name: "__top__".to_owned(),
        line: 1,
        level: 1,
        uncertain: false,
        fqn: String::new(),
        reference: false,
        attributes: Vec::new(),
        label: None,
    }
}
/// The call-graph nodes of a changed symbol: the method (by name, starting in its span), every method of a class
/// (starting in its span); file-level code has none.
fn sources_of(calls: &CallGraph, nodes: &[NodeId], touched: &Touched) -> Vec<NodeId> {
    let name = crate::index::plain_name(&touched.name);
    nodes
        .iter()
        .copied()
        .filter(|&node| {
            let info = calls.node(node);
            let inside = (touched.start..=touched.end).contains(&info.line);
            match touched.kind {
                Kind::Method => inside && &*info.name == name,
                Kind::Class => inside,
                Kind::File => false,
            }
        })
        .collect()
}

/// The tests reaching `sources` in the call graph, as caller entries (`level`: the hops).
fn graph_tests(root: &Path, calls: &CallGraph, sources: &[NodeId]) -> (Vec<Caller>, Traversal) {
    if sources.is_empty() {
        return (Vec::new(), Traversal::default());
    }
    let (hits, traversal) = test_reach::tests_reaching(calls, sources);
    let tests = hits
        .into_iter()
        .map(|hit| {
            let info = calls.node(hit.node);
            let top = info.has(FLAG_SYNTHETIC);
            Caller {
                file: relative(root, calls.node_file(hit.node)),
                container: if top {
                    None
                } else {
                    info.container.as_deref().map(str::to_owned)
                },
                name: if top {
                    "__top__".to_owned()
                } else {
                    info.name.to_string()
                },
                line: info.line,
                level: hit.hops as usize,
                uncertain: hit.uncertain,
                fqn: String::new(),
                reference: hit.reference,
                attributes: Vec::new(),
                label: None,
            }
        })
        .collect();
    (tests, traversal)
}

/// The graph's tests merged into the callers' tests (one entry per file and name: the fewest hops, certain if either
/// is), sorted by hops, certain first.
fn merge_tests(tests: &mut Vec<Caller>, found: Vec<Caller>) {
    for test in found {
        match tests
            .iter_mut()
            .find(|seen| seen.file == test.file && seen.name == test.name)
        {
            Some(seen) => {
                if test.level < seen.level {
                    seen.level = test.level;
                    seen.reference = test.reference;
                } else if test.level == seen.level {
                    seen.reference &= test.reference;
                }
                seen.uncertain &= test.uncertain;
            }
            None => tests.push(test),
        }
    }
    // the callers' list has one entry per level: keep the nearest
    let mut seen: HashSet<(String, String)> = HashSet::new();
    tests.sort_by(|a, b| {
        a.level
            .cmp(&b.level)
            .then(a.uncertain.cmp(&b.uncertain))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.name.cmp(&b.name))
    });
    tests.retain(|test| seen.insert((test.file.clone(), test.name.clone())));
}

/// At most this many co-change partners are named per changed file.
const MAX_TOGETHER: usize = 3;

/// The partners of `path` that are not in the diff and still exist (strongest first, at most `MAX_TOGETHER`).
fn together_of(
    table: &crate::cochange::CoChange,
    root: &Path,
    path: &str,
    changed: &HashSet<String>,
) -> Vec<Together> {
    table
        .partners(path)
        .iter()
        .filter(|partner| !changed.contains(&partner.path) && root.join(&partner.path).is_file())
        .take(MAX_TOGETHER)
        .map(|partner| Together {
            file: partner.path.clone(),
            together: partner.together,
            of: partner.of,
        })
        .collect()
}
/// Number of lines of an untracked file; `None` for a binary file.
fn count_lines(bytes: &[u8]) -> Option<u32> {
    if bytes.contains(&0) {
        return None;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    let tail = usize::from(!bytes.is_empty() && bytes.last() != Some(&b'\n'));
    u32::try_from(newlines + tail).ok()
}

/// The report of the diff of `request.source` in the project at `root`, rendered. Errors (`Usage`): git missing, not a
/// repository, a refused range.
pub fn run(root: &Path, request: &Request, stdin: &mut dyn Read) -> Result<String> {
    let depth = request.depth.clamp(1, MAX_DEPTH);
    let loaded = diff::load(root, &request.source, stdin)?;
    let mut files = diff::parse(&loaded.diff);
    for path in loaded.untracked.iter().take(MAX_UNTRACKED) {
        if files.iter().any(|file| &file.path == path) {
            continue;
        }
        match std::fs::read(root.join(path)).map(|bytes| count_lines(&bytes)) {
            Ok(Some(lines)) => files.push(FileDiff::whole_file(path.clone(), lines)),
            // binary or unreadable: listed as another changed file
            _ => files.push(FileDiff::whole_file(path.clone(), 0)),
        }
    }
    // every path of the diff (a partner already in it is not "missing")
    let changed: HashSet<String> = files
        .iter()
        .flat_map(|file| std::iter::once(&file.path).chain(file.old_path.as_ref()))
        .cloned()
        .collect();
    let analyzer = Analyzer::shared();
    let mut code: Vec<FileDiff> = Vec::new();
    let mut other: Vec<String> = Vec::new();
    let mut deleted: Vec<String> = Vec::new();
    let mut unanalyzed: Vec<Unanalyzed> = Vec::new();
    for file in files {
        let analysable = analyzer
            .registry()
            .for_path(Path::new(&file.path))
            .is_some_and(|language| language.role() != LanguageRole::Document);
        if file.binary || !analysable {
            // a document is skipped on purpose; data or code the index has no language for is reported
            if file.binary
                || analyzer
                    .registry()
                    .for_path(Path::new(&file.path))
                    .is_none()
            {
                unanalyzed.push(Unanalyzed {
                    file: file.path.clone(),
                    reason: "unsupported",
                });
            }
            other.push(file.path);
        } else if file.status == Status::Deleted {
            unanalyzed.push(Unanalyzed {
                file: file.path.clone(),
                reason: "unmapped",
            });
            deleted.push(file.path);
        } else {
            code.push(file);
        }
    }
    let (mut reports, unmapped) = if code.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        analyse(root, analyzer, &code, depth)?
    };
    for path in &unmapped {
        unanalyzed.push(Unanalyzed {
            file: path.clone(),
            reason: "unsupported",
        });
    }
    other.extend(unmapped);
    // what the history says usually changes together with a changed file and is missing from the diff
    if request.cochange
        && !reports.is_empty()
        && let Some(table) = crate::cochange::CoChange::load(root)
    {
        for file in &mut reports {
            file.together = together_of(&table, root, &file.path, &changed);
        }
    }
    // the framework tables (routes, pages, validation) once, after the graph lock is gone
    if reports.iter().any(|file| !file.symbols.is_empty()) {
        let links = links::Links::load(root);
        if links.active() {
            for file in &mut reports {
                file.page = links.of_page(&file.path);
                for symbol in &mut file.symbols {
                    if let (Kind::Method, Some(class)) =
                        (symbol.touched.kind, symbol.touched.container.as_deref())
                    {
                        symbol.facts = links.of_method(&file.path, class, &symbol.touched.name);
                    }
                }
            }
        }
    }
    let run = run_cmd::commands(
        root,
        reports
            .iter()
            .flat_map(|file| &file.symbols)
            .flat_map(|symbol| &symbol.tests)
            // a név szerint találgatott (`?`) teszt nem kerül a futtatási parancsba
            .filter(|test| !test.uncertain)
            .map(|test| {
                // `#[Test]`: runnable whatever the name is
                let attribute_test = test.attributes.iter().any(crate::model::is_test_attribute);
                // a Pest-closure teszt a fájlját futtatja (a neve nem szűrhető)
                let name = if crate::model::is_closure_name(&test.name) {
                    "__top__"
                } else {
                    test.name.as_str()
                };
                (test.file.as_str(), name, attribute_test)
            }),
    );
    let report = Report {
        root: root.to_path_buf(),
        files: reports,
        other,
        deleted,
        unanalyzed,
        depth,
        run,
    };
    Ok(render::render(&report, request))
}

/// Caller entries grouped by level, for the renderers.
pub(crate) fn by_level(callers: &[Caller]) -> Vec<(usize, Vec<&Caller>)> {
    let mut levels: HashMap<usize, Vec<&Caller>> = HashMap::new();
    for caller in callers {
        levels.entry(caller.level).or_default().push(caller);
    }
    let mut out: Vec<(usize, Vec<&Caller>)> = levels.into_iter().collect();
    out.sort_by_key(|(level, _)| *level);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(kind: Kind, container: Option<&str>, name: &str) -> Touched {
        Touched {
            kind,
            container: container.map(str::to_owned),
            name: name.to_owned(),
            start: 1,
            end: 2,
            changed: vec![(1, 1)],
            removed_after: Vec::new(),
            label: None,
        }
    }

    #[test]
    fn patterns_follow_the_container() {
        let method = symbol(Kind::Method, Some("Order"), "cancel");
        assert_eq!(
            pattern_of(&method).as_deref(),
            Some(r"(?-i)(^|\W)Order::cancel$")
        );
        let function = symbol(Kind::Method, None, "run");
        assert_eq!(
            pattern_of(&function).as_deref(),
            Some(r"(^|::|\.|->|\\)run$")
        );
        let class = symbol(Kind::Class, None, "Order");
        assert_eq!(pattern_of(&class).as_deref(), Some(r"(?-i)(^|\W)Order$"));
        let ctor = symbol(Kind::Method, Some("Order"), "__construct");
        assert_eq!(
            pattern_of(&ctor).as_deref(),
            Some(r"(^|\W)Order(::__construct)?$")
        );
        assert_eq!(pattern_of(&symbol(Kind::File, None, "")), None);
    }

    #[test]
    fn graph_tests_merge_by_file_and_name_with_the_fewest_hops() {
        let test = |name: &str, level: usize, uncertain: bool| Caller {
            file: "tests/OrderTest.php".to_owned(),
            container: Some("OrderTest".to_owned()),
            name: name.to_owned(),
            line: 3,
            level,
            uncertain,
            fqn: String::new(),
            reference: false,
            attributes: Vec::new(),
            label: None,
        };
        let mut tests = vec![test("test_a", 2, true), test("test_a", 3, false)];
        merge_tests(
            &mut tests,
            vec![test("test_b", 4, true), test("test_a", 1, false)],
        );
        let seen: Vec<(&str, usize, bool)> = tests
            .iter()
            .map(|t| (t.name.as_str(), t.level, t.uncertain))
            .collect();
        assert_eq!(seen, [("test_a", 1, false), ("test_b", 4, true)]);
    }

    #[test]
    fn untracked_files_count_their_lines() {
        assert_eq!(count_lines(b""), Some(0));
        assert_eq!(count_lines(b"a\nb\n"), Some(2));
        assert_eq!(count_lines(b"a\nb"), Some(2));
        assert_eq!(count_lines(b"a\0b"), None);
    }

    #[test]
    fn rows_split_into_callers_tests_and_route_entries() {
        let root = Path::new("/p");
        let row = |file: &str, container: Option<&str>, caller: &str, reference: bool, guessed| {
            CallerRow {
                file: format!("/p/{file}"),
                container: container.map(str::to_owned),
                caller: caller.to_owned(),
                line: 7,
                target: "T::m".to_owned(),
                level: 1,
                via: None,
                guessed,
                reference,
            }
        };
        let rows = vec![
            row("app/B.php", Some("B"), "index", false, false),
            row("app/B.php", Some("B"), "index", false, true),
            row("tests/BTest.php", Some("BTest"), "test_it", false, false),
            row("routes/web.php", None, "__top__", false, false),
            row("app/A.php", Some("A"), "m", false, false),
        ];
        let me = symbol(Kind::Method, Some("A"), "m");
        let (callers, tests, entries) = sort_rows(root, rows, "/p/app/A.php", &me);
        assert_eq!(entries, 1);
        assert_eq!(tests.len(), 1);
        assert_eq!(tests[0].who_in_file(), "tests/BTest.php::test_it");
        // the duplicate is one caller, certain because one of the calls was; the recursive call is gone
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].who(), "B::index");
        assert!(!callers[0].uncertain);
    }
}

#[cfg(test)]
mod caller_tests;
