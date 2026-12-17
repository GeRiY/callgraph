//! `callgraph callers <fájl>::<metódus> [--depth N] [--project <mappa>]`: definícióhoz horgonyzott hívó-keresés.
//! A definíció (fajta, konténer, nyelv) ismert, ezért a kimenet két részre válik: a biztos hívók szintenként (a
//! `--grep … --depth` kimenet alakjában), utána külön a bizonytalan (`?`, csak név szerint illeszkedő) hívók —
//! ezekből a hívás alakja kiszűri azt, ami ezt a definíciót nem hívhatja (`crate::index`).

use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::analysis::Analyzer;
use crate::cli::Command;
use crate::error::{CallgraphError, Result};
use crate::field::access::{Access, scan_in};
use crate::graph::ProjectGraph;
use crate::i18n::Lang;
use crate::index::{CallerRow, DefinitionCallers, normalize_type, plain_name};
use crate::model::{FileGraph, Method};
use crate::project::{Project, ProjectLocator, ProjectStore};
use crate::query::snippet::{self, SourceLines};
use crate::{tf, tfl};

/// Egy definíció (`<fájl>::<metódus>`) hívóit írja ki szövegként.
pub struct CallersOfCommand {
    file: PathBuf,
    /// A metódus neve, vagy `Konténer::név` / `Konténer.név` / `Ns\Konténer::név` / `név@L<sor>` (több azonos
    /// nevű definíció szétválasztásához).
    method: String,
    depth: usize,
    project: Option<PathBuf>,
    /// `--full`: a kimeneti korlát nélkül.
    full: bool,
    /// A `project` csak a már megtalált gyökér (a `callers <Típus::metódus>` adja át), nem a felhasználó
    /// `--project`-je: az utak ekkor is a munkamappától látszanak, mint `--project` nélkül.
    located: bool,
}

/// A kért definíció a `<metódus>` szelektorból: név, opcionális konténer és sor.
#[derive(Debug, PartialEq, Eq)]
struct Wanted<'s> {
    /// `Konténer`, `Ns\Konténer` (a `::` vagy az utolsó `.` előtti rész).
    container: Option<&'s str>,
    name: &'s str,
    /// `név@L<sor>`: a definíció első sora.
    line: Option<u32>,
}

impl<'s> Wanted<'s> {
    fn parse(selector: &'s str) -> Self {
        let (rest, line) = match selector.rsplit_once("@L") {
            Some((head, digits)) if !head.is_empty() => match digits.parse::<u32>() {
                Ok(line) => (head, Some(line)),
                Err(_) => (selector, None),
            },
            _ => (selector, None),
        };
        let split = rest.rsplit_once("::").or_else(|| rest.rsplit_once('.'));
        match split {
            Some((container, name)) if !container.is_empty() && !name.is_empty() => Self {
                container: Some(container),
                name,
                line,
            },
            _ => Self {
                container: None,
                name: rest,
                line,
            },
        }
    }

    /// Erre a definícióra illik-e: a név az egyedivé tevő `@L<sor>` nélkül, a konténer rövid vagy teljes
    /// (névteres) néven, a sor a definíció első sora.
    fn matches(&self, graph: &FileGraph, method: &Method) -> bool {
        if plain_name(&method.name) != self.name {
            return false;
        }
        let line = self.line.is_none_or(|line| {
            method.line == line || method.name == format!("{}@L{line}", self.name)
        });
        let container = self.container.is_none_or(|wanted| {
            method.container.as_deref().is_some_and(|own| {
                let own = plain_name(own);
                let full = match graph.namespace.as_deref() {
                    Some(namespace) if !namespace.is_empty() => format!("{namespace}\\{own}"),
                    _ => own.to_owned(),
                };
                // csak a PHP osztálynevei kisbetű-érzéketlenek; JS / TS / Rust / Python alatt `a` ≠ `A`
                if graph.file.to_ascii_lowercase().ends_with(".php") {
                    let wanted = normalize_type(wanted);
                    wanted == normalize_type(own) || wanted == normalize_type(&full)
                } else {
                    let exact = |name: &str| {
                        name.trim_start_matches('\\')
                            .replace(['\\', '.'], "::")
                            .trim_start_matches("::")
                            .to_owned()
                    };
                    let wanted = exact(wanted);
                    wanted == exact(own) || wanted == exact(&full)
                }
            })
        });
        line && container
    }
}

/// Definiálja-e a fájl a `Konténer::név` szelektort (konténer nélküli névnél `false`: az minta-keresés marad).
pub(crate) fn defines(graph: &FileGraph, selector: &str) -> bool {
    let wanted = Wanted::parse(selector);
    wanted.container.is_some()
        && graph
            .methods
            .iter()
            .any(|method| wanted.matches(graph, method))
}

/// Egy hívó metódus sortartománya (fájl, konténer, név), ha a gráf ismeri.
type RangeOf<'a> = dyn Fn(&str, Option<&str>, &str) -> Option<(u32, u32)> + 'a;

/// A hívó fájljában rövid néven írható cél (fájl, cél) → a rövid alak kezdete a célban (bájt), ha a fájl importálja
/// az osztályt vagy az a saját névterében áll (`crate::query::format::short_php_target`).
type ShortOf<'a> = dyn Fn(&str, &str) -> Option<usize> + 'a;

/// Egy definíció kimenetének bemenete.
struct View<'a> {
    /// A kiírt utak alapja (`display_base`): a projekt-gyökér, vagy a munkamappa.
    root: &'a Path,
    /// A definíció fájljának kulcsa a gráfban (abszolút út).
    file: &'a str,
    method: &'a Method,
    depth: usize,
    found: &'a DefinitionCallers,
    range: &'a RangeOf<'a>,
    shorten: &'a ShortOf<'a>,
    source: &'a SourceLines,
    lang: Lang,
}

impl CallersOfCommand {
    pub fn new(file: PathBuf, method: String, depth: usize, project: Option<PathBuf>) -> Self {
        Self {
            file,
            method,
            depth,
            project,
            full: false,
            located: false,
        }
    }

    /// A `project` a hívó által megtalált gyökér (nem `--project`): a kiírt utak alapja a munkamappa marad.
    pub fn located(mut self, located: bool) -> Self {
        self.located = located;
        self
    }

    /// `--full`: a kimeneti korlát (alapból 400 sor, `CALLGRAPH_OUT_LIMIT`) nélkül.
    pub fn full(mut self, full: bool) -> Self {
        self.full = full;
        self
    }

    /// A projekt-gyökér: a megadott mappából, különben a fájltól felfelé (mint az elemzésnél).
    fn root(&self) -> Project {
        let start = self.project.as_deref().unwrap_or(self.file.as_path());
        // relatív útból (`src/a.rs`) felfelé lépve a bejárás nem éri el a munkamappát: abszolút útból indul
        let start = std::path::absolute(start).unwrap_or_else(|_| start.to_path_buf());
        ProjectLocator::default().locate(&start)
    }

    /// A fájl kulcsa a projekt-gráfban: a gyökérhez fűzött relatív út (a bejárás ilyen alakban tárolja).
    fn key(&self, root: &Path) -> String {
        let real = self
            .file
            .canonicalize()
            .unwrap_or_else(|_| self.file.clone());
        let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let joined = real
            .strip_prefix(&base)
            .ok()
            .map(|relative| root.join(relative));
        joined.unwrap_or(real).to_string_lossy().into_owned()
    }

