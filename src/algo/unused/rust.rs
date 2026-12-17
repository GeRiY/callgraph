//! `unused` Rust-forrásra: a hívó nélküli szabad függvény, metódus és `pub(…)` / privát elem a hívásgráfból.
//!
//! Jelölt: nem teszt, nem makró, nem `main`, privát vagy korlátozott (`pub(crate)`, `pub(super)`) láthatóságú elem,
//! amelynek nincs biztos hívója nem teszt kódból. A sima `pub` elem kimarad (könyvtár-API, és a trait-implementáció
//! metódusa is `pub`: a kettő nem választható szét). Kimarad még a `#[no_mangle]` / `extern` / más attribútumos
//! (`#[tauri::command]`, `#[wasm_bindgen]` …) elem, és az, amelyre értékként (`.map(helper)`) vagy makró-argumentumban
//! hivatkoznak. A bizonyosság: `high` — semmilyen hívó; `medium` — csak bizonytalan (`?`) hívó. Halott ágat
//! (elérhetőség) nem számol.

use std::collections::HashMap;
use std::path::Path;

use super::{
    CallGraph, Certainty, Confidence, FLAG_ABSTRACT, FLAG_SYNTHETIC, FLAG_TEST, Inbound, Lang,
    Project, Row, Scope, Skipped, def_label, inbound, method_of, render,
};

/// Rust-forrásfájl-e (kiterjesztés szerint).
pub(super) fn is_rust_source(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".rs")
}

/// Van-e Rust-forrás a hatókörben.
pub(super) fn has_source(project: &Project<'_>, scope: &Scope) -> bool {
    project
        .facts
        .iter()
        .any(|(path, _)| is_rust_source(path) && scope.contains(&project.rel(path)))
}

/// Ártalmatlan attribútumok: ezek nem tesznek egy elemet belépési ponttá.
const HARMLESS: &[&str] = &[
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "inline",
    "must_use",
    "cold",
    "doc",
    "deprecated",
    "cfg",
    "cfg_attr",
    "track_caller",
    "rustfmt",
];

/// A Rust-fájlok sorai és az értékként / makró-argumentumban hivatkozott nevek.
struct Sources {
    lines: HashMap<usize, Vec<String>>,
    refs: HashMap<String, u32>,
}

fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word)
        .is_some_and(|rest| !rest.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
}

/// Egy sor azonosítói közül az értékként használtak (nem hívás, nem definíció, nem mező) számlálása.
fn count_refs(code: &str, refs: &mut HashMap<String, u32>) {
    let bytes = code.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && ident(bytes[i]) {
            i += 1;
        }
        let before = code[..start].trim_end();
        let after = code[i..].trim_start();
        let call = after.starts_with('(') || after.starts_with("::<");
        let in_macro = call
            && ["!(", "![", "!{"]
                .iter()
                .any(|open| code[..start].contains(open));
        let skip = ends_with_word(before, "fn")
            || after.starts_with('!')
            || (before.ends_with('.') && !call);
        if !skip && (!call || in_macro) {
            *refs.entry(code[start..i].to_owned()).or_default() += 1;
        }
    }
}

impl Sources {
    fn load(project: &Project<'_>) -> Sources {
        let mut sources = Sources {
            lines: HashMap::new(),
            refs: HashMap::new(),
        };
        for (at, (path, _)) in project.facts.iter().enumerate() {
            if !is_rust_source(path) {
                continue;
            }
            let path = Path::new(path);
            let Ok(text) = crate::io::read_source_lossy(path)
                .or_else(|_| crate::io::read_source_lossy(&project.root().join(path)))
            else {
                continue;
            };
            let lines: Vec<String> = text.lines().map(str::to_owned).collect();
            for line in &lines {
                if !line.trim_start().starts_with("//") {
                    count_refs(line, &mut sources.refs);
                }
            }
            sources.lines.insert(at, lines);
        }
        sources
    }

