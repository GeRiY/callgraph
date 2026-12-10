//! `callgraph trace <A> --to <B> [--depth N]`: hívás-út két pont között. Mindkét végpont ugyanúgy oldódik fel, mint az
//! `--effects` célja (route, `Osztály::metódus`, `fájl::metódus`), a keresés a `crate::algo::path` dolga. Ha a `B`
//! nem oldódik fel, de hatás-fajta neve (`http`, `mail`, `db write`), a célok a fajta hatásainak hívási helyei.

use std::path::Path;

use super::trace_effects::{ambiguity, with_header_notes, with_targets};
use crate::algo::{CallGraph, NodeId, effects, path};
use crate::i18n::Lang;

/// Az `from` és a `to` közötti hívás-út `depth` ugrásnyira; mindig rövid szöveg (ismeretlen végpontnál egy sor).
pub(crate) fn run(root: &Path, from: &str, to: &str, depth: usize, lang: Lang) -> String {
    let (from, to) = (from.trim(), to.trim());
    with_targets(
        root,
        &[from, to],
        &|graph, starts, rel| answer(graph, starts, (from, to), depth, rel, lang),
        &|| unknown_line(from, lang),
    )
}

fn answer(
    graph: &CallGraph,
    resolved: &[Vec<NodeId>],
    names: (&str, &str),
    depth: usize,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    let (from, to) = names;
    let (starts, targets) = (&resolved[0], &resolved[1]);
    if starts.is_empty() {
        return unknown_line(from, lang);
    }
    if targets.is_empty() {
        // a `--to` nem metódus, hanem hatás-fajta (`http`, `mail`, `db write`): út a fajta hatásainak hívási helyéig
        return match effects::parse_kind(to) {
            Some(effect) => {
                let notes: Vec<String> = ambiguity(graph, from, starts, rel)
                    .map(|found| found.note(lang))
                    .into_iter()
                    .collect();
                with_header_notes(
                    path::render_kind(graph, starts, effect, from, depth, rel, lang),
                    &notes,
                )
            }
            None => unknown_line(to, lang),
        };
    }
    if starts.iter().any(|node| targets.contains(node)) {
        return format!(
            "{}\n",
            crate::tfl!(
                lang,
                "? '{from}' and '{to}' are the same method",
                "? '{from}' és '{to}' ugyanaz a metódus"
            )
        );
    }
    let outcome = path::find_with_must(graph, starts, targets, depth);
    // több azonos rövid nevű osztály valamelyik végen: a keresés mindből indul / mindbe érkezhet, a fejléc kimondja
    let notes: Vec<String> = [(from, starts), (to, targets)]
        .into_iter()
        .filter_map(|(name, nodes)| ambiguity(graph, name, nodes, rel))
        .map(|found| found.note(lang))
        .collect();
    with_header_notes(
        path::render(graph, &outcome, (from, to), depth, rel, lang),
        &notes,
    )
}

fn unknown_line(target: &str, lang: Lang) -> String {
    let line = crate::tfl!(
        lang,
        "? unknown target '{target}' (--to needs routes, Controller::method or file::method on both ends; B may be an effect kind: http, mail, db write)",
        "? ismeretlen cél: '{target}' (a --to mindkét végén route-ot, Controller::metódust vagy fájl::metódust vár; a B hatás-fajta is lehet: http, mail, db write)"
    );
    format!("{line}\n")
}