    /// A kért definíciók a fájl gráfjában: név, `Konténer::név`, `Konténer.név`, `Ns\Konténer::név` vagy
    /// `név@L<sor>`; a név az egyedivé tevő `@L<sor>` jelölés nélkül is illik (`save` ~ `save@L5`). Azonos
    /// (konténer, név) egyszer. Ha a felbontott szelektorra nincs találat, a teljes szöveg mint pontos név számít.
    fn definitions<'g>(&self, graph: &'g FileGraph) -> Vec<&'g Method> {
        let wanted = Wanted::parse(&self.method);
        let found = matching(graph, |method| wanted.matches(graph, method));
        if !found.is_empty() {
            return found;
        }
        matching(graph, |method| {
            method.name == self.method || plain_name(&method.name) == self.method
        })
    }

    /// A fájl `const` / `static` definíciói a szelektor szerint, metódusnak álcázva (`kind`: `const`): a hívó-keresés
    /// horgonya a konténer és a név, a használók a konstans-olvasások (`const_fetch`).
    fn constant_definitions(&self, graph: &FileGraph) -> Vec<Method> {
        let wanted = Wanted::parse(&self.method);
        let mut found: Vec<Method> = Vec::new();
        for constant in graph
            .constants
            .iter()
            .filter(|c| matches!(c.kind.as_str(), "const" | "static" | "static mut"))
        {
            let method = Method {
                container: constant.container.clone(),
                name: constant.name.clone(),
                line: constant.line,
                end_line: Some(constant.line),
                visibility: constant.visibility.clone(),
                is_static: false,
                is_abstract: false,
                kind: Some("const".to_owned()),
                params: Vec::new(),
                return_type: None,
                doc_types: None,
                doc: None,
                body: None,
            };
            let listed = found
                .iter()
                .any(|seen| seen.container == method.container && seen.name == method.name);
            if !listed && wanted.matches(graph, &method) {
                found.push(method);
            }
        }
        found
    }

    /// A kimenet szövege (a projekt-gráf frissítése után).
    fn text(&self) -> Result<String> {
        let project = self.root();
        with_graph(&project, |graph| {
            self.definition_text(project.root(), graph)
        })
    }

    /// A `<fájl>::<metódus>` cél kimenete a naprakész gráfon.
    fn definition_text(&self, root: &Path, graph: &ProjectGraph) -> Result<String> {
        let key = self.key(root);
        let Some(file_graph) = graph.slim_graph(&key) else {
            return Err(CallgraphError::Usage(tf!(
                "Not an indexed source file of the project: {}",
                "Nem a projekt indexelt forrásfájlja: {}",
                self.file.display()
            )));
        };
        let definitions = self.definitions(file_graph);
        // nincs ilyen metódus: a fájl konstansa (`util.js::LIMIT`) is horgony — a használói a `const_fetch` élek
        let constants: Vec<Method> = if definitions.is_empty() {
            self.constant_definitions(file_graph)
        } else {
            Vec::new()
        };
        let definitions: Vec<&Method> = if constants.is_empty() {
            definitions
        } else {
            constants.iter().collect()
        };
        // se metódus, se konstans: a fájl osztályának mezője (`Order.php::status`) — az írói és azok hívói
        if definitions.is_empty()
            && let Some(target) = FieldTarget::in_file(file_graph, &self.method)
            && let Some(text) = self.field_report(root, graph, &target)?
        {
            return Ok(text);
        }
        if definitions.is_empty() {
            return Err(CallgraphError::Usage(tf!(
                "No such method: {}::{} (see --format outline for the file's full list)",
                "Nincs ilyen metódus: {}::{} (lásd: --format outline a fájl teljes listájához)",
                self.file.display(),
                self.method
            )));
        }
        let lang = crate::i18n::lang();
        let shown_from = self.shown_from(root);
        // puszta név több konténerben: a jelöltek listája (nem egy önkényesen választott definíció)
        if let Some(listing) = self.candidates(&shown_from, &key, file_graph, &definitions, lang) {
            return Ok(listing);
        }
        let range = |file: &str, container: Option<&str>, name: &str| {
            graph.method_range(file, container, name)
        };
        let shorten = |file: &str, target: &str| -> Option<usize> {
            let short = crate::query::format::short_php_target(graph.slim_graph(file)?, target)?;
            Some(target.len() - short.len())
        };
        let _render = crate::timing::span("render");
        let mut text = String::new();
        for method in definitions {
            let found = graph
                .caller_index()
                .definition_callers(&key, file_graph, method, self.depth)?;
            // a hívás-sorok a projekt-gráfból (a fájlok újraolvasása nélkül)
            let mut source = SourceLines::default();
            for row in found
                .certain
                .iter()
                .chain(&found.probable)
                .chain(&found.uncertain)
            {
                if let Some(snippets) = graph.snippets(&row.file) {
                    source.remember(&row.file, snippets);
                }
            }
            text.push_str(&render(&View {
                root: &shown_from,
                file: &key,
                method,
                depth: self.depth,
                found: &found,
                range: &range,
                shorten: &shorten,
                source: &source,
                lang,
            }));
        }
        let limit = crate::query::OutputLimit::from_env(self.full);
        Ok(capped(text, limit.limit, limit.full, lang))
    }

    /// A kiírt utak alapja (a gráf kulcsai a gyökérhez fűzött utak maradnak).
    fn shown_from(&self, root: &Path) -> PathBuf {
        if self.project.is_some() && !self.located {
            root.to_path_buf()
        } else {
            display_base(root)
        }
    }

    /// Ha a szelektor puszta név (konténer és sor nélkül) és a fájlban több konténer definiál ilyet: a jelöltek
    /// listája a pontos szelektorukkal. Egyértelmű kérésnél `None`.
    fn candidates(
        &self,
        root: &Path,
        key: &str,
        graph: &FileGraph,
        definitions: &[&Method],
        lang: Lang,
    ) -> Option<String> {
        let wanted = Wanted::parse(&self.method);
        let first = definitions.first()?;
        let several = definitions
            .iter()
            .any(|method| method.container != first.container);
        if wanted.container.is_some() || wanted.line.is_some() || !several {
            return None;
        }
        let count = definitions.len();
        let file = relative(root, key);
        let name = wanted.name;
        let mut out = tfl!(
            lang,
            "⚠ {count} definitions named {name} in {file} — pick one: callers <file>::<selector>\n",
            "⚠ {count} {name} nevű definíció van itt: {file} — válassz: callers <fájl>::<szelektor>\n"
        );
        for method in definitions {
            let plain = plain_name(&method.name);
            // azonos konténerben több ilyen nevű: a sor választ
            let twins = definitions
                .iter()
                .filter(|other| {
                    other.container == method.container && plain_name(&other.name) == plain
                })
                .count();
            let selector = match method.container.as_deref() {
                Some(container) if twins > 1 => {
                    format!("{}::{plain}@L{}", plain_name(container), method.line)
                }
                Some(container) => format!("{}::{plain}", plain_name(container)),
                None => format!("{plain}@L{}", method.line),
            };
            writeln!(
                out,
                "  {selector}  L{}-{}  [{}]",
                method.line,
                method.end_line.unwrap_or(method.line),
                facts(graph, method)
            )
            .unwrap();
        }
        Some(out)
    }
}

/// A projekt-gráf megnyitása és naprakészre hozása a hívó-indexszel együtt, majd a `run` rajta.
fn with_graph<R>(project: &Project, run: impl FnOnce(&ProjectGraph) -> Result<R>) -> Result<R> {
    let root = project.root();
    let store = ProjectStore::new(project);
    store.ensure()?;
    let analyzer = Analyzer::shared();
    let shared = crate::graph::shared(root);
    let mut guard = shared.as_ref().map(crate::graph::lock);
    let mut owned = None;
    let graph: &mut ProjectGraph = match guard.as_deref_mut() {
        Some(graph) => graph,
        None => owned.insert(ProjectGraph::open(store.dir().to_path_buf())),
    };
    // meleg MCP-ben a változatlan projekten bejárás és bélyeg-ellenőrzés nélkül
    crate::graph::project_files(graph, root, analyzer)?;
    graph.ensure_callers(analyzer)?;
    // a sikertelen mentés (csak olvasható tároló) nem akasztja meg a választ
    let _ = graph.save();
    run(graph)
}

/// Az `Osztály.mező` cél: „ki változtathatja meg” — a mező írásai (0. szint) és az író metódusok hívói.
#[derive(Debug, PartialEq, Eq)]
struct FieldTarget {
    /// A teljes névvel kért osztály névtere (`App\Models\Order.status`).
    namespace: Option<String>,
    class: String,
    field: String,
}

fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|c: char| c.is_ascii_digit())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl FieldTarget {
    /// `Order.status` vagy `App\Models\Order.status`; más alak `None`.
    fn parse(text: &str) -> Option<Self> {
        let (class, field) = text.trim().rsplit_once('.')?;
        let class = class.trim_start_matches('\\');
        let (namespace, class) = match class.rsplit_once('\\') {
            Some((namespace, class)) => (Some(namespace.to_owned()), class),
            None => (None, class),
        };
        (is_identifier(class) && is_identifier(field)).then(|| Self {
            namespace,
            class: class.to_owned(),
            field: field.to_owned(),
        })
    }

    /// A `<fájl>::<szelektor>` cél mint mező: `status`, `$status`, `Order.status`, `Order::status` — a fájl megnevezett
    /// (konténer nélkül: egyetlen) PHP-osztályán.
    fn in_file(graph: &FileGraph, selector: &str) -> Option<Self> {
        if !graph.file.to_ascii_lowercase().ends_with(".php") {
            return None;
        }
        let wanted = Wanted::parse(selector);
        let field = wanted.name.trim_start_matches('$');
        if wanted.line.is_some() || !is_identifier(field) {
            return None;
        }
        let mut classes = graph
            .containers
            .iter()
            .filter(|container| container.kind != "interface");
        let class = match wanted.container {
            Some(named) => {
                let short = named.rsplit(['\\', ':']).next().unwrap_or(named);
                classes.find(|container| container.name.eq_ignore_ascii_case(short))?
            }
            None => {
                let only = classes.next()?;
                if classes.next().is_some() {
                    return None;
                }
                only
            }
        };
        Some(Self {
            namespace: graph.namespace.clone().filter(|ns| !ns.is_empty()),
            class: class.name.clone(),
            field: field.to_owned(),
        })
    }

    /// A mező hozzáférései, ha a cél egy PHP-osztály ismert mezője (deklarált, írt vagy olvasott); különben `None`.
    fn access(&self, root: &Path) -> Option<Access> {
        let access = scan_in(root, self.namespace.as_deref(), &self.class, &self.field);
        let known = !access.classes.is_empty()
            && (access.declared.is_some() || access.write_count + access.read_count > 0);
        known.then_some(access)
    }
}

