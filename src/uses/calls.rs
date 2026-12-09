//! A `uses` hívás-forrása `Osztály::metódus` / `Osztály.metódus` kérésnél: a projekt hívó-indexe, ugyanazzal a
//! definícióhoz horgonyzott kereséssel, mint a `callers <fájl>::<metódus>` (`CallerIndex::definition_callers`). Így a
//! hívás bizonyossága a két parancsban egyezik: a típusra feloldott hívás biztos, a név szerint valószínű `≈`, a csak
//! név szerint illeszkedő `?` — a más osztályra feloldott hívás (azonos nevű metódus, azonos rövid nevű osztály másik
//! névtérben) nem szerepel.
//!
//! Csak akkor fut (és csak akkor épít / frissít projekt-gráfot), ha a nevet a család valamelyik osztálya metódusként
//! deklarálja; mezőnél (`Order.status`) a `uses` továbbra sem nyúl a gráfhoz.

use std::path::Path;

use regex::Regex;

use super::text::snippet;
use super::{Item, Kind};
use crate::analysis::Analyzer;
use crate::field::access::Access;
use crate::field::rel_path;
use crate::graph::ProjectGraph;
use crate::index::{CallerRow, plain_name};
use crate::project::ProjectStore;

/// A valószínű (`≈`) hívás jele a környezet-szöveg végén, mint a `callers` kimenetében.
const PROBABLE: &str = " ≈";

/// Deklarálja-e a család valamelyik osztálya a `name` metódust (szöveg-keresés a család fájljaiban, osztályonként).
pub(super) fn declares_method(root: &Path, access: &Access, name: &str) -> bool {
    let (Ok(method), Ok(class)) = (
        Regex::new(&format!(r"\bfunction\s+&?\s*{}\s*\(", regex::escape(name))),
        Regex::new(
            r"^\s*(?:(?:abstract|final|readonly)\s+)*(?:class|trait|interface|enum)\s+(\w+)",
        ),
    ) else {
        return false;
    };
    access.family_files.iter().any(|file| {
        let Ok(bytes) = std::fs::read(root.join(file)) else {
            return false;
        };
        let source = String::from_utf8_lossy(&bytes);
        let mut inside = false;
        source.lines().any(|line| {
            if let Some(found) = class.captures(line) {
                inside = access.family.contains(&found[1]);
            }
            inside && method.is_match(line)
        })
    })
}

/// A család `name` metódusainak hívási helyei a hívó-indexből (`call` sorok). `None`, ha a projekt-gráf nem érhető el
/// (`CALLGRAPH_NO_GRAPH=1`, nem írható tároló), vagy a gráfban a család egyik osztálya sem definiál ilyen metódust —
/// akkor a szöveg-keresés ad hívásokat.
pub(super) fn from_index(root: &Path, access: &Access, name: &str) -> Option<Vec<Item>> {
    // gráf nélküli mód (írásvédett projekt): nem épít tárolót, a szöveg-keresés válaszol
    if std::env::var_os("CALLGRAPH_NO_GRAPH").is_some() {
        return None;
    }
    let store = ProjectStore::at_root(root);
    store.ensure().ok()?;
    let analyzer = Analyzer::shared();
    let shared = crate::graph::shared(root);
    let mut guard = shared.as_ref().map(crate::graph::lock);
    let mut owned = None;
    let graph: &mut ProjectGraph = match guard.as_deref_mut() {
        Some(graph) => graph,
        None => owned.insert(ProjectGraph::open(store.dir().to_path_buf())),
    };
    crate::graph::project_files(graph, root, analyzer).ok()?;
    graph.ensure_callers(analyzer).ok()?;
    // a sikertelen mentés (csak olvasható tároló) nem akasztja meg a választ
    let _ = graph.save();
    let graph: &ProjectGraph = graph;

    let mut items = Vec::new();
    let mut defined = false;
    for (key, file_graph) in graph.slim_graphs() {
        if !access
            .family_files
            .contains(&rel_path(root, Path::new(key)))
        {
            continue;
        }
        for method in &file_graph.methods {
            let ours = plain_name(&method.name) == name
                && method
                    .container
                    .as_deref()
                    .is_some_and(|container| access.family.contains(plain_name(container)));
            if !ours {
                continue;
            }
            defined = true;
            let Ok(found) = graph
                .caller_index()
                .definition_callers(key, file_graph, method, 1)
            else {
                continue;
            };
            let mut push = |row: &CallerRow, mark: &str, unsure: bool| {
                let code = graph
                    .snippets(&row.file)
                    .and_then(|lines| lines.iter().find(|(line, _)| *line == row.line))
                    .map(|(_, code)| snippet(code.trim()));
                let text = code.unwrap_or_else(|| match &row.container {
                    Some(container) => format!("{container}::{}", row.caller),
                    None => row.caller.clone(),
                });
                items.push(Item {
                    kind: Kind::Call,
                    file: rel_path(root, Path::new(&row.file)),
                    line: row.line,
                    text: format!("{text}{mark}"),
                    unsure,
                });
            };
            for row in found.certain.iter().filter(|row| row.level == 1) {
                push(row, "", false);
            }
            for row in &found.probable {
                push(row, PROBABLE, false);
            }
            for row in &found.uncertain {
                push(row, "", true);
            }
        }
    }
    defined.then_some(items)
}
