//! `callgraph trace <target> --effects [--depth N]`: milyen mellékhatásokat válthat ki a cél. A célból (route →
//! controller-akció; `Osztály::metódus`; `fájl::metódus`) kezdő metódusok lesznek, a bejárás és a besorolás a
//! `crate::algo::effects` dolga. Itt csak a cél feloldása és a projekt-gráf megszerzése van.
//!
//! A zárolási sorrend számít: a Laravel-tábla (`with_files`) előbb elkészül és elengedi a gráfot, csak utána kérjük
//! a hívásgráfot (a gráf-zár nem újrabelépő).

use std::path::Path;

use super::laravel::{Action, short_class};
use super::trace::relative;
use super::{DiskProjectFiles, Laravel};
use crate::algo::{CallGraph, NodeId, effects};
use crate::analysis::Analyzer;
use crate::i18n::Lang;
use crate::locate::ProjectSource;

/// A cél mellékhatásai `depth` hívásnyira; mindig rövid szöveg (ismeretlen célnál egy sor); `full`: minden cél minden hívási helye kiírva (a tömör alak célonként néhányat mutat, a többi
/// `+N (--full)`).
pub(crate) fn run_with(root: &Path, target: &str, depth: usize, full: bool, lang: Lang) -> String {
    let target = target.trim();
    with_targets(
        root,
        &[target],
        &|graph, starts, rel| answer(graph, &starts[0], (target, depth, full), rel, lang),
        &|| unknown_line(target, lang),
    )
}

/// A gráfra kérdező függvény: (gráf, célonkénti kezdő metódusok, útvonal-relativizáló) → kimenet.
pub(super) type Ask<'a> = &'a dyn Fn(&CallGraph, &[Vec<NodeId>], &dyn Fn(&str) -> String) -> String;