/// Egy író hely: a fájl kulcsa a gráfban, a befoglaló metódus (fájl-szintű kódnál nincs) és az írás-sorok
/// (`(sor, bizonytalan)`).
struct Writer<'g> {
    key: String,
    graph: Option<&'g FileGraph>,
    method: Option<&'g Method>,
    sites: Vec<(u32, bool)>,
}

/// Egy biztos hívó nélküli író konfigból vezérelt belépője: a `config/<név>.php` bejegyzése (`'archive' =>
/// X::class` / `'Osztály@metódus'`), és a kulcsot olvasó, dinamikusan hívó metódus (`app($class)->{$method}()`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct DynamicEntry {
    /// A konfig-fájl kulcsa a gráfban (a gyökérhez fűzött út) és a bejegyzés sora.
    config: String,
    line: u32,
    /// A bejegyzés kulcsának utolsó szegmense (`archive`).
    key: String,
    /// A dinamikusan hívó metódus: fájl-kulcs, konténer, név és a dinamikus hívás sora.
    file: String,
    container: Option<String>,
    caller: String,
    call_line: u32,
}

/// Egy biztos hívó nélküli író: a kiírt neve és a konfigból vezérelt belépői (lehet üres).
struct Orphan {
    label: String,
    entries: Vec<DynamicEntry>,
}

