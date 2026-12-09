//! `callgraph trace <target> --budget [N]`: a cél módosításához kellő kontextus kb. N token alatt. A cél ugyanúgy
//! oldódik fel, mint az `--effects` és a `--to` célja (route, `Osztály::metódus`, `fájl::metódus`); az összeállítás a
//! `crate::algo::context` dolga, itt csak a célfeloldás és a forrás-olvasás van.

use std::path::Path;

use super::trace_effects::{ambiguity, with_targets};
use crate::algo::{CallGraph, NodeId, context};
use crate::i18n::Lang;

/// A cél kontextusa `budget` token alatt; mindig rövid szöveg (ismeretlen célnál egy sor).
pub(crate) fn run(root: &Path, target: &str, budget: usize, lang: Lang) -> String {
    let target = target.trim();
    with_targets(
        root,
        &[target],
        &|graph, starts, rel| answer(graph, &starts[0], root, (target, budget), rel, lang),
        &|| unknown_line(target, lang),
    )
}

fn answer(
    graph: &CallGraph,
    starts: &[NodeId],
    root: &Path,
    request: (&str, usize),
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    let (target, budget) = request;
    let Some(&start) = starts.first() else {
        return unknown_line(target, lang);
    };
    // több azonos rövid nevű osztály: a kontextus csak egyre értelmes, ezért egy sor mondja meg, melyik fájlok közül
    // kell választani (nem az elsőt adjuk szó nélkül)
    if let Some(found) = ambiguity(graph, target, starts, rel) {
        return format!("{}\n", found.line(lang));
    }
    context::build(graph, start, rel, &|path| read(root, path), budget, lang)
}

/// A fájl szövege (a gráf útja abszolút vagy a gyökérhez viszonyított; nem UTF-8 fájl veszteséges olvasással).
fn read(root: &Path, path: &str) -> Option<String> {
    let path = Path::new(path);
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let bytes = std::fs::read(full).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn unknown_line(target: &str, lang: Lang) -> String {
    let line = crate::tfl!(
        lang,
        "? unknown target '{target}' (--budget needs a route, Controller::method or file::method)",
        "? ismeretlen cél: '{target}' (a --budget route-ot, Controller::metódust vagy fájl::metódust vár)"
    );
    format!("{line}\n")
}
