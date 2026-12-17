//! `callgraph trace <fájl>::<függvény>`: egy JS / TS / Vue (vagy más nyelvű) függvény rövid szelete a hívásgráfból:
//! hová hív a projektben (a kliens-kérés a route-jával és a controller-akcióval), kik hívják, és mi a közvetlen
//! mellékhatása. A cél ugyanúgy oldódik fel, mint az `--effects` célja (`fájl::név`, a composable belső függvénye
//! `useX.load` vagy a rövid `load`, ha a fájlban egyetlen ilyen van). Csak akkor fut, ha a route / controller /
//! page / osztály feloldás nem talált semmit.

use std::path::Path;

use super::trace_effects::with_targets;
use crate::algo::{CallGraph, NodeId, effects};
use crate::i18n::Lang;

/// Egy célnál legfeljebb ennyi hívott / hívó, a többi `+N`.
const MAX_ITEMS: usize = 6;
/// Legfeljebb ennyi azonos nevű kezdő (a rövid névre több is illhet).
const MAX_FUNCTIONS: usize = 3;

/// A függvény-szelet; `None`, ha a cél nem `fájl::név` alakú vagy nem oldódik fel.
pub(super) fn run(root: &Path, target: &str, lang: Lang) -> Option<String> {
    let (left, _) = target.trim().rsplit_once("::")?;
    if !left.contains(['.', '/']) {
        return None;
    }
    let text = with_targets(
        root,
        &[target.trim()],
        &|graph, starts, rel| answer(graph, &starts[0], rel, lang),
        &String::new,
    );
    (!text.is_empty()).then_some(text)
}

fn answer(
    graph: &CallGraph,
    starts: &[NodeId],
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    for &node in starts.iter().take(MAX_FUNCTIONS) {
        let info = graph.node(node);
        lines.push(format!(
            "{} {}  {}:{}-{}",
            crate::tfl!(lang, "function", "függvény"),
            effects::def_label(graph, node),
            rel(graph.node_file(node)),
            info.line,
            info.end_line
        ));
        let calls = calls_of(graph, node, rel);
        if !calls.is_empty() {
            lines.push(format!(
                "{} {}",
                crate::tfl!(lang, "calls", "hív"),
                capped(&calls)
            ));
        }
        let callers: Vec<String> = graph
            .callers(node)
            .map(|(caller, edge)| {
                format!(
                    "{} {}:{}",
                    effects::def_label(graph, caller),
                    rel(graph.file(edge.call_site.0)),
                    edge.call_site.1
                )
            })
            .collect();
        if !callers.is_empty() {
            lines.push(format!(
                "{} {}",
                crate::tfl!(lang, "called by", "hívja"),
                capped(&callers)
            ));
        }
        if let Some(direct) = effects::direct_line(graph, node) {
            lines.push(format!(
                "{} {direct}",
                crate::tfl!(lang, "effects", "hatás")
            ));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

/// A függvény hívottjai a projektben (a levelek, vagyis a külső hívások nem): `Osztály::név :sor`; a kliens-kérés
/// a route-jával (`GET /api/contacts → ContactsApiController@index :12`). Hívási hely szerinti sorrendben, egyszer.
fn calls_of(graph: &CallGraph, node: NodeId, rel: &dyn Fn(&str) -> String) -> Vec<String> {
    let edges = graph.callees(node);
    let home = graph.node(node).file;
    let mut out: Vec<String> = Vec::new();
    for edge in edges {
        if graph.node(edge.to).is_leaf() {
            continue;
        }
        let name = if effects::is_http_wire(edge) {
            match effects::http_route_label(graph, edges, edge.call_site) {
                Some((label, _)) => label,
                None => continue,
            }
        } else {
            effects::def_label(graph, edge.to)
        };
        let at = if edge.call_site.0 == home {
            format!(":{}", edge.call_site.1)
        } else {
            format!("{}:{}", rel(graph.file(edge.call_site.0)), edge.call_site.1)
        };
        let item = format!("{name} {at}");
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// A lista az első `MAX_ITEMS` elemmel, a többi `+N`.
fn capped(items: &[String]) -> String {
    let mut text = items
        .iter()
        .take(MAX_ITEMS)
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ");
    if items.len() > MAX_ITEMS {
        text.push_str(&format!(" … +{}", items.len() - MAX_ITEMS));
    }
    text
}