/// A string-literál (`workflow.actions.`) alatt van-e a teljes konfig-kulcs (`workflow.actions.archive`).
fn key_under(key: &str, literal: &str) -> bool {
    let literal = literal.trim().trim_end_matches('.');
    !literal.is_empty()
        && key
            .strip_prefix(literal)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// A `method` (a `file_graph` osztályának metódusa) konfigból vezérelt belépői: a konfig-bejegyzések, amelyek értéke
/// az osztály (`X::class` → `handle` / `__invoke`) vagy `'Osztály@metódus'`, párosítva a kulcsukat olvasó
/// (`config('workflow.actions.' . $x)`), dinamikus hívást tartalmazó metódusokkal — ugyanaz a szabály, amellyel a
/// hívási gráf (`algo::graph`, `dynamic_targets`) a találgatott élt húzza. A `config_key` a konfig relatív útjából
/// (`config/workflow.php`) gráf-kulcsot csinál.
fn dynamic_entries(
    files: &[(&str, &FileGraph)],
    configs: &[crate::uses::config::ConfigFile],
    config_key: &dyn Fn(&str) -> String,
    file_graph: &FileGraph,
    method: &Method,
) -> Vec<DynamicEntry> {
    let Some(container) = method.container.as_deref() else {
        return Vec::new();
    };
    let class = match file_graph.namespace.as_deref().filter(|ns| !ns.is_empty()) {
        Some(namespace) => format!("{namespace}\\{container}"),
        None => container.to_owned(),
    };
    let name = plain_name(&method.name);
    let mut out: Vec<DynamicEntry> = Vec::new();
    for config in configs {
        for entry in &config.entries {
            let Some((target, action)) = entry.target() else {
                continue;
            };
            let named = match action {
                Some(action) => action.eq_ignore_ascii_case(name),
                None => name == "handle" || name == "__invoke",
            };
            if !named || !target.trim_start_matches('\\').eq_ignore_ascii_case(&class) {
                continue;
            }
            let key = entry.key(&config.name);
            for &(path, other) in files {
                if !path.to_ascii_lowercase().ends_with(".php") {
                    continue;
                }
                for call in other.calls.iter().filter(|call| call.is_dynamic()) {
                    let Some(caller) = call.caller.as_deref() else {
                        continue;
                    };
                    let listed = out.iter().any(|seen| {
                        seen.line == entry.line
                            && seen.file == path
                            && seen.container == call.container
                            && seen.caller == caller
                    });
                    let reads = other.calls.iter().any(|read| {
                        read.container == call.container
                            && read.caller == call.caller
                            && crate::algo::is_config_read(read)
                    }) && other.strings.iter().any(|string| {
                        string.container == call.container
                            && string.caller == call.caller
                            && key_under(&key, &string.value)
                    });
                    if reads && !listed {
                        out.push(DynamicEntry {
                            config: config_key(&config.file),
                            line: entry.line,
                            key: entry.path.last().cloned().unwrap_or_default(),
                            file: path.to_owned(),
                            container: call.container.clone(),
                            caller: caller.to_owned(),
                            call_line: call.line,
                        });
                    }
                }
            }
        }
    }
    out
}

/// A `line` sort befoglaló (legbelső) metódus.
fn enclosing(graph: &FileGraph, line: u32) -> Option<&Method> {
    graph
        .methods
        .iter()
        .filter(|method| method.line <= line && line <= method.end_line.unwrap_or(method.line))
        .max_by_key(|method| method.line)
}

fn same_method(a: Option<&Method>, b: Option<&Method>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Több író hívóinak összevonása: egy hívási hely egyszer, a legkisebb szintjén; a név szerinti listákból kimarad,
/// ami egy másik író biztos hívója.
fn merge(found: &mut DefinitionCallers) {
    use std::collections::HashSet;
    found.certain.sort_by_key(|row| row.level);
    let mut listed = HashSet::new();
    found.certain.retain(|row| {
        listed.insert((
            row.file.clone(),
            row.line,
            row.container.clone(),
            row.caller.clone(),
            row.target.clone(),
        ))
    });
    found
        .certain
        .sort_by(|a, b| (a.level, &a.file, a.line).cmp(&(b.level, &b.file, b.line)));
    let mut taken: HashSet<(String, u32)> = found
        .certain
        .iter()
        .filter(|row| row.level == 1)
        .map(|row| (row.file.clone(), row.line))
        .collect();
    for rows in [&mut found.probable, &mut found.uncertain] {
        rows.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
        rows.retain(|row| taken.insert((row.file.clone(), row.line)));
    }
}

impl CallersOfCommand {
    /// Az `Osztály.mező` cél (üres `file`) kimenete; `None`, ha a cél nem egy PHP-osztály ismert mezője.
    fn field_text(&self) -> Result<Option<String>> {
        let Some(target) = FieldTarget::parse(&self.method) else {
            return Ok(None);
        };
        let start = self.project.clone().unwrap_or_else(|| PathBuf::from("."));
        let start = std::path::absolute(&start).unwrap_or(start);
        let project = ProjectLocator::default().locate(&start);
        // a mező-keresés a gráf előtt: a nem mező célnál (minta) az index itt nem nyílik meg
        let Some(access) = target.access(project.root()) else {
            return Ok(None);
        };
        with_graph(&project, |graph| {
            self.field_render(project.root(), graph, &target, &access)
        })
        .map(Some)
    }

    /// A mező kimenete a már nyitott gráfon; `None`, ha a cél nem ismert mező.
    fn field_report(
        &self,
        root: &Path,
        graph: &ProjectGraph,
        target: &FieldTarget,
    ) -> Result<Option<String>> {
        match target.access(root) {
            Some(access) => self.field_render(root, graph, target, &access).map(Some),
            None => Ok(None),
        }
    }

    /// 0. szint: a mező írás-helyei metódusonként; 1…N. szint: az író metódusok hívói (a route-ok belépési pontként).
    ///
    /// A bizonytalan (`?`) írás metódusának hívóit nem követi.
    fn field_render(
        &self,
        root: &Path,
        graph: &ProjectGraph,
        target: &FieldTarget,
        access: &Access,
    ) -> Result<String> {
        // a mező-keresés útjai a gyökérhez relatívak, `/` jellel: a gráf kulcsa a gyökérhez fűzött, natív út
        let key_of = |file: &str| -> String {
            let mut path = root.to_path_buf();
            path.extend(file.split('/'));
            path.to_string_lossy().into_owned()
        };
        let mut writers: Vec<Writer<'_>> = Vec::new();
        for hit in &access.writes {
            let key = key_of(&hit.file);
            let file_graph = graph.slim_graph(&key);
            for site in &hit.sites {
                let method = file_graph.and_then(|found| enclosing(found, site.line));
                let known = writers
                    .iter()
                    .position(|writer| writer.key == key && same_method(writer.method, method));
                match known {
                    Some(at) => writers[at].sites.push((site.line, site.unsure)),
                    None => writers.push(Writer {
                        key: key.clone(),
                        graph: file_graph,
                        method,
                        sites: vec![(site.line, site.unsure)],
                    }),
                }
            }
        }
        let mut found = DefinitionCallers::default();
        // az írók, akiknek nincs biztos hívójuk (konfigból / dinamikusan hívott belépési pont lehet)
        let mut orphans: Vec<Orphan> = Vec::new();
        // a konfig-fájlok és a fájl-gráfok listája csak akkor kell, ha van hívó nélküli író
        let mut configs: Option<Vec<crate::uses::config::ConfigFile>> = None;
        let mut files: Option<Vec<(&str, &FileGraph)>> = None;
        for writer in &writers {
            let (Some(file_graph), Some(method)) = (writer.graph, writer.method) else {
                continue;
            };
            if writer.sites.iter().all(|(_, unsure)| *unsure) {
                continue;
            }
            let one = graph.caller_index().definition_callers(
                &writer.key,
                file_graph,
                method,
                self.depth,
            )?;
            if !one.certain.iter().any(|row| row.level == 1) {
                let entries = dynamic_entries(
                    files.get_or_insert_with(|| graph.slim_graphs().collect()),
                    configs.get_or_insert_with(|| crate::uses::config::load_all(root)),
                    &key_of,
                    file_graph,
                    method,
                );
                orphans.push(Orphan {
                    label: qualified(method.container.as_deref(), plain_name(&method.name)),
                    entries,
                });
            }
            found.certain.extend(one.certain);
            found.probable.extend(one.probable);
            found.uncertain.extend(one.uncertain);
        }
        // a konfigból vezérelt belépő (a dinamikusan hívó metódus) hívói a 2. szinttől: találgatott láncon
        // függnek, ezért `?`-t kapnak; a név szerinti listáik nem kellenek (azok az írók hívóié)
        if self.depth >= 2 {
            let mut followed: Vec<(&str, Option<&str>, &str)> = Vec::new();
            for entry in orphans.iter().flat_map(|orphan| &orphan.entries) {
                let id = (
                    entry.file.as_str(),
                    entry.container.as_deref(),
                    entry.caller.as_str(),
                );
                if followed.contains(&id) {
                    continue;
                }
                followed.push(id);
                let Some(file_graph) = graph.slim_graph(&entry.file) else {
                    continue;
                };
                let Some(method) = file_graph.methods.iter().find(|method| {
                    method.container == entry.container && method.name == entry.caller
                }) else {
                    continue;
                };
                let one = graph.caller_index().definition_callers(
                    &entry.file,
                    file_graph,
                    method,
                    self.depth - 1,
                )?;
                found.certain.extend(one.certain.into_iter().map(|mut row| {
                    row.level += 1;
                    row.guessed = true;
                    row
                }));
            }
        }
        merge(&mut found);
        let mut source = SourceLines::default();
        for row in found
            .certain
            .iter()
            .chain(&found.probable)
            .chain(&found.uncertain)
        {
            if let Some(snippets) = graph.snippets(&row.file) {
                source.remember(&row.file, snippets);
            }
        }
        // a fejsor helye: a mező deklarációja, különben az osztályé
        let (file, line) = match (&access.declared, access.classes.first()) {
            (Some((file, line, _)), _) => (key_of(file), *line),
            (None, Some((file, line))) => (key_of(file), *line),
            (None, None) => (String::new(), 0),
        };
        // a mező metódusnak álcázva: a nézet (`View`) horgonya
        let field = Method {
            container: Some(target.class.clone()),
            name: target.field.clone(),
            line,
            end_line: Some(line),
            visibility: None,
            is_static: false,
            is_abstract: false,
            kind: Some("field".to_owned()),
            params: Vec::new(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        };
        let range = |file: &str, container: Option<&str>, name: &str| {
            graph.method_range(file, container, name)
        };
        let shorten = |file: &str, target: &str| -> Option<usize> {
            let short = crate::query::format::short_php_target(graph.slim_graph(file)?, target)?;
            Some(target.len() - short.len())
        };
        let shown_from = self.shown_from(root);
        let lang = crate::i18n::lang();
        let text = render_field(
            &View {
                root: &shown_from,
                file: &file,
                method: &field,
                depth: self.depth,
                found: &found,
                range: &range,
                shorten: &shorten,
                source: &source,
                lang,
            },
            &writers,
            &orphans,
            access.read_count,
        );
        let limit = crate::query::OutputLimit::from_env(self.full);
        Ok(capped(text, limit.limit, limit.full, lang))
    }
}

/// Az `Osztály.mező` kimenete: a mező sora, a 0. szint (írások metódusonként), utána az írók hívói szintenként
/// (hívónként egy sor, `← író` jelöléssel), végül a név szerinti (`≈` / `?`) hívók.
fn render_field(
    view: &View<'_>,
    writers: &[Writer<'_>],
    orphans: &[Orphan],
    reads: usize,
) -> String {
    let lang = view.lang;
    let label = format!(
        "{}.{}",
        view.method.container.as_deref().unwrap_or_default(),
        view.method.name
    );
    let mut out = String::new();
    writeln!(
        out,
        "{label}  {}:{}",
        relative(view.root, view.file),
        view.method.line
    )
    .unwrap();
    let total: usize = writers.iter().map(|writer| writer.sites.len()).sum();
    if total == 0 {
        out.push_str(&tfl!(
            lang,
            "  (no write found; {reads} reads: callgraph field {label})\n",
            "  (nincs írás; {reads} olvasás: callgraph field {label})\n"
        ));
        return out;
    }
    let unsure = writers
        .iter()
        .any(|writer| writer.sites.iter().any(|(_, unsure)| *unsure));
    let note = if unsure {
        pick(
            lang,
            "; ? = receiver type unknown, callers not followed",
            "; ? = a fogadó típusa ismeretlen, a hívói nincsenek követve",
        )
    } else {
        ""
    };
    out.push_str(&tfl!(
        lang,
        "== level 0 — writes ({total}{note})\n",
        "== 0. szint — írások ({total}{note})\n"
    ));
    let mark = |unsure: bool| if unsure { " ?" } else { "" };
    for writer in writers {
        let file = relative(view.root, &writer.key);
        let code = |line: u32| {
            let code = view.source.get(&writer.key, line);
            snippet::marks(lang, None, code.as_deref())
        };
        let Some(method) = writer.method else {
            for (line, unsure) in &writer.sites {
                let place = pick(lang, "top-level", "fájl-szint");
                writeln!(
                    out,
                    "  {file}:{line} ({place}){}{}",
                    mark(*unsure),
                    code(*line)
                )
                .unwrap();
            }
            continue;
        };
        writeln!(
            out,
            "  {file}  {}()  L{}-{}",
            qualified(method.container.as_deref(), plain_name(&method.name)),
            method.line,
            method.end_line.unwrap_or(method.line)
        )
        .unwrap();
        for (line, unsure) in writer.sites.iter().take(snippet::MAX_PER_METHOD) {
            writeln!(out, "    L{line}{}{}", mark(*unsure), code(*line)).unwrap();
        }
        if writer.sites.len() > snippet::MAX_PER_METHOD {
            let rest: Vec<u32> = writer.sites[snippet::MAX_PER_METHOD..]
                .iter()
                .map(|(line, _)| *line)
                .collect();
            writeln!(out, "    {}", snippet::more(lang, &rest)).unwrap();
        }
    }
    let clashing = clashing_names(&view.found.certain);
    for level in 1..=view.depth {
        let rows: Vec<&CallerRow> = view
            .found
            .certain
            .iter()
            .filter(|row| row.level == level)
            .collect();
        let what = if level == 1 {
            pick(lang, "callers of the writers", "az írók hívói")
        } else {
            pick(lang, "calls the previous level", "az előző szintet hívja")
        };
        out.push_str(&tfl!(
            lang,
            "== level {level} — {what}\n",
            "== {level}. szint — {what}\n"
        ));
        // a konfigból vezérelt belépő az 1. szint sora akkor is, ha biztos hívó nincs
        let dynamic = level == 1 && orphans.iter().any(|orphan| !orphan.entries.is_empty());
        if rows.is_empty() && !dynamic {
            out.push_str(if level == 1 {
                pick(lang, "  (no certain caller)\n", "  (nincs biztos hívó)\n")
            } else {
                pick(lang, "  (no more callers)\n", "  (nincs további hívó)\n")
            });
            break;
        }
        linked(view, rows, &clashing, &mut out);
        if level == 1 {
            orphan_lines(view, orphans, &mut out);
        }
    }
    name_only_sections(view, &mut out);
    out
}

/// A biztos hívó nélküli írók sorai az 1. szint végén: a konfigból vezérelt belépővel
/// (`  Író::m  ← ? config/workflow.php:6 archive → Dispatcher::run app/Workflow/Dispatcher.php:13 (dynamic)`), a
/// többi egy közös `no certain caller: …` sorban.
fn orphan_lines(view: &View<'_>, orphans: &[Orphan], out: &mut String) {
    let lang = view.lang;
    let dynamic = pick(lang, "dynamic", "dinamikus");
    let mut bare: Vec<&str> = Vec::new();
    for orphan in orphans {
        if orphan.entries.is_empty() {
            bare.push(&orphan.label);
        }
        for entry in &orphan.entries {
            writeln!(
                out,
                "  {}  ← ? {}:{} {} → {} {}:{} ({dynamic})",
                orphan.label,
                relative(view.root, &entry.config),
                entry.line,
                entry.key,
                qualified(entry.container.as_deref(), plain_name(&entry.caller)),
                relative(view.root, &entry.file),
                entry.call_line
            )
            .unwrap();
        }
    }
    if !bare.is_empty() {
        let list = bare.join(", ");
        out.push_str(&tfl!(
            lang,
            "  no certain caller: {list}\n",
            "  nincs biztos hívója: {list}\n"
        ));
    }
}

/// A gráf `wanted` szerinti metódusai a definíciók sorrendjében; azonos (konténer, név) egyszer.
fn matching<'g>(graph: &'g FileGraph, wanted: impl Fn(&Method) -> bool) -> Vec<&'g Method> {
    let mut found: Vec<&'g Method> = Vec::new();
    for method in &graph.methods {
        let listed = found
            .iter()
            .any(|seen| seen.container == method.container && seen.name == method.name);
        if !listed && wanted(method) {
            found.push(method);
        }
    }
    found
}

/// A teljes kimenet a kimeneti korláttal (`OutputLimit`: alapból 400 sor, `CALLGRAPH_OUT_LIMIT`; `--full`: nincs
/// korlát): a korlát fölött az első `max` sor és a szokásos levágás-sor.
fn capped(mut text: String, max: usize, full: bool, lang: Lang) -> String {
    let total = text.lines().count();
    if full || total <= max {
        return text;
    }
    text = text.lines().take(max).collect::<Vec<_>>().join("\n");
    text.push('\n');
    text.push_str(&tfl!(
        lang,
        "⚠ … truncated at {max} of {total} lines — narrow it down (a smaller --depth, <Container>::<method>) or --full\n",
        "⚠ … levágva {max} sornál, összesen {total} — szűkíts (kisebb --depth, <Konténer>::<metódus>) vagy --full\n"
    ));
    text
}

/// A definíció tényei a jelölt-listához: fajta · konténer-fajta és -név.
fn facts(graph: &FileGraph, method: &Method) -> String {
    let mut facts = vec![kind_of(method).to_owned()];
    let container_kind = method.container.as_deref().and_then(|name| {
        graph
            .containers
            .iter()
            .find(|container| container.name == name)
            .map(|container| format!("{} {name}", container.kind))
    });
    if let Some(kind) = container_kind {
        facts.push(kind);
    }
    facts.join(" · ")
}

impl Command for CallersOfCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        // üres fájl: `Osztály.mező` cél — ha nem egy PHP-osztály mezője, a szöveg minta marad (mint eddig)
        if self.file.as_os_str().is_empty() {
            return match self.field_text()? {
                Some(text) => {
                    out.write_all(text.as_bytes())?;
                    Ok(0)
                }
                None => {
                    let pattern = self.method.clone();
                    super::CallersCommand::new(pattern, self.depth, self.project.clone())
                        .run(out, _err)
                }
            };
        }
        let text = self.text()?;
        out.write_all(text.as_bytes())?;
        Ok(0)
    }
}

