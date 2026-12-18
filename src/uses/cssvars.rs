//! A `search kind=strings` két kiegészítője (nem string-literál találatok):
//! - `--x` minta: CSS egyedi tulajdonság (custom property) — `def` (`--x: 1`, `setProperty('--x', …)`, `{ '--x': 1 }`) és
//!   `use` (`var(--x)`, `getPropertyValue('--x')`) sorok `.css` / `.scss` / `.sass` / `.less` fájlokban, `.vue` /
//!   `.svelte` / `.html` blokkjaiban és a JS / TS inline style-sztringekben;
//! - találat nélküli strings-keresés: egy sor, ha a név kulcsként / azonosítóként megvan (`uses`).

use std::fmt::Write as _;
use std::path::Path;

use crate::field::{files_under, rel_path};

/// A vizsgált kiterjesztések.
const EXTS: [&str; 15] = [
    "css", "scss", "sass", "less", "vue", "svelte", "html", "htm", "astro", "js", "jsx", "ts",
    "tsx", "mjs", "php",
];
/// Fajtánként legfeljebb ennyi sor (a `limit` / `full` írja felül).
const DEFAULT_SITES: usize = 30;
/// Az ennél nagyobb fájl (minifikált, generált) kimarad.
const MAX_BYTES: u64 = 1_000_000;

/// Egy találat fajtája: deklaráció vagy használat; `None`: a név csak szövegben (megjegyzés) szerepel.
fn classify(line: &str, at: usize, len: usize) -> Option<&'static str> {
    let before = &line[..at];
    let after = &line[at + len..];
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    if after.chars().next().is_some_and(ident) || before.chars().next_back().is_some_and(ident) {
        return None;
    }
    let quoted = before.trim_end_matches(['"', '\'', ' ']);
    if quoted.ends_with("var(") || quoted.ends_with("getPropertyValue(") {
        return Some("use");
    }
    if quoted.ends_with("setProperty(") {
        return Some("def");
    }
    if after.trim_start_matches(['"', '\'', ' ']).starts_with(':') {
        return Some("def");
    }
    None
}

/// `--x` minta: a `def` / `use` sorok fájl, sor szerint; `scope`: a hatókör (a gyökéren belüli út vagy a gyökér).
pub(crate) fn search(
    root: &Path,
    scope: &Path,
    pattern: &str,
    limit: Option<usize>,
    full: bool,
) -> String {
    let scope_rel = match scope.strip_prefix(root) {
        Ok(_) => rel_path(root, scope),
        Err(_) => String::new(),
    };
    let scope_rel = if scope_rel == "." {
        String::new()
    } else {
        scope_rel
    };
    let mut rows: Vec<(&'static str, String, usize, String)> = Vec::new();
    for path in files_under(root, &EXTS) {
        let file = rel_path(root, &path);
        let in_scope = scope_rel.is_empty()
            || file == scope_rel
            || file
                .strip_prefix(scope_rel.as_str())
                .is_some_and(|rest| rest.starts_with('/'));
        if !in_scope || std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        if !text.contains(pattern) {
            continue;
        }
        for (index, line) in text.lines().enumerate() {
            let mut from = 0;
            while let Some(found) = line[from..].find(pattern) {
                let at = from + found;
                from = at + pattern.len();
                if let Some(kind) = classify(line, at, pattern.len()) {
                    let shown: String = line.trim().chars().take(120).collect();
                    rows.push((kind, file.clone(), index + 1, shown));
                    break;
                }
            }
        }
    }
    if rows.is_empty() {
        return crate::tf!(
            "(no matches) {pattern} is not defined or used as a CSS custom property (.css / .scss / .sass / .less, <style> of .vue / .svelte, inline style strings)\n",
            "(nincs találat) a(z) {pattern} nincs CSS egyedi tulajdonságként deklarálva vagy használva (.css / .scss / .sass / .less, .vue / .svelte <style>, inline style-sztringek)\n"
        );
    }
    let count = |kind: &str| rows.iter().filter(|row| row.0 == kind).count();
    let mut out = format!("{pattern} · def {} · use {}\n", count("def"), count("use"));
    let cap = if full {
        usize::MAX
    } else {
        limit.unwrap_or(DEFAULT_SITES).max(1)
    };
    for kind in ["def", "use"] {
        let group: Vec<_> = rows.iter().filter(|row| row.0 == kind).collect();
        for (_, file, line, text) in group.iter().take(cap) {
            let _ = writeln!(out, "{kind:<4} {file}:{line} {text}");
        }
        if group.len() > cap {
            let more = group.len() - cap;
            out.push_str(&crate::tf!(
                "     +{more} more (limit / full=true lists all)\n",
                "     +{more} további (limit / full=true: mind)\n"
            ));
        }
    }
    out
}

/// Találat nélküli strings-keresés után: egy sor, ha a név kulcsként / azonosítóként megvan (üres, ha nincs).
pub(crate) fn key_hint(root: &Path, scope: &Path, pattern: &str) -> String {
    let text = super::run(root, scope, pattern, false);
    if !text.starts_with("uses ") {
        return String::new();
    }
    let count: usize = text
        .lines()
        .next()
        .unwrap_or_default()
        .split(" · ")
        .skip(1)
        .filter_map(|part| part.rsplit(' ').next()?.parse::<usize>().ok())
        .sum();
    let places: Vec<&str> = text
        .lines()
        .skip(1)
        .filter(|line| !line.starts_with(' '))
        .filter_map(|line| line.split_whitespace().nth(1))
        .take(3)
        .collect();
    if count == 0 || places.is_empty() {
        return String::new();
    }
    let places = places.join(", ");
    crate::tf!(
        "not a string literal; found as key/identifier in {count} places ({places}) → search kind=uses pattern={pattern}\n",
        "nem string-literál; kulcsként / azonosítóként {count} helyen van meg ({places}) → search kind=uses pattern={pattern}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::classify;

    #[test]
    fn classify_tells_definitions_from_uses() {
        let def = ":root { --z-modal: 100; }";
        let at = def.find("--z").unwrap();
        assert_eq!(classify(def, at, 9), Some("def"));
        let used = "z-index: var(--z-modal);";
        let at = used.find("--z").unwrap();
        assert_eq!(classify(used, at, 9), Some("use"));
        let longer = "color: var(--z-modal-x);";
        let at = longer.find("--z").unwrap();
        assert_eq!(classify(longer, at, 9), None);
        let inline = "el.style.setProperty('--z-modal', 3)";
        let at = inline.find("--z").unwrap();
        assert_eq!(classify(inline, at, 9), Some("def"));
    }
}
