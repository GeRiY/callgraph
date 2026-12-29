//! `callgraph trace <A> --to <B> --to <C> [--depth N] [--full]`: hogyan függ össze több szimbólum. Minden szimbólum
//! ugyanúgy oldódik fel, mint a `--to` végpontjai (route, `Osztály::metódus`, `fájl::metódus`); az összekötő fa a
//! `crate::algo::connect` dolga. Itt a feloldás, az ismeretlen célok sorai és a hívás nélküli fájl-kapcsolat (közös
//! változás a git-történetben; a `CALLGRAPH_NO_COCHANGE` kikapcsolja).

use std::cell::OnceCell;
use std::path::Path;

use super::trace_effects::with_targets;
use crate::algo::{CallGraph, NodeId, connect, effects};
use crate::cochange::CoChange;
use crate::i18n::Lang;

/// A hatás-fajta végpontnál felvett hordozók felső határa.
const MAX_HOLDERS: usize = 12;
/// A `targets` (legalább kettő) összekötése `depth` ugrásnyi szakaszokkal; mindig rövid szöveg.
pub(crate) fn run(root: &Path, targets: &[String], depth: usize, full: bool, lang: Lang) -> String {
    let mut names: Vec<&str> = Vec::new();
    for target in targets.iter().map(|target| target.trim()) {
        if !names.contains(&target) {
            names.push(target);
        }
    }
    with_targets(
        root,
        &names,
        &|graph, resolved, rel| answer(graph, resolved, &names, (depth, full), (root, rel), lang),
        &|| unknown_line(names[0], lang),
    )
}

fn answer(
    graph: &CallGraph,
    resolved: &[Vec<NodeId>],
    names: &[&str],
    request: (usize, bool),
    host: (&Path, &dyn Fn(&str) -> String),
    lang: Lang,
) -> String {
    let (root, rel) = host;
    // a hatás-fajta terminálok hordozói és a hatás szövege (`db write HasMany::create :51`), a szimbólum-index szerint
    let mut effect_text: Vec<(usize, Vec<(NodeId, String)>)> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut symbols: Vec<(&str, Vec<NodeId>)> = Vec::new();
    // hatás-fajta (`db write`, `http`, `mail`) a listában: a fajta hordozói (az első szimbólumból elérhetők) a fa végpontjai
    let first: Vec<NodeId> = resolved
        .iter()
        .find(|nodes| !nodes.is_empty())
        .cloned()
        .unwrap_or_default();
    for (name, nodes) in names.iter().zip(resolved) {
        if !nodes.is_empty() {
            symbols.push((*name, nodes.clone()));
        } else if let Some(effect) = effects::parse_kind(name) {
            let found: Vec<(NodeId, Vec<_>)> =
                effects::holders(graph, &first, request.0.max(1) + 1, effect)
                    .into_iter()
                    .take(MAX_HOLDERS)
                    .collect();
            let holders: Vec<NodeId> = found.iter().map(|(holder, _)| *holder).collect();
            if holders.is_empty() {
                let first_name = names[0];
                unknown.push(format!(
                    "{}\n",
                    crate::tfl!(
                        lang,
                        "? no {name} effect reachable from '{first_name}' (skipped)",
                        "? nincs elérhető {name} hatás innen: '{first_name}' (kihagyva)"
                    )
                ));
            } else {
                effect_text.push((
                    symbols.len(),
                    found
                        .iter()
                        .map(|(holder, entries)| (*holder, effects::kind_text(effect, entries)))
                        .collect(),
                ));
                symbols.push((*name, holders));
            }
        } else {
            unknown.push(unknown_hint(graph, name, lang));
        }
    }
    if symbols.len() < 2 {
        return unknown.concat();
    }
    let terminals: Vec<Vec<NodeId>> = symbols.iter().map(|(_, nodes)| nodes.clone()).collect();
    let found = connect::connect(graph, &terminals, request.0);
    // a git-történet csak akkor kell, ha marad el nem ért szimbólum
    let table: OnceCell<Option<CoChange>> = OnceCell::new();
    let links = |a: &str, b: &str| -> Option<String> {
        if a == b {
            return Some(crate::tfl!(lang, "same file", "ugyanaz a fájl"));
        }
        let table = table.get_or_init(|| CoChange::load(root)).as_ref()?;
        let (a, b) = (a.replace('\\', "/"), b.replace('\\', "/"));
        let partner = table
            .partners(&a)
            .iter()
            .find(|partner| partner.path == b)?;
        let together = partner.together;
        Some(crate::tfl!(
            lang,
            "usually changed together ({together} commits)",
            "általában együtt változik ({together} commit)"
        ))
    };
    let text = connect::render(graph, &found, &symbols, request, &links, rel, lang);
    // a hatás-fajta terminál elért hordozójának hatása: a hordozó a fában lehet a gyökér is, ott nem látszana
    let mut shown = String::new();
    for (index, holders) in &effect_text {
        let Some(&(_, node)) = found.hits.iter().find(|(i, _)| i == index) else {
            continue;
        };
        if let Some((_, line)) = holders.iter().find(|(holder, _)| *holder == node) {
            shown.push_str(&format!("⇒ {line}\n"));
        }
    }
    format!("{text}{shown}{}", unknown.concat())
}

/// Az ismeretlen név sora a legközelebbi szimbólum-nevekkel (mint a sima `trace` ismeretlen célja).
fn unknown_hint(graph: &CallGraph, target: &str, lang: Lang) -> String {
    let labels: Vec<String> = graph
        .ids()
        .filter(|&id| {
            let node = graph.node(id);
            !node.is_leaf() && !node.has(crate::algo::FLAG_SYNTHETIC)
        })
        .map(|id| effects::def_label(graph, id))
        .collect();
    let near = super::trace::closest(target, &labels);
    if near.is_empty() {
        return unknown_line(target, lang);
    }
    let list = near.join(", ");
    format!(
        "{}\n",
        crate::tfl!(
            lang,
            "? unknown target '{target}' (skipped), closest: {list}",
            "? ismeretlen cél: '{target}' (kihagyva), legközelebbi: {list}"
        )
    )
}

fn unknown_line(target: &str, lang: Lang) -> String {
    let line = crate::tfl!(
        lang,
        "? unknown target '{target}' (skipped)",
        "? ismeretlen cél: '{target}' (kihagyva)"
    );
    format!("{line}\n")
}