/// A kiírt utak alapja `--project` nélkül: a projekt-gyökér. Ha a gyökér a munkamappa alatt áll (marker nélküli projektben a
/// gyökér-keresés a fájl mappájáig jut, és az utak puszta fájlnevek lennének), a munkamappa: az utak onnan nyithatók,
/// ahonnan a parancs futott. Ha a munkamappa áll a gyökér alatt (a projekt a git-gyökér almappája, pl. `<git>/ios`,
/// jelölőfájl nélkül: a gyökér-keresés a `.git`-ig megy), szintén a munkamappa — a `show` / `locate` is onnan írja
/// az utakat (`root:` sor), így egy kimeneten belül sem keveredik a `ios/GroupChat/…` és a `GroupChat/…` alak.
fn display_base(root: &Path) -> PathBuf {
    let Ok(cwd) = std::env::current_dir() else {
        return root.to_path_buf();
    };
    // a gyökér lehet kanonikus (Windowson `\\?\C:\…`, macOS-en `/private/var/…`): a munkamappa nyers és kanonikus
    // alakja közül az számít, amelyik vele összevethető
    let canonical = cwd.canonicalize().unwrap_or_else(|_| cwd.clone());
    for candidate in [cwd, canonical] {
        let base = display_base_from(root, Some(candidate));
        if base != root {
            return base;
        }
    }
    root.to_path_buf()
}

fn display_base_from(root: &Path, cwd: Option<PathBuf>) -> PathBuf {
    match cwd {
        Some(cwd) if root != cwd && (root.starts_with(&cwd) || cwd.starts_with(root)) => cwd,
        _ => root.to_path_buf(),
    }
}

/// A gyökérhez relatív út (a gyökéren kívüli fájl változatlan).
fn relative(root: &Path, file: &str) -> String {
    let path = Path::new(file);
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Állandó szöveg a kimenet nyelvén (a `t!` párja explicit nyelvvel).
fn pick(lang: Lang, en: &'static str, hu: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::Hu => hu,
    }
}

/// `Konténer::név`, konténer nélkül csak a név (a procedurális függvény `format_price`, nem `__top__::format_price`).
fn qualified(container: Option<&str>, name: &str) -> String {
    match container {
        Some(container) => format!("{container}::{name}"),
        None => name.to_owned(),
    }
}

/// A fájl-szintű (metóduson kívüli) kód pszeudo-hívója.
const TOP_LEVEL: &str = "__top__";

/// Route-fájl-e (`routes/api.php`): a fájl-szintű „hívója” egy route-bejegyzés.
fn is_route_file(file: &str) -> bool {
    let path = Path::new(file);
    path.extension().is_some_and(|ext| ext == "php")
        && path
            .parent()
            .is_some_and(|dir| dir.components().any(|part| part.as_os_str() == "routes"))
}

/// A fájl-szintű hívó egy sora: `  routes/api.php:7 (route)  ← cél │ kód` (route-fájlon kívül `(top-level)`, az
/// osztály-szintű kódnál `(Osztály top-level)`); a `tail` a cél-jelölés (`  ← cél`) vagy üres. A hely `fájl:sor`
/// alakban áll: nincs hívó metódus, amelynek sortartománya lenne.
fn top_level_line(view: &View<'_>, row: &CallerRow, tail: &str) -> String {
    let code = view.source.get(&row.file, row.line);
    let route = row.container.is_none() && is_route_file(&row.file);
    let mark = match (&row.container, route) {
        (_, true) => "route".to_owned(),
        (Some(container), _) => {
            format!("{container} {}", pick(view.lang, "top-level", "fájl-szint"))
        }
        (None, _) => pick(view.lang, "top-level", "fájl-szint").to_owned(),
    };
    // a route-bejegyzés mindig hivatkozás: ott a `(ref)` nem áll külön
    let reference = if row.reference && !route {
        snippet::REF_MARK
    } else {
        ""
    };
    format!(
        "  {}:{} ({mark}){reference}{tail}{}\n",
        relative(view.root, &row.file),
        row.line,
        snippet::marks(view.lang, row.via.as_deref(), code.as_deref())
    )
}

/// A definíció fajtája: a metódus `kind`-ja (`fn`, `method`, `assoc`…), különben a `static` jelzőből.
fn kind_of(method: &Method) -> &str {
    match method.kind.as_deref() {
        Some(kind) if !kind.is_empty() => kind,
        _ if method.is_static => "static",
        _ if method.container.is_some() => "method",
        _ => "function",
    }
}

/// Egy hívó fejsora: `  fájl  Konténer::név()  L10-20`, a `tail` a sor vége (`  ← cél`).
fn caller_line(view: &View<'_>, row: &CallerRow, tail: &str) -> String {
    let (start, end) = (view.range)(&row.file, row.container.as_deref(), &row.caller)
        .unwrap_or((row.line, row.line));
    format!(
        "  {}  {}()  L{start}-{end}{tail}\n",
        relative(view.root, &row.file),
        qualified(row.container.as_deref(), &row.caller)
    )
}

/// Egy hívás sora: `    L25 │ kód` (hivatkozásnál `(ref)`, rokon típuson át `via Típus`).
fn site_line(view: &View<'_>, row: &CallerRow) -> String {
    let code = view.source.get(&row.file, row.line);
    format!(
        "    {}\n",
        snippet::sites_line_ref(
            view.lang,
            &[row.line],
            row.reference,
            row.via.as_deref(),
            code.as_deref()
        )
    )
}