    /// Belépési pont-e attribútuma / `extern` jelzője miatt: az ok szövege.
    fn entry_attr(&self, file: usize, line: u32) -> Option<String> {
        let lines = self.lines.get(&file)?;
        let at = (line as usize).checked_sub(1)?;
        let own = lines.get(at)?;
        if own.contains("extern ") || own.contains("extern\"") {
            return Some("extern".to_owned());
        }
        let attr = |text: &str| -> Option<String> {
            let inner = text.trim().strip_prefix("#[")?;
            let name: String = inner
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            (!HARMLESS.contains(&name.as_str())).then(|| format!("#[{name}]"))
        };
        // a kezdősortól lefelé az attribútumok (ha a kezdősor az első attribútum), majd a fölötte állók
        for text in lines[at..]
            .iter()
            .take_while(|l| l.trim().starts_with("#["))
        {
            if let Some(found) = attr(text) {
                return Some(found);
            }
        }
        for text in lines[..at].iter().rev() {
            let trimmed = text.trim();
            if trimmed.starts_with("#[") {
                if let Some(found) = attr(trimmed) {
                    return Some(found);
                }
            } else if !trimmed.starts_with("//") {
                break;
            }
        }
        None
    }
}

/// A hívó nélküli (vagy csak bizonytalan hívójú) Rust elemek jelentése.
pub(super) fn report(project: &Project<'_>, scope: &Scope, lang: Lang, full: bool) -> String {
    let graph: &CallGraph = project.graph;
    let index: HashMap<&str, usize> = project
        .facts
        .iter()
        .enumerate()
        .map(|(at, (path, _))| (*path, at))
        .collect();
    let sources = Sources::load(project);
    let (mut entry, mut dynamic): (Skipped, Skipped) = (Vec::new(), Vec::new());
    let mut rows: Vec<Row> = Vec::new();
    let mut tests_only: Vec<String> = Vec::new();
    for id in graph.ids() {
        let info = graph.node(id);
        let path = graph.file(info.file);
        if info.is_leaf()
            || info.flags & (FLAG_SYNTHETIC | FLAG_TEST | FLAG_ABSTRACT) != 0
            || !is_rust_source(path)
            || !scope.contains(project.file_rel(info.file))
        {
            continue;
        }
        let Inbound { used, tests } = inbound(graph, id);
        let Some(&file) = index.get(path) else {
            continue;
        };
        let Some(method) = method_of(project.facts[file].1, info.line, &info.name) else {
            continue;
        };
        let visibility = method.visibility.as_deref().unwrap_or("private");
        let restricted = visibility == "private" || visibility.starts_with("pub(");
        if used
            || !restricted
            || &*info.name == "main"
            || matches!(method.kind.as_deref(), Some("test" | "macro_rules"))
        {
            continue;
        }
        let label = def_label(graph, id);
        if tests > 0 {
            tests_only.push(label);
            continue;
        }
        if let Some(attr) = sources.entry_attr(file, info.line) {
            entry.push((label, attr));
            continue;
        }
        if let Some(count) = sources.refs.get(&*info.name) {
            let note = crate::tfl!(
                lang,
                "referenced as a value / macro argument ×{}",
                "értékként / makró-argumentumban hivatkozott ×{}",
                count
            );
            dynamic.push((label, note));
            continue;
        }
        // csak bizonytalan (`?`) hívó: legfeljebb `medium`
        let mut doubtful = 0u32;
        for (caller, edge) in graph.callers(id) {
            if caller != id && !matches!(edge.certainty, Certainty::Certain | Certainty::Via) {
                doubtful += 1;
            }
        }
        let (confidence, why) = if doubtful > 0 {
            (
                Confidence::Medium,
                crate::tfl!(
                    lang,
                    "{}, only {} name-only callers",
                    "{}, csak {} név szerinti hívó",
                    visibility,
                    doubtful
                ),
            )
        } else {
            (Confidence::High, visibility.to_owned())
        };
        rows.push(Row {
            id: Some(id),
            class: (file, info.container.as_deref().unwrap_or("").to_owned()),
            rel: project.file_rel(info.file).to_owned(),
            whole: None,
            collapsed: false,
            private: visibility == "private",
            doubts: u32::from(doubtful > 0),
            name_only: doubtful,
            label,
            place: format!("{}:{}", project.file_rel(info.file), info.line),
            confidence,
            why,
        });
    }
    rows.sort_by(|a, b| {
        a.confidence
            .cmp(&b.confidence)
            .then_with(|| a.place.cmp(&b.place))
    });
    tests_only.sort();
    tests_only.dedup();
    render(
        &scope.label(),
        &rows,
        &tests_only,
        (entry.as_slice(), dynamic.as_slice()),
        &[],
        lang,
        full,
    )
}
