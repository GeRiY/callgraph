//! `callgraph trace <A> --to <B> --to <C> [--depth N] [--full]`: hogyan függ össze több szimbólum. Minden szimbólum
//! ugyanúgy oldódik fel, mint a `--to` végpontjai (route, `Osztály::metódus`, `fájl::metódus`); az összekötő fa a
//! `crate::algo::connect` dolga. Itt a feloldás, az ismeretlen célok sorai és a hívás nélküli fájl-kapcsolat (közös
//! változás a git-történetben; a `CALLGRAPH_NO_COCHANGE` kikapcsolja).

use std::cell::OnceCell;
use std::path::Path;

use super::trace_effects::with_targets;
use crate::algo::{CallGraph, NodeId, connect};
use crate::cochange::CoChange;
use crate::i18n::Lang;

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
    let mut unknown: Vec<String> = Vec::new();
    let mut symbols: Vec<(&str, Vec<NodeId>)> = Vec::new();
    for (name, nodes) in names.iter().zip(resolved) {
        if nodes.is_empty() {
            unknown.push(unknown_line(name, lang));
        } else {
            symbols.push((*name, nodes.clone()));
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
    format!("{text}{}", unknown.concat())
}

fn unknown_line(target: &str, lang: Lang) -> String {
    let line = crate::tfl!(
        lang,
        "? unknown target '{target}' (skipped)",
        "? ismeretlen cél: '{target}' (kihagyva)"
    );
    format!("{line}\n")
}
