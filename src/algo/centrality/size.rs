//! A leghosszabb függvények és a mappánkénti függvény-sorösszeg (a `hotspots` mappa-nézet `--limit N` / `--full` szakasza).

use std::collections::HashMap;
use std::path::Path;

use super::{Lang, Project, Scope, Sources, cog_of, def_label};
use crate::algo::graph::{FLAG_SYNTHETIC, FLAG_TEST};

/// Az alapértelmezett sorok száma (`--limit` nélkül).
pub(super) const DEFAULT: usize = 20;
/// A mappánkénti összegzés legfeljebb ennyi mappát sorol fel.
const MAX_DIRS: usize = 8;

/// `longest functions` sorok `fájl:Lstart-end név sorok [cog:N]` alakban, utána egy `lines per directory` sor.
pub(super) fn section(project: &Project<'_>, scope: &Scope, lang: Lang, limit: usize) -> String {
    let graph = project.graph;
    let mut fns: Vec<(u32, String, String, _)> = Vec::new();
    let mut dirs: HashMap<String, (u64, u32)> = HashMap::new();
    for id in graph.ids() {
        let info = graph.node(id);
        let rel = project.file_rel(info.file);
        if info.is_leaf()
            || info.flags & (FLAG_SYNTHETIC | FLAG_TEST) != 0
            || info.end_line < info.line
            || !scope.contains(rel)
        {
            continue;
        }
        let lines = info.end_line - info.line + 1;
        let dir = Path::new(rel)
            .parent()
            .map_or_else(String::new, |dir| dir.to_string_lossy().into_owned());
        let total = dirs.entry(dir).or_default();
        total.0 += u64::from(lines);
        total.1 += 1;
        fns.push((
            lines,
            format!("{rel}:L{}-{}", info.line, info.end_line),
            def_label(graph, id),
            id,
        ));
    }
    if fns.is_empty() {
        return String::new();
    }
    fns.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let shown = fns.len().min(limit);
    let mut sources = Sources::default();
    let rows: Vec<(String, Option<usize>)> = fns
        .iter()
        .take(limit)
        .map(|(lines, place, label, id)| {
            (
                format!("{place} {label} {lines}"),
                cog_of(graph, *id, &mut sources),
            )
        })
        .collect();
    let legend = if rows.iter().any(|(_, cog)| cog.is_some()) {
        lang.pick("; cog = cognitive", "; cog = kognitív")
    } else {
        ""
    };
    let mut text = crate::tfl!(
        lang,
        "longest functions, top {} of {} (place name lines{legend})\n",
        "leghosszabb függvények, a {} leghosszabb a {}-ból (hely név sorok{legend})\n",
        shown,
        fns.len()
    );
    for (line, cog) in rows {
        text.push_str(&line);
        if let Some(cog) = cog {
            text.push_str(&format!(" cog:{cog}"));
        }
        text.push('\n');
    }
    let mut ranked: Vec<(&String, &(u64, u32))> = dirs.iter().collect();
    ranked.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(b.0)));
    let mut list: Vec<String> = ranked
        .iter()
        .take(MAX_DIRS)
        .map(|(dir, (lines, count))| {
            let name = if dir.is_empty() { "." } else { dir.as_str() };
            format!("{name} {lines} ({count})")
        })
        .collect();
    if ranked.len() > MAX_DIRS {
        list.push(crate::tfl!(
            lang,
            "+{} more",
            "+{} további",
            ranked.len() - MAX_DIRS
        ));
    }
    text.push_str(&crate::tfl!(
        lang,
        "function lines per directory (functions): {}\n",
        "függvény-sor mappánként (függvény): {}\n",
        list.join(" · ")
    ));
    text
}
