//! `coverage` formázó: a publikus metódusok docblock-lefedettsége, és a docblock nélküliek listája; utána a
//! teszt-lefedettség a hívásgráfból (`coverage_graph.rs`: a metódusok, amelyeket egy teszt sem ér el).

use std::fmt::Write as _;

#[path = "coverage_graph.rs"]
mod graph;

use super::Formatter;
use super::selection::selected;
use crate::i18n::Lang;
use crate::query::QueryResult;

pub struct Coverage;

impl Formatter for Coverage {
    fn format(&self, rows: &[QueryResult], lang: Lang) -> String {
        render_at(rows, None, lang)
    }
}

/// A nézet; `root`: a lekérdezés projekt-gyökere (a `show` motorjáé) — nélküle a gráf-szakasz a sorok útjából
/// keresi a gyökeret.
pub(super) fn render_at(
    rows: &[QueryResult],
    root: Option<&std::path::Path>,
    lang: Lang,
) -> String {
    let mut public = Vec::new();
    for row in rows {
        let graph = selected(row);
        for m in graph
            .methods
            .iter()
            .filter(|m| m.visibility.as_deref() == Some("public"))
        {
            public.push((graph.file.clone(), m.name.clone(), m.doc.is_some()));
        }
    }
    let total = public.len();
    let documented = public.iter().filter(|(_, _, doc)| *doc).count();
    let mut out = ltf!(
        lang,
        "coverage: {documented}/{total}",
        "lefedettség: {documented}/{total}"
    );
    if let Some(percent) = (documented * 100).checked_div(total) {
        write!(out, " ({percent}%)").unwrap();
    }
    out.push_str("\n\n");
    if total > documented {
        out.push_str(lang.pick(
            "public methods WITHOUT a docblock:\n",
            "docblock NÉLKÜLI publikus metódusok:\n",
        ));
        for (file, name, _) in public.iter().filter(|(_, _, doc)| !doc) {
            writeln!(out, "  {file}::{name}()").unwrap();
        }
    } else {
        out.push_str(lang.pick(
            "(all public methods documented)\n",
            "(minden publikus metódus dokumentálva)\n",
        ));
    }
    // a teszt-lefedettség: csak a lemezen lévő fájlokra (a projekt hívásgráfjából)
    let files: Vec<&str> = rows.iter().map(|row| row.graph.file.as_str()).collect();
    let section = match root {
        Some(root) => graph::section_at(root, &files, lang),
        None => graph::section(&files, lang),
    };
    if let Some(section) = section.filter(|text| !text.is_empty()) {
        out.push('\n');
        out.push_str(&section);
    }
    out
}
