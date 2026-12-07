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

/// A cél mellékhatásai `depth` hívásnyira; mindig rövid szöveg (ismeretlen célnál egy sor).
pub(crate) fn run(root: &Path, target: &str, depth: usize, lang: Lang) -> String {
    let target = target.trim();
    with_targets(
        root,
        &[target],
        &|graph, starts, rel| answer(graph, &starts[0], target, depth, rel, lang),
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
    let analyzer = Analyzer::with_defaults();
    let packages = crate::packages::open(root);
    let mut laravel = Laravel::detect(root, &packages);
    let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    // a route-tábla (a route-nevekhez, URI-khoz); a hívás a gráfot is frissíti, ha nincs Laravel, akkor is
    let _ = ProjectSource::new(root, &analyzer).with_files(|files| {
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
    if std::env::var_os("CALLGRAPH_NO_GRAPH").is_none()
        && let Some(shared) = crate::graph::shared(root)
    {
        let mut guard = crate::graph::lock(&shared);
        if let Ok(graph) = guard.call_graph(&analyzer) {
            return resolve(graph);
        }
    }
    // tároló nélkül (írásvédett projekt, `CALLGRAPH_NO_GRAPH=1`): a gráf egyszer, a fájlokból
    ProjectSource::new(root, &analyzer)
        .with_files(|files| {
            let owned: Vec<(String, _)> = files
                .iter()
                .filter(|file| file.code)
                .map(|file| (file.path.to_string_lossy().into_owned(), file.graph))
                .collect();
            let graph = CallGraph::build(owned.iter().map(|(path, graph)| (path.as_str(), *graph)));
            resolve(&graph)
        })
        .unwrap_or_else(|_| fallback())
}

fn answer(
    graph: &CallGraph,
    starts: &[NodeId],
    target: &str,
    depth: usize,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    if starts.is_empty() {
        return unknown_line(target, lang);
    }
    let report = effects::analyze(graph, starts, depth);
    effects::render(
        graph,
        &report,
        &effects::start_label(graph, starts),
        rel,
        lang,
    )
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

/// A metódus definíciói a fájl szerint (`app/Services/X.php`, vagy a végének egy `/`-határos darabja).
fn by_file(graph: &CallGraph, file: &str, method: &str) -> Vec<NodeId> {
    // Windowson a gráf útjai `\`-esek, a cél `/`-es (vagy fordítva): mindkettőt `/`-re hozzuk
    let file = file.replace('\\', "/");
    let file = file.trim_start_matches("./");
    let suffix = format!("/{file}");
    graph
        .ids()
        .filter(|&id| {
            let node = graph.node(id);
            if node.is_leaf() || node.has(crate::algo::FLAG_SYNTHETIC) || &*node.name != method {
                return false;
            }
            let path = graph.node_file(id).replace('\\', "/");
            path == file || path.ends_with(&suffix)
        })
        .collect()
}

/// Az azonosítók hozzáadása (ismétlés nélkül, a `MAX_STARTS` határig).
fn add_starts(out: &mut Vec<NodeId>, ids: Vec<NodeId>) {
    for id in ids {
        if !out.contains(&id) && out.len() < effects::MAX_STARTS {
            out.push(id);
        }
    }
}

/// A kezdő metódusok: a route-ok akciói, különben a `Osztály::metódus` / `fájl::metódus` cél.
fn find_starts(graph: &CallGraph, actions: &[(String, String)], target: &str) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::new();
    for (class, method) in actions {
        let exact = graph.node_of(&format!("{class}::{method}"));
        let ids = exact.map_or_else(
            || by_class(graph, short_class(class), method),
            |id| vec![id],
        );
        add_starts(&mut out, ids);
    }
    if !out.is_empty() {
        return out;
    }
    let Some((left, method)) = target.rsplit_once("::").or_else(|| target.rsplit_once('@')) else {
        return out;
    };
    let (left, method) = (left.trim(), method.trim());
    let ids = if left.contains('.') {
        by_file(graph, left, method)
    } else {
        graph
            .node_of(target)
            .map_or_else(|| by_class(graph, short_class(left), method), |id| vec![id])
    };
    add_starts(&mut out, ids);
    out
}