/// Hívónként egy fejsor, alatta a hívás-sorok (legfeljebb `MAX_PER_METHOD`, a többi egy `… +N` sorban).
fn grouped(view: &View<'_>, rows: &[&CallerRow], out: &mut String) {
    let mut groups: Vec<Vec<&CallerRow>> = Vec::new();
    for &row in rows {
        match groups.iter_mut().find(|group| {
            group.first().is_some_and(|first| {
                first.file == row.file
                    && first.container == row.container
                    && first.caller == row.caller
            })
        }) {
            Some(group) => group.push(row),
            None => groups.push(vec![row]),
        }
    }
    for group in groups {
        let Some(first) = group.first() else {
            continue;
        };
        let top_level = first.caller == TOP_LEVEL;
        if !top_level {
            out.push_str(&caller_line(view, first, ""));
        }
        for row in group.iter().take(snippet::MAX_PER_METHOD) {
            if top_level {
                out.push_str(&top_level_line(view, row, ""));
            } else {
                out.push_str(&site_line(view, row));
            }
        }
        if group.len() > snippet::MAX_PER_METHOD {
            let rest: Vec<u32> = group[snippet::MAX_PER_METHOD..]
                .iter()
                .map(|row| row.line)
                .collect();
            writeln!(out, "    {}", snippet::more(view.lang, &rest)).unwrap();
        }
    }
}

/// A névteres cél osztály-része a vezető `\` nélkül (`App\Models\Order::save` → `App\Models\Order`); névtér
/// nélküli célnál `None`.
fn class_part(target: &str) -> Option<&str> {
    let class = target.split_once("::").map_or(target, |(class, _)| class);
    let class = class.trim_start_matches('\\');
    class.contains('\\').then_some(class)
}

/// Azok a rövid osztálynevek, amelyeket a hívók céljai között több különböző névteres osztály visel: ezek célja
/// teljes néven marad.
fn clashing_names(rows: &[CallerRow]) -> std::collections::HashSet<&str> {
    let mut seen: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut clashing = std::collections::HashSet::new();
    for class in rows.iter().filter_map(|row| class_part(&row.target)) {
        let short = class.rsplit('\\').next().unwrap_or(class);
        if *seen.entry(short).or_insert(class) != class {
            clashing.insert(short);
        }
    }
    clashing
}

/// A `← cél` kiírt alakja: a hívó fájlja által importált / saját névterű PHP-osztály rövid néven (`Order::save`), ha
/// a rövid név a kimenet céljai között egyetlen osztályt jelent; különben a teljes név.
fn shown_target<'t>(
    view: &View<'_>,
    row: &'t CallerRow,
    clashing: &std::collections::HashSet<&str>,
) -> &'t str {
    let short = class_part(&row.target).and_then(|class| class.rsplit('\\').next());
    match (view.shorten)(&row.file, &row.target) {
        Some(at) if short.is_some_and(|name| !clashing.contains(name)) => &row.target[at..],
        _ => &row.target,
    }
}

/// Egy definíció kimenete: a definíció sora, a biztos hívók szintenként, a bizonytalanok külön szakaszban.
fn render(view: &View<'_>) -> String {
    let method = view.method;
    // az egyedivé tevő `@L<sor>` jelölés nélkül: a sortartomány úgyis ott áll
    let label = qualified(method.container.as_deref(), plain_name(&method.name));
    let mut out = String::new();
    // a fajta csak akkor áll ott, ha nem a szokásos (`const`, `static`, `assoc`…): a konténer a címkében, a nyelv a
    // fájl kiterjesztésében úgyis ott van
    let kind = match kind_of(method) {
        "method" | "function" | "fn" => String::new(),
        other => format!("  [{other}]"),
    };
    writeln!(
        out,
        "{}  {label}()  L{}-{}{kind}",
        relative(view.root, view.file),
        method.line,
        method.end_line.unwrap_or(method.line)
    )
    .unwrap();
    let clashing = clashing_names(&view.found.certain);
    for level in 1..=view.depth {
        let rows: Vec<&CallerRow> = view
            .found
            .certain
            .iter()
            .filter(|row| row.level == level)
            .collect();
        let lang = view.lang;
        // a cél a kimenet első sora: az 1. szint fejléce nem ismétli
        let what = if level == 1 {
            pick(lang, "direct callers", "közvetlen hívók")
        } else {
            pick(lang, "calls the previous level", "az előző szintet hívja")
        };
        out.push_str(&tfl!(
            lang,
            "== level {level} — {what}\n",
            "== {level}. szint — {what}\n"
        ));
        if rows.is_empty() {
            out.push_str(if level == 1 {
                pick(lang, "  (no certain caller)\n", "  (nincs biztos hívó)\n")
            } else {
                pick(lang, "  (no more callers)\n", "  (nincs további hívó)\n")
            });
            break;
        }
        if level == 1 {
            grouped(view, &rows, &mut out);
            continue;
        }
        linked(view, rows, &clashing, &mut out);
    }
    name_only_sections(view, &mut out);
    out
}

/// Hívónként és célonként egy sor: az első (legkisebb sorú) hívás, `← cél` jelöléssel (a 2. szinttől, és a mező
/// íróinak hívóinál minden szinten).
fn linked(
    view: &View<'_>,
    mut rows: Vec<&CallerRow>,
    clashing: &std::collections::HashSet<&str>,
    out: &mut String,
) {
    rows.sort_by(|a, b| {
        (&a.file, &a.container, &a.caller, a.line).cmp(&(&b.file, &b.container, &b.caller, b.line))
    });
    let mut listed = std::collections::HashSet::new();
    rows.retain(|row| {
        listed.insert((
            row.file.as_str(),
            row.container.as_deref(),
            row.caller.as_str(),
            row.target.as_str(),
        ))
    });
    for row in rows {
        // bizonytalan lépésen (sablon-URI-s HTTP-link, konfigból vezérelt dinamikus hívás) függő sor: `?`
        let unsure = if row.guessed { " ?" } else { "" };
        let tail = format!("  ← {}{unsure}", shown_target(view, row, clashing));
        if row.caller == TOP_LEVEL {
            out.push_str(&top_level_line(view, row, &tail));
            continue;
        }
        out.push_str(&caller_line(view, row, &tail));
        out.push_str(&site_line(view, row));
    }
}

/// A név szerint illeszkedő hívók két szakasza: a valószínűek (`≈`), utána a bizonytalanok (`?`).
fn name_only_sections(view: &View<'_>, out: &mut String) {
    if !view.found.probable.is_empty() {
        out.push_str(pick(
            view.lang,
            "== probable (≈) — name match: one declaring class or a variable named after it\n",
            "== valószínű (≈) — név szerinti egyezés: egy deklaráló osztály vagy róla elnevezett változó\n",
        ));
        let rows: Vec<&CallerRow> = view.found.probable.iter().collect();
        grouped(view, &rows, out);
    }
    if !view.found.uncertain.is_empty() {
        out.push_str(pick(
            view.lang,
            "== uncertain (?) — name-only match, the receiver type is unknown (may be wrong)\n",
            "== bizonytalan (?) — csak név szerinti egyezés, a fogadó típusa ismeretlen (lehet hamis)\n",
        ));
        let rows: Vec<&CallerRow> = view.found.uncertain.iter().collect();
        grouped(view, &rows, out);
    }
}

/// A `modify` hívó-keresése (szignatúra-változásnál): a projekt hívó-indexéből egy definíció közvetlen, biztos hívói
/// `fájl:sor` alakban, a projekt-gyökérhez képest. Hiba (nem projekt, nem indexelt fájl) esetén üres lista: a
/// szerkesztést ez nem akasztja meg.
pub(crate) struct ProjectCallers {
    pub root: PathBuf,
}

impl crate::modify::CallerLookup for ProjectCallers {
    fn callers(&self, rel: &str, container: Option<&str>, name: &str) -> Vec<String> {
        let file = self.root.join(rel);
        let start = std::path::absolute(&file).unwrap_or(file);
        let project = ProjectLocator::default().locate(&start);
        let root = project.root().to_path_buf();
        let found = with_graph(&project, |graph| {
            let base = root.canonicalize().unwrap_or_else(|_| root.clone());
            let real = start.canonicalize().unwrap_or_else(|_| start.clone());
            let key = real
                .strip_prefix(&base)
                .map(|relative| root.join(relative))
                .unwrap_or(real)
                .to_string_lossy()
                .into_owned();
            let Some(file_graph) = graph.slim_graph(&key) else {
                return Ok(Vec::new());
            };
            let Some(method) = file_graph
                .methods
                .iter()
                .find(|m| m.name == name && m.container.as_deref() == container)
            else {
                return Ok(Vec::new());
            };
            let rows = graph
                .caller_index()
                .definition_callers(&key, file_graph, method, 1)?;
            let mut out: Vec<String> = rows
                .certain
                .iter()
                .chain(&rows.probable)
                .filter(|row| row.level == 1)
                .map(|row| {
                    // a `modify` gyökeréhez képest (a megtalált projekt-gyökér marker nélkül szűkebb is lehet)
                    let file = Path::new(&row.file);
                    let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
                    let modify_root = self
                        .root
                        .canonicalize()
                        .unwrap_or_else(|_| self.root.clone());
                    let shown = real
                        .strip_prefix(&modify_root)
                        .or_else(|_| file.strip_prefix(&self.root))
                        .or_else(|_| file.strip_prefix(&root))
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|_| row.file.clone());
                    format!("{shown}:{}", row.line)
                })
                .collect();
            out.dedup();
            Ok(out)
        });
        found.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::CallerIndex;
    use crate::lang::rs::RustBackend;