/// A célok feloldása és a hívásgráf megszerzése; az `ask` a gráfot és a célonkénti kezdő metódusokat kapja (a
/// `targets` sorrendjében, üres is lehet), a `fallback` akkor fut, ha a projekt nem olvasható. Az `--effects` és a
/// `--to` közös belépője.
pub(super) fn with_targets(
    root: &Path,
    targets: &[&str],
    ask: Ask<'_>,
    fallback: &dyn Fn() -> String,
) -> String {
    let analyzer = Analyzer::shared();
    let packages = crate::packages::open(root);
    let mut laravel = Laravel::detect(root, &packages);
    let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    // a tárolt hívásgráf olvasása a háttérben indul, amíg a tények betöltődnek
    crate::algo::project::prefetch(root);
    // a route-tábla (a route-nevekhez, URI-khoz); a hívás a gráfot is frissíti, ha nincs Laravel, akkor is
    let _ = ProjectSource::new(root, analyzer).with_files(|files| {
        if let Some(laravel) = laravel.as_mut() {
            let code = || {
                files
                    .iter()
                    .filter(|file| file.code)
                    .map(|file| (file.path, file.graph))
            };
            laravel.scan(code(), &DiskProjectFiles, false);
            laravel.load_psr4(&DiskProjectFiles);
        }
    });
    let actions: Vec<Vec<(String, String)>> = targets
        .iter()
        .map(|target| {
            laravel
                .as_ref()
                .map(|laravel| {
                    laravel
                        .find_routes(target)
                        .iter()
                        .filter_map(|route| match &route.action {
                            Action::Controller { class, method } => {
                                Some((class.clone(), method.clone()))
                            }
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    let rel =
        |path: &str| relative(Path::new(path), root, &base).unwrap_or_else(|| path.to_owned());
    let resolve = |graph: &CallGraph| -> String {
        let starts: Vec<Vec<NodeId>> = targets
            .iter()
            .zip(&actions)
            .map(|(target, actions)| find_starts(graph, actions, target))
            .collect();
        ask(graph, &starts, &rel)
    };
    with_graph(root, &resolve).unwrap_or_else(fallback)
}

/// A projekt hívásgráfja az `ask`-nak: a tárolt gráf (zár alatt), tároló nélkül a fájlokból egyszer felépítve;
/// `None`, ha a projekt nem olvasható. A hívó előtte engedje el a gráfot (a gráf-zár nem újrabelépő). A sima `trace`
/// figyelő-sorai is ezt használják.
pub(super) fn with_graph(root: &Path, ask: &dyn Fn(&CallGraph) -> String) -> Option<String> {
    let analyzer = Analyzer::shared();
    if std::env::var_os("CALLGRAPH_NO_GRAPH").is_none()
        && let Some(shared) = crate::graph::shared(root)
    {
        let mut guard = crate::graph::lock(&shared);
        if let Ok(graph) = guard.call_graph(analyzer) {
            return Some(ask(graph));
        }
    }
    // tároló nélkül (írásvédett projekt, `CALLGRAPH_NO_GRAPH=1`): a gráf egyszer, a fájlokból
    ProjectSource::new(root, analyzer)
        .with_files(|files| {
            let owned: Vec<(String, _)> = files
                .iter()
                .filter(|file| file.code)
                .map(|file| (file.path.to_string_lossy().into_owned(), file.graph))
                .collect();
            let graph = CallGraph::build(owned.iter().map(|(path, graph)| (path.as_str(), *graph)));
            ask(&graph)
        })
        .ok()
}

fn answer(
    graph: &CallGraph,
    starts: &[NodeId],
    request: (&str, usize, bool),
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    let (target, depth, full) = request;
    if starts.is_empty() {
        return unknown_line(target, lang);
    }
    let report = effects::analyze(graph, starts, depth);
    // több azonos rövid nevű osztály: mindegyikből indul a bejárás, a fejléc ezt kimondja
    let label = match ambiguity(graph, target, starts, rel) {
        Some(found) => format!("{}::{} {}", found.class, found.method, found.note(lang)),
        None => effects::start_label(graph, starts),
    };
    effects::render_full(graph, &report, &label, rel, full, lang)
}

/// Legfeljebb ennyi fájl a kétértelműség sorában, a többi `… +N`.
const MAX_AMBIGUOUS_FILES: usize = 4;

/// Egy rövid osztálynévre (`Invoice::total`) több osztály illik: a név és a definíciók fájljai (a projekthez
/// viszonyítva, a gráf sorrendjében). Mindig legalább két fájl.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ambiguity {
    pub class: String,
    pub method: String,
    pub files: Vec<String>,
}

impl Ambiguity {
    /// A fejlécbe fűzött megjegyzés: `(2 classes named Invoice)`. A darabszám legalább 2, ezért nincs egyes szám.
    pub(super) fn note(&self, lang: Lang) -> String {
        let (n, class) = (self.files.len(), &self.class);
        crate::tfl!(
            lang,
            "({n} classes named {class})",
            "({n} {class} nevű osztály)"
        )
    }

    /// Az egyetlen sor, ha a kérdés csak egy osztályra értelmes (`--budget`):
    /// `2 classes named Invoice: app/Billing/Invoice.php, app/Legacy/Invoice.php — use file::method`.
    pub(super) fn line(&self, lang: Lang) -> String {
        let (n, class) = (self.files.len(), &self.class);
        let mut files = self
            .files
            .iter()
            .take(MAX_AMBIGUOUS_FILES)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if n > MAX_AMBIGUOUS_FILES {
            files.push_str(&format!(" … +{}", n - MAX_AMBIGUOUS_FILES));
        }
        crate::tfl!(
            lang,
            "{n} classes named {class}: {files} — use file::method",
            "{n} {class} nevű osztály: {files} — a fájl::metódus alakot használd"
        )
    }
}

/// A cél kétértelmű-e: osztálynév (`Invoice::total`, fájl nélkül), amelyre a kezdő metódusok több fájl osztályaiból
/// jöttek. A route és a `fájl::metódus` cél nem az; a teljes nevű (`App\Billing\Invoice::total`) csak akkor, ha a
/// névtere egyik jelöltet sem választotta ki (pontos kulcs és a fájl útjára illő névtér híján több kezdő maradt).
pub(super) fn ambiguity(
    graph: &CallGraph,
    target: &str,
    starts: &[NodeId],
    rel: &dyn Fn(&str) -> String,
) -> Option<Ambiguity> {
    let (class, method) = split_target(target)?;
    if class.is_empty() || class.contains(['.', '/']) || starts.len() < 2 {
        return None;
    }
    let class = short_class(class);
    // a kezdők a rövid név szerinti találatok (a route-akciók nem); a fájlok a `MAX_STARTS` határ nélkül
    let all = by_class(graph, class, method);
    if !starts.iter().all(|id| all.contains(id)) {
        return None;
    }
    let mut files: Vec<String> = Vec::new();
    for &id in &all {
        let file = rel(graph.node_file(id));
        if !files.contains(&file) {
            files.push(file);
        }
    }
    (files.len() > 1).then(|| Ambiguity {
        class: class.to_owned(),
        method: method.to_owned(),
        files,
    })
}

/// A megjegyzések a kimenet első sorának végére (`path A → B  (2 hops) (2 classes named Invoice)`); üres listánál a
/// kimenet változatlan.
pub(super) fn with_header_notes(out: String, notes: &[String]) -> String {
    if notes.is_empty() {
        return out;
    }
    let (head, rest) = match out.split_once('\n') {
        Some((head, rest)) => (head, Some(rest)),
        None => (out.as_str(), None),
    };
    let mut text = format!("{head} {}", notes.join(" "));
    if let Some(rest) = rest {
        text.push('\n');
        text.push_str(rest);
    }
    text
}

/// A `Osztály::metódus` / `Osztály@metódus` / `fájl::metódus` cél két fele, körülvágva.
fn split_target(target: &str) -> Option<(&str, &str)> {
    let (left, method) = target
        .rsplit_once("::")
        .or_else(|| target.rsplit_once('@'))?;
    Some((left.trim(), method.trim()))
}

fn unknown_line(target: &str, lang: Lang) -> String {
    let line = crate::tfl!(
        lang,
        "? unknown target '{target}' (--effects needs a route, Controller::method or file::method)",
        "? ismeretlen cél: '{target}' (az --effects route-ot, Controller::metódust vagy fájl::metódust vár)"
    );
    format!("{line}\n")
}

/// A metódus definíciói az osztály rövid neve szerint.
fn by_class(graph: &CallGraph, class: &str, method: &str) -> Vec<NodeId> {
    graph
        .ids()
        .filter(|&id| {
            let node = graph.node(id);
            !node.is_leaf()
                && !node.has(crate::algo::FLAG_SYNTHETIC)
                && &*node.name == method
                && node.container.as_deref() == Some(class)
        })
        .collect()
}

/// A metódus definíciói a fájl szerint (`app/Services/X.php`, vagy a végének egy `/`-határos darabja); `method`
/// nélkül a fájl minden definíciója (Vue page / komponens: a `setup`, a függvények és a `template`). A kiterjesztés
/// nélküli cél (`Refunds/Create`, az Inertia page-neve) a fájl kiterjesztés nélküli útjára illik; a `@/` alias a
/// JS-gyökér bármely mappája lehet, ezért csak levágjuk.
fn by_file(graph: &CallGraph, file: &str, method: Option<&str>) -> Vec<NodeId> {
    let Some(method) = method else {
        return by_file_where(graph, file, &|_| true);
    };
    let exact = by_file_where(graph, file, &|name| name == method);
    if !exact.is_empty() {
        return exact;
    }
    // JS / TS: a composable belső függvénye (`useContacts.load`) a rövid nevén (`load`), ha a fájlban egyetlen ilyen van
    let suffix = format!(".{method}");
    let inner = by_file_where(graph, file, &|name| name.ends_with(&suffix));
    if inner.len() == 1 { inner } else { Vec::new() }
}

/// A `by_file` törzse: a fájl definíciói, amelyek neve a `fits` szerint illik.
fn by_file_where(graph: &CallGraph, file: &str, fits: &dyn Fn(&str) -> bool) -> Vec<NodeId> {
    // Windowson a gráf útjai `\`-esek, a cél `/`-es (vagy fordítva): mindkettőt `/`-re hozzuk
    let file = file.replace('\\', "/");
    let file = file.trim_start_matches("./").trim_start_matches("@/");
    if file.is_empty() {
        return Vec::new();
    }
    let bare = !file.rsplit('/').next().unwrap_or(file).contains('.');
    let suffix = format!("/{file}");
    graph
        .ids()
        .filter(|&id| {
            let node = graph.node(id);
            if node.is_leaf() || node.has(crate::algo::FLAG_SYNTHETIC) || !fits(&node.name) {
                return false;
            }
            let full = graph.node_file(id).replace('\\', "/");
            let path = match full.rsplit_once('.') {
                Some((stem, extension)) if bare && !extension.contains('/') => stem,
                _ => full.as_str(),
            };
            path == file || path.ends_with(&suffix)
        })
        .collect()
}

/// Fájl-alakú-e a (`::` nélküli) cél: van benne `/`, vagy betű-szám kiterjesztése (`Create.vue`, `helpers.py`).
fn is_file_target(target: &str) -> bool {
    target.contains('/')
        || target.rsplit_once('.').is_some_and(|(stem, extension)| {
            !stem.is_empty()
                && !extension.is_empty()
                && extension.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

/// Az azonosítók hozzáadása (ismétlés nélkül, a `MAX_STARTS` határig).
fn add_starts(out: &mut Vec<NodeId>, ids: Vec<NodeId>) {
    for id in ids {
        if !out.contains(&id) && out.len() < effects::MAX_STARTS {
            out.push(id);
        }
    }
}

/// A `Osztály::metódus` alakú cél két fele (a `fájl::metódus` és a `::` nélküli cél nem az); a vezető `\` nélkül.
fn class_target(target: &str) -> Option<(&str, &str)> {
    let (left, method) = split_target(target)?;
    let left = left.trim_start_matches('\\');
    (!left.is_empty() && !left.contains(['.', '/'])).then_some((left, method))
}

/// A kezdő metódusok: a route-ok akciói, különben a `Osztály::metódus` / `fájl::metódus` cél. A névteres cél pontos
/// kulcsa mindent megelőz (a route-akciók a rövid név szerint illenek, egy másik névtér azonos nevű osztályára is);
/// a rövid nevű célnál az akciók mellé a többi azonos nevű osztály is bekerül (a kétértelműség így kimondható).
pub(crate) fn find_starts(
    graph: &CallGraph,
    actions: &[(String, String)],
    target: &str,
) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::new();
    let class_target = class_target(target);
    let namespaced = class_target.filter(|(class, _)| class.contains('\\'));
    if let Some((class, method)) = namespaced
        && let Some(id) = graph.node_of(&format!("{class}::{method}"))
    {
        return vec![id];
    }
    for (class, method) in actions {
        // névteres célnál csak a pontosan ilyen nevű osztály akciója (más kis-/nagybetűvel is)
        if namespaced
            .is_some_and(|(wanted, _)| !class.trim_start_matches('\\').eq_ignore_ascii_case(wanted))
        {
            continue;
        }
        let exact = graph.node_of(&format!("{class}::{method}"));
        let ids = exact.map_or_else(
            || by_class(graph, short_class(class), method),
            |id| vec![id],
        );
        add_starts(&mut out, ids);
    }
    if !out.is_empty() {
        // rövid osztálynév: a route-akció mellett a többi azonos nevű osztály metódusa is kezdő
        if let Some((class, method)) = class_target.filter(|_| namespaced.is_none()) {
            add_starts(&mut out, by_class(graph, class, method));
        }
        return out;
    }
    // a fájl maga (`resources/js/Pages/Refunds/Create.vue`, `Refunds/Create`): a fájl minden függvénye
    if !target.contains("::") && is_file_target(target) {
        add_starts(&mut out, by_file(graph, target, None));
        if !out.is_empty() {
            return out;
        }
    }
    let Some((left, method)) = split_target(target) else {
        return out;
    };
    let ids = if left.contains(['.', '/']) {
        by_file(graph, left, Some(method))
    } else {
        // a pontos kulcs (`App\Billing\Invoice::total`; a `\App\…` és az `…@total` alak is), különben a rövid név
        // szerinti osztályok, névteres célnál a névtérhez illő fájlra szűkítve
        let key = format!("{}::{method}", left.trim_start_matches('\\'));
        graph.node_of(&key).map_or_else(
            || by_namespace(graph, left, by_class(graph, short_class(left), method)),
            |id| vec![id],
        )
    };
    add_starts(&mut out, ids);
    out
}

/// Névteres cél pontos kulcs nélkül (más kis-/nagybetű): a rövid név szerinti jelöltek közül azok, amelyek fájljának
/// útja a legtöbb névtér-taggal egyezik hátulról (`App\Billing\Invoice` ↔ `app/Billing/Invoice.php`). Névtér nélküli
/// célnál, egyetlen jelöltnél, vagy ha csak az osztálynév egyezik, a lista változatlan.
fn by_namespace(graph: &CallGraph, class: &str, ids: Vec<NodeId>) -> Vec<NodeId> {
    let wanted: Vec<String> = class
        .split('\\')
        .filter(|segment| !segment.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if wanted.len() < 2 || ids.len() < 2 {
        return ids;
    }
    let score = |id: NodeId| -> usize {
        // Windowson a gráf útjai `\`-esek
        let path = graph.node_file(id).replace('\\', "/").to_ascii_lowercase();
        let path = path
            .rsplit_once('.')
            .map_or(path.as_str(), |(stem, _)| stem);
        path.rsplit('/')
            .zip(wanted.iter().rev())
            .take_while(|(part, segment)| *part == segment.as_str())
            .count()
    };
    let best = ids.iter().map(|&id| score(id)).max().unwrap_or(0);
    if best < 2 {
        return ids;
    }
    ids.into_iter().filter(|&id| score(id) == best).collect()
}
