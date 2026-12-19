//! A PHP-closure / nyíl-függvény csomópontok az outline-ban: a befoglaló metódus (függvény, closure) alatt, vagy
//! fájl-szinten egy-egy tömör sor: `{closure@14} factory(AppointmentService::class) (AppointmentRepository $repository): AppointmentService  L14-15`.

use std::fmt::Write as _;

use super::QueryResult;
use crate::i18n::Lang;
use crate::model::{ClosureMeta, FileGraph, Method};

/// Egy hívó alatt legfeljebb ennyi closure-sor; a többi `+N more`.
const MAX_CLOSURES: usize = 10;

/// Rövid nyíl-függvény: egysoros, nem Pest-szerepű, és a hívásnak nincs literál-argumentuma
/// (`array_map(fn ($x) => $x->id, …)`): a szövegben csak a darabszáma látszik.
fn is_short(m: &Method, meta: &ClosureMeta) -> bool {
    meta.arrow
        && meta.role.is_none()
        && m.end_line.unwrap_or(m.line) == m.line
        && !meta
            .label
            .as_deref()
            .is_some_and(|label| label.contains('('))
}

/// A closure egy sora (behúzás nélkül).
fn describe(m: &Method, meta: &ClosureMeta) -> String {
    let mut s = String::new();
    if m.is_static {
        s.push_str("static ");
    }
    s.push_str(meta.short());
    if let Some(label) = &meta.label {
        let _ = write!(s, " {label}");
    }
    let _ = write!(s, " ({})", m.params.join(", "));
    if !meta.uses.is_empty() {
        let _ = write!(s, " use ({})", meta.uses.join(", "));
    }
    if let Some(ret) = &m.return_type {
        let _ = write!(s, ": {ret}");
    }
    if let Some(role) = &meta.role {
        let _ = write!(s, " [{role}]");
    }
    match m.end_line {
        Some(end) if end > m.line => {
            let _ = write!(s, "  L{}-{end}", m.line);
        }
        _ => {
            let _ = write!(s, "  L{}", m.line);
        }
    }
    s
}

/// Az `enclosing` hívó (`container` osztályában) alatti closure-ök sorai, beágyazva; a nyíl-függvény-egysorosok és
/// a `MAX_CLOSURES` feletti többlet egy-egy összegző sorba vonva.
pub(super) fn lines(
    g: &FileGraph,
    container: Option<&str>,
    enclosing: &str,
    indent: usize,
    lang: Lang,
    out: &mut String,
) {
    if g.closures.is_empty() {
        return;
    }
    let mut found: Vec<(&Method, &ClosureMeta)> = g
        .methods
        .iter()
        .filter_map(|m| Some((m, g.closure_of(m.container.as_deref(), &m.name)?)))
        .filter(|(_, meta)| meta.enclosing == enclosing && meta.container.as_deref() == container)
        .collect();
    found.sort_by_key(|(m, meta)| (m.line, meta.column));
    let (short, shown): (Vec<_>, Vec<_>) =
        found.into_iter().partition(|(m, meta)| is_short(m, meta));
    let pad = " ".repeat(indent);
    for (m, meta) in shown.iter().take(MAX_CLOSURES) {
        let _ = writeln!(out, "{pad}{}", describe(m, meta));
        lines(g, container, &meta.name, indent + 2, lang, out);
    }
    if shown.len() > MAX_CLOSURES {
        let _ = writeln!(
            out,
            "{pad}+{} {}",
            shown.len() - MAX_CLOSURES,
            lang.pick("more", "további")
        );
    }
    if !short.is_empty() {
        let _ = writeln!(
            out,
            "{pad}{} {}",
            short.len(),
            lang.pick("short closures", "rövid closure")
        );
    }
}

/// A fájl szintű closure-ök (a `functions` után; a metódus nélküli kód).
pub(super) fn file_level(row: &QueryResult, lang: Lang, out: &mut String) {
    if row.methods.is_none() {
        lines(&row.graph, None, "__top__", 2, lang, out);
    }
}