    fn graph_of(path: &str, text: &str) -> FileGraph {
        RustBackend::with_defaults()
            .analyze_source(path, text.as_bytes())
            .graph
    }

    const RANK: &str = "pub struct Role;\n\nimpl Role {\n    pub fn rank(&self) -> u8 {\n        1\n    }\n}\n\npub fn rank(files: Vec<u8>) -> Vec<u8> {\n    files\n}\n\npub fn run(files: Vec<u8>) -> Vec<u8> {\n    rank(files)\n}\n";
    const USERS: &str = "pub fn order(x: &Unknown) -> u8 {\n    x.role.rank()\n}\n\npub fn start() -> u8 {\n    let _ = crate::rank::run(Vec::new());\n    0\n}\n";

    fn output(method_at: usize, depth: usize) -> String {
        let rank = graph_of("/p/src/rank.rs", RANK);
        let users = graph_of("/p/src/users.rs", USERS);
        let index = CallerIndex::build([("/p/src/rank.rs", &rank), ("/p/src/users.rs", &users)]);
        let method = &rank.methods[method_at];
        let found = index
            .definition_callers("/p/src/rank.rs", &rank, method, depth)
            .unwrap();
        let range = |_: &str, _: Option<&str>, _: &str| -> Option<(u32, u32)> { None };
        let shorten = |_: &str, _: &str| -> Option<usize> { None };
        render(&View {
            root: Path::new("/p"),
            file: "/p/src/rank.rs",
            method,
            depth,
            found: &found,
            range: &range,
            shorten: &shorten,
            source: &SourceLines::default(),
            lang: Lang::En,
        })
    }

    fn method_named(container: &str) -> usize {
        graph_of("/p/src/rank.rs", RANK)
            .methods
            .iter()
            .position(|m| m.name == "rank" && m.container.as_deref() == Some(container))
            .unwrap()
    }

    /// A konfigból vezérelt belépő: a `config/workflow.php` bejegyzése és a kulcsot olvasó, dinamikusan hívó metódus.
    #[test]
    fn a_config_entry_pairs_the_writer_with_the_dynamic_dispatcher() {
        use crate::model::{Call, DYNAMIC_CALL, FileGraphBuilder, StringLit};
        let method = |class: &str, name: &str| Method {
            container: Some(class.to_owned()),
            name: name.to_owned(),
            line: 9,
            end_line: Some(14),
            visibility: None,
            is_static: false,
            is_abstract: false,
            kind: None,
            params: Vec::new(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        };
        let within = |call: Call, line: u32| {
            call.at(line)
                .within(Some("Dispatcher".to_owned()), Some("run".to_owned()))
        };
        let mut dispatcher = FileGraphBuilder::new("/p/app/Workflow/Dispatcher.php");
        dispatcher.namespace_if_unset(Some("App\\Workflow".to_owned()));
        dispatcher.method(method("Dispatcher", "run"));
        dispatcher.call(within(
            Call::new("func_call", "config", "external_call"),
            11,
        ));
        dispatcher.call(within(
            Call::new("method_call", "{$method}", DYNAMIC_CALL),
            13,
        ));
        dispatcher.string(StringLit {
            container: Some("Dispatcher".to_owned()),
            caller: Some("run".to_owned()),
            line: 11,
            end_line: None,
            value: "workflow.actions.".to_owned(),
            inline: false,
        });
        let dispatcher = dispatcher.build();
        let mut action = FileGraphBuilder::new("/p/app/Workflow/ArchiveAction.php");
        action.namespace_if_unset(Some("App\\Workflow".to_owned()));
        action.method(method("ArchiveAction", "handle"));
        action.method(method("ArchiveAction", "other"));
        let action = action.build();
        let config = crate::uses::config::ConfigFile::parse(
            "workflow",
            "config/workflow.php",
            "<?php\n\nreturn [\n    'actions' => [\n        'cancel' => 'App\\Services\\OrderService@cancel',\n        'archive' => \\App\\Workflow\\ArchiveAction::class,\n    ],\n];\n",
        );
        let files = [
            ("/p/app/Workflow/Dispatcher.php", &dispatcher),
            ("/p/app/Workflow/ArchiveAction.php", &action),
        ];
        let key = |file: &str| format!("/p/{file}");
        let found = dynamic_entries(
            &files,
            std::slice::from_ref(&config),
            &key,
            &action,
            &action.methods[0],
        );
        assert_eq!(
            found,
            [DynamicEntry {
                config: "/p/config/workflow.php".to_owned(),
                line: 6,
                key: "archive".to_owned(),
                file: "/p/app/Workflow/Dispatcher.php".to_owned(),
                container: Some("Dispatcher".to_owned()),
                caller: "run".to_owned(),
                call_line: 13,
            }]
        );
        // a konfig a `handle`-t (vagy `__invoke`-ot) hívja: más metódusnak nincs ilyen belépője
        assert!(dynamic_entries(&files, &[config], &key, &action, &action.methods[1]).is_empty());
        assert!(key_under("workflow.actions.archive", "workflow.actions."));
        assert!(!key_under("workflow.actions.archive", "workflow.act"));
    }

    #[test]
    fn a_free_function_lists_path_calls_and_no_dot_calls() {
        let out = output(method_named("rank"), 1);
        assert!(
            out.starts_with("src/rank.rs  rank::rank()  L9-11\n== level 1 — direct callers\n"),
            "{out}"
        );
        assert!(
            out.contains("  src/rank.rs  rank::run()  L14-14\n    L14"),
            "{out}"
        );
        // `x.role.rank()` tag-hívás: szabad függvényt nem hívhat, a bizonytalanok között sincs
        assert!(!out.contains("users.rs"), "{out}");
        assert!(!out.contains("uncertain"), "{out}");
    }

    #[test]
    fn a_method_lists_the_unknown_receiver_call_in_the_uncertain_section() {
        let out = output(method_named("Role"), 1);
        assert!(
            out.starts_with("src/rank.rs  Role::rank()  L4-6\n"),
            "{out}"
        );
        let (certain, uncertain) = out.split_once("== uncertain (?)").expect(&out);
        assert!(certain.contains("  (no certain caller)\n"), "{certain}");
        assert!(
            uncertain.contains("  src/users.rs  users::order()  L2-2\n    L2"),
            "{uncertain}"
        );
        // a puszta `rank(files)` hívás a szabad függvényé: a metódusnál nem szerepel
        assert!(!out.contains("rank::run()"), "{out}");
    }

    #[test]
    fn a_probable_caller_gets_its_own_section_before_the_uncertain_one() {
        let php = |path: &str, text: &str| {
            crate::lang::php::PhpBackend::with_defaults()
                .analyze_source(path, text.as_bytes())
                .graph
        };
        let order = php(
            "/p/app/Order.php",
            "<?php\nclass Order {\n    public function tidyUp() {}\n}\n",
        );
        let svc = php(
            "/p/app/Svc.php",
            "<?php\nclass Svc {\n    public function run($x) {\n        $x->tidyUp();\n    }\n}\n",
        );
        let index = CallerIndex::build([("/p/app/Order.php", &order), ("/p/app/Svc.php", &svc)]);
        let method = &order.methods[0];
        let found = index
            .definition_callers("/p/app/Order.php", &order, method, 1)
            .unwrap();
        let range = |_: &str, _: Option<&str>, _: &str| -> Option<(u32, u32)> { None };
        let shorten = |_: &str, _: &str| -> Option<usize> { None };
        let out = render(&View {
            root: Path::new("/p"),
            file: "/p/app/Order.php",
            method,
            depth: 1,
            found: &found,
            range: &range,
            shorten: &shorten,
            source: &SourceLines::default(),
            lang: Lang::En,
        });
        assert!(out.contains("== probable (≈) — "), "{out}");
        assert!(out.contains("app/Svc.php  Svc::run()"), "{out}");
        assert!(!out.contains("uncertain (?)"), "{out}");
    }

    #[test]
    fn a_route_or_top_level_caller_is_one_place_line() {
        let php = |path: &str, text: &str| {
            crate::lang::php::PhpBackend::with_defaults()
                .analyze_source(path, text.as_bytes())
                .graph
        };
        let helpers = php(
            "/p/lib/helpers.php",
            "<?php\n\nfunction format_price($amount)\n{\n    return $amount;\n}\n",
        );
        let page = php(
            "/p/public/invoice.php",
            "<?php\nrequire 'helpers.php';\n\necho format_price(3);\n",
        );
        let index = CallerIndex::build([
            ("/p/lib/helpers.php", &helpers),
            ("/p/public/invoice.php", &page),
        ]);
        let method = &helpers.methods[0];
        let found = index
            .definition_callers("/p/lib/helpers.php", &helpers, method, 1)
            .unwrap();
        let range = |_: &str, _: Option<&str>, _: &str| -> Option<(u32, u32)> { None };
        let shorten = |_: &str, _: &str| -> Option<usize> { None };
        let out = render(&View {
            root: Path::new("/p"),
            file: "/p/lib/helpers.php",
            method,
            depth: 1,
            found: &found,
            range: &range,
            shorten: &shorten,
            source: &SourceLines::default(),
            lang: Lang::En,
        });
        // a procedurális függvény a puszta nevén áll, a fájl-szintű hívó `fájl:sor (top-level)` — nincs `__top__`
        assert!(
            out.starts_with("lib/helpers.php  format_price()  L3-6\n== level 1 — direct callers\n"),
            "{out}"
        );
        assert!(
            out.contains("  public/invoice.php:4 (top-level)\n"),
            "{out}"
        );
        assert!(!out.contains("__top__"), "{out}");
        // route-fájl: `routes/…php`, a mappa neve szegmensre illik
        assert!(is_route_file("/p/routes/api.php"));
        assert!(is_route_file("routes/web.php"));
        assert!(!is_route_file("/p/app/routes.php"));
        assert!(!is_route_file("/p/routes/web.ts"));
    }

    #[test]
    fn the_paths_are_shown_from_the_working_folder_when_the_root_lies_below_it() {
        let cwd = std::env::current_dir().unwrap();
        // a gyökér a munkamappa alatt: az utak a munkamappától
        assert_eq!(display_base(&cwd.join("src").join("graph")), cwd);
        // a gyökér maga a munkamappa, vagy máshol van: marad
        assert_eq!(display_base(&cwd), cwd);
        let elsewhere = Path::new("/p-not-under-the-working-folder");
        assert_eq!(display_base(elsewhere), elsewhere);
        // a munkamappa a gyökér alatt (`<git>/ios`): az utak a munkamappától, mint a `show`-ban
        assert_eq!(
            display_base_from(Path::new("/repo"), Some(PathBuf::from("/repo/ios"))),
            PathBuf::from("/repo/ios")
        );
        assert_eq!(
            display_base_from(Path::new("/repo"), None),
            PathBuf::from("/repo")
        );
    }

    #[test]
    fn deeper_levels_follow_the_certain_callers() {
        let out = output(method_named("rank"), 2);
        let expected =
            "== level 2 — calls the previous level\n  src/users.rs  users::start()  L6-6  ← ";
        assert!(out.contains(expected), "{out}");
    }

    #[test]
    fn definitions_are_selected_by_name_or_container() {
        let rank = graph_of("/p/src/rank.rs", RANK);
        let of = |method: &str| {
            CallersOfCommand::new("x.rs".into(), method.into(), 1, None)
                .definitions(&rank)
                .iter()
                .map(|m| m.container.clone().unwrap_or_default())
                .collect::<Vec<_>>()
        };
        assert_eq!(of("rank"), ["Role", "rank"]);
        assert_eq!(of("Role::rank"), ["Role"]);
        assert_eq!(of("run"), ["rank"]);
        assert!(of("missing").is_empty());
    }

    #[test]
    fn the_selector_splits_into_container_name_and_line() {
        let parsed = |selector: &'static str| {
            let wanted = Wanted::parse(selector);
            (wanted.container, wanted.name, wanted.line)
        };
        assert_eq!(parsed("save"), (None, "save", None));
        assert_eq!(parsed("B::save"), (Some("B"), "save", None));
        assert_eq!(parsed("B.save"), (Some("B"), "save", None));
        assert_eq!(parsed("save@L5"), (None, "save", Some(5)));
        assert_eq!(parsed("B::save@L5"), (Some("B"), "save", Some(5)));
        assert_eq!(
            parsed("App\\Services\\Mailer::send"),
            (Some("App\\Services\\Mailer"), "send", None)
        );
        assert_eq!(parsed("a.py::free"), (Some("a.py"), "free", None));
        assert_eq!(parsed("mail@Lists"), (None, "mail@Lists", None));
    }

    /// Egy fájl gráfja a megadott (konténer, név, sor) metódusokkal, a konténerek osztályok.
    fn graph_with(namespace: Option<&str>, methods: &[(&str, &str, u32)]) -> FileGraph {
        let mut builder = crate::model::FileGraphBuilder::new("/p/a.ts");
        builder.namespace_if_unset(namespace.map(str::to_owned));
        for (container, name, line) in methods {
            builder.method(Method {
                container: Some((*container).to_owned()),
                name: (*name).to_owned(),
                line: *line,
                end_line: Some(*line),
                visibility: None,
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
        builder.build()
    }

    fn selected(graph: &FileGraph, method: &str) -> Vec<String> {
        CallersOfCommand::new("a.ts".into(), method.into(), 1, None)
            .definitions(graph)
            .iter()
            .map(|m| format!("{}::{}", m.container.as_deref().unwrap_or(""), m.name))
            .collect()
    }

    #[test]
    fn a_line_marked_definition_is_selected_by_name_container_or_line() {
        // JS / TS: a fájl második és harmadik `save` definíciója `save@L<sor>` néven áll a gráfban
        let graph = graph_with(
            None,
            &[
                ("A", "save", 2),
                ("B", "save@L5", 5),
                ("B", "run", 6),
                ("a", "save@L9", 9),
            ],
        );
        assert_eq!(
            selected(&graph, "save"),
            ["A::save", "B::save@L5", "a::save@L9"]
        );
        assert_eq!(selected(&graph, "B::save"), ["B::save@L5"]);
        assert_eq!(selected(&graph, "B.save"), ["B::save@L5"]);
        assert_eq!(selected(&graph, "save@L5"), ["B::save@L5"]);
        assert_eq!(selected(&graph, "save@L2"), ["A::save"]);
        assert_eq!(selected(&graph, "a::save"), ["a::save@L9"]);
        assert!(selected(&graph, "C::save").is_empty());
        assert!(selected(&graph, "save@L7").is_empty());
    }

    #[test]
    fn a_bare_name_in_several_containers_lists_the_candidates() {
        let graph = graph_with(
            None,
            &[("A", "save", 2), ("B", "save@L5", 5), ("B", "run", 6)],
        );
        let listing = |method: &str| {
            let command = CallersOfCommand::new("a.ts".into(), method.into(), 1, None);
            let definitions = command.definitions(&graph);
            command.candidates(Path::new("/p"), "/p/a.ts", &graph, &definitions, Lang::En)
        };
        let out = listing("save").expect("two containers define save");
        assert!(
            out.starts_with("⚠ 2 definitions named save in a.ts"),
            "{out}"
        );
        assert!(out.contains("\n  A::save  L2-2  [method]\n"), "{out}");
        assert!(out.contains("\n  B::save  L5-5  [method]\n"), "{out}");
        // egyértelmű kérés: nincs lista
        assert_eq!(listing("B::save"), None);
        assert_eq!(listing("save@L5"), None);
        assert_eq!(listing("run"), None);
    }

    #[test]
    fn a_namespaced_container_selects_the_definition() {
        let graph = graph_with(
            Some("App\\Services"),
            &[("ClientService", "delete", 10), ("Other", "delete", 20)],
        );
        let wanted = ["ClientService::delete"];
        assert_eq!(selected(&graph, "ClientService::delete"), wanted);
        assert_eq!(
            selected(&graph, "App\\Services\\ClientService::delete"),
            wanted
        );
        assert_eq!(
            selected(&graph, "\\App\\Services\\ClientService::delete"),
            wanted
        );
        assert!(selected(&graph, "App\\Models\\ClientService::delete").is_empty());
    }

    #[test]
    fn the_whole_output_is_capped_unless_full() {
        let text: String = (1..=10).map(|n| format!("line {n}\n")).collect();
        let cut = capped(text.clone(), 4, false, Lang::En);
        assert!(
            cut.starts_with("line 1\nline 2\nline 3\nline 4\n⚠ … truncated at 4 of 10 lines"),
            "{cut}"
        );
        assert_eq!(cut.lines().count(), 5, "{cut}");
        assert!(cut.contains("--full"), "{cut}");
        // `--full` és a korláton belüli kimenet: változatlan
        assert_eq!(capped(text.clone(), 4, true, Lang::En), text);
        assert_eq!(capped(text.clone(), 10, false, Lang::En), text);
    }
}
