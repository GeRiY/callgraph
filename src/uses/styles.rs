//! A stíluslapok és a `.vue` / `.svelte` `<style>` blokkjainak szelektorai: a `.vue` outline `<style>` szakasza, és a
//! `css` sorok a `search kind=strings` / `uses` kimenetében; a `strings` import-út sorai (`import`) is innen jönnek.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::{Item, Kind};
use crate::field::{files_under, rel_path};
use crate::lang::js::{Sfc, SfcBlockKind};

/// A stíluslap-kiterjesztések.
const CSS_EXTS: [&str; 4] = ["css", "scss", "sass", "less"];
/// A `<style>` blokkos fájlok.
const SFC_EXTS: [&str; 2] = ["vue", "svelte"];
/// Az import-útvonalat tartalmazó (script) fájlok.
const JS_EXTS: [&str; 8] = ["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "vue"];
/// Az ennél nagyobb fájl kimarad.
const MAX_BYTES: u64 = 1_000_000;
/// Fajtánként legfeljebb ennyi `strings` sor (a `limit` / `full` írja felül).
const DEFAULT_SITES: usize = 30;
/// A `.vue` outline: blokkonként ennyi szelektor.
const OUTLINE_RULES: usize = 20;

/// `from "x"`, `import("x")`, `import "x"`, `require("x")`: az import-forrás.
pub(super) static IMPORT_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(?:from|import|require)\s*\(?\s*['"]([^'"]+)['"]"#).expect("import regex")
});

/// A szelektorok (és at-rule fejlécek nélküli szabályfejek) egy stílus-szövegben: (sor, szelektor).
/// `@media` / `@supports` / `@layer` belsejébe belép, a szabályok és a `@keyframes` belsejébe nem.
pub(crate) fn rules(css: &str, base_line: u32) -> Vec<(u32, String)> {
    let b = css.as_bytes();
    let mut out = Vec::new();
    // true: szabály-tároló (gyökér, `@media`…)
    let mut stack: Vec<bool> = Vec::new();
    let mut line = base_line;
    let mut start: Option<(usize, u32)> = None;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    line += u32::from(b[i] == b'\n');
                    i += 1;
                }
                i += 2;
            }
            b'/' if b.get(i + 1) == Some(&b'/') && (i == 0 || b[i - 1] != b':') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            q @ (b'"' | b'\'') => {
                if start.is_none() {
                    start = Some((i, line));
                }
                i += 1;
                while i < b.len() && b[i] != q && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'{' if i > 0 && b[i - 1] == b'#' => {
                // SCSS-interpoláció: nem blokk
                while i < b.len() && b[i] != b'}' {
                    i += 1;
                }
                i += 1;
            }
            b'{' => {
                let container = stack.last().copied().unwrap_or(true);
                let mut inner = false;
                if container && let Some((s, l)) = start.take() {
                    let prelude = css[s..i].split_whitespace().collect::<Vec<_>>().join(" ");
                    if let Some(at) = prelude.strip_prefix('@') {
                        let name = at
                            .split(|c: char| !(c.is_alphanumeric() || c == '-'))
                            .next()
                            .unwrap_or_default();
                        inner = matches!(
                            name,
                            "media" | "supports" | "layer" | "container" | "document" | "scope"
                        );
                    } else if !prelude.is_empty() {
                        out.push((l, prelude));
                    }
                }
                stack.push(inner);
                start = None;
                i += 1;
            }
            b'}' => {
                stack.pop();
                start = None;
                i += 1;
            }
            b';' => {
                start = None;
                i += 1;
            }
            c => {
                if start.is_none() && !c.is_ascii_whitespace() {
                    start = Some((i, line));
                }
                i += 1;
            }
        }
    }
    out
}

/// Egy `<style>` blokk: az attribútum-szöveg (a `scoped` / `lang` kijelzéséhez), a sortartomány és a szelektorok.
struct Style {
    attrs: String,
    first: u32,
    last: u32,
    rules: Vec<(u32, String)>,
}

/// Egy fájl `<style>` blokkjai (`.vue` / `.svelte`), vagy a teljes stíluslap egyetlen blokként (`.css` …).
fn styles(path: &Path, text: &str) -> Vec<Style> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if CSS_EXTS.contains(&ext) {
        return vec![Style {
            attrs: String::new(),
            first: 1,
            last: text.lines().count() as u32,
            rules: rules(text, 1),
        }];
    }
    Sfc::parse(text)
        .blocks
        .iter()
        .filter(|b| b.kind == SfcBlockKind::Style)
        .map(|b| {
            let open = text[..b.start].rfind("<style").unwrap_or(b.start);
            let attrs = text[open + "<style".len()..b.start]
                .trim_end_matches('>')
                .trim()
                .to_owned();
            Style {
                attrs,
                first: b.tag_line,
                last: b.end_line,
                rules: rules(&text[b.start..b.end], b.start_line),
            }
        })
        .collect()
}

/// A `.vue` outline `<style>` szakasza: blokkonként fejsor (`scoped`, `lang`, sortartomány) és a szelektorok.
pub(crate) fn vue_outline(text: &str) -> String {
    let mut out = String::new();
    for style in styles(Path::new("x.vue"), text) {
        let attrs = if style.attrs.is_empty() {
            String::new()
        } else {
            format!(" {}", style.attrs)
        };
        let _ = writeln!(out, "  <style{attrs}>  L{}-{}", style.first, style.last);
        for (line, selector) in style.rules.iter().take(OUTLINE_RULES) {
            let shown: String = selector.chars().take(60).collect();
            let _ = writeln!(out, "    {shown} L{line}");
        }
        if style.rules.len() > OUTLINE_RULES {
            let _ = writeln!(out, "    +{} more", style.rules.len() - OUTLINE_RULES);
        }
    }
    out
}

/// A név előfordul-e a szelektorban teljes azonosítóként (`.card` igen, `.card-box` / `.cards` nem).
fn has_whole(selector: &str, name: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    selector.match_indices(name).any(|(at, _)| {
        !selector[..at].chars().next_back().is_some_and(ident)
            && !selector[at + name.len()..]
                .chars()
                .next()
                .is_some_and(ident)
    })
}

/// A hatókörön belüli-e a (gyökér-relatív) fájl.
fn in_scope(file: &str, scope_rel: &str) -> bool {
    scope_rel.is_empty()
        || file == scope_rel
        || file
            .strip_prefix(scope_rel)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// A hatókör gyökér-relatív útja (üres: a gyökér).
fn scope_of(root: &Path, scope: &Path) -> String {
    match scope.strip_prefix(root) {
        Ok(_) => match rel_path(root, scope).as_str() {
            "." => String::new(),
            other => other.to_owned(),
        },
        Err(_) => String::new(),
    }
}

/// A `css` érintések a `uses`-hoz: a névvel (teljes azonosítóként) szereplő szelektorok.
pub(super) fn items(root: &Path, name: &str) -> Vec<Item> {
    let exts: Vec<&str> = CSS_EXTS.iter().chain(&SFC_EXTS).copied().collect();
    let mut found = Vec::new();
    for path in files_under(root, &exts) {
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        if !text.contains(name) {
            continue;
        }
        let file = rel_path(root, &path);
        for style in styles(&path, &text) {
            for (line, selector) in style.rules {
                if has_whole(&selector, name) {
                    found.push(Item {
                        kind: Kind::Css,
                        file: file.clone(),
                        line,
                        text: format!("{selector} {{"),
                        unsure: false,
                    });
                }
            }
        }
    }
    found
}

/// `search kind=strings` kiegészítése: az import-út (`import`) és a stíluslap-szelektor (`css`) sorok, amelyekben a
/// minta (kis-/nagybetű-függetlenül) szerepel. Üres, ha nincs ilyen.
pub(crate) fn strings_extra(
    root: &Path,
    scope: &Path,
    pattern: &str,
    limit: Option<usize>,
    full: bool,
) -> String {
    let scope_rel = scope_of(root, scope);
    let needle = pattern.to_lowercase();
    let mut exts: Vec<&str> = JS_EXTS.to_vec();
    exts.extend(CSS_EXTS);
    exts.push("svelte");
    let mut rows: Vec<(&'static str, String, u32, String)> = Vec::new();
    for path in files_under(root, &exts) {
        let file = rel_path(root, &path);
        if !in_scope(&file, &scope_rel)
            || std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES)
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let lower = text.to_lowercase();
        if !lower.contains(&needle) {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if JS_EXTS.contains(&ext) {
            for (index, line) in text.lines().enumerate() {
                let hit = IMPORT_PATH
                    .captures_iter(line)
                    .any(|c| c[1].to_lowercase().contains(&needle));
                if hit {
                    let shown: String = line.trim().chars().take(120).collect();
                    rows.push(("import", file.clone(), index as u32 + 1, shown));
                }
            }
        }
        if CSS_EXTS.contains(&ext) || SFC_EXTS.contains(&ext) {
            for style in styles(&path, &text) {
                for (line, selector) in style.rules {
                    if selector.to_lowercase().contains(&needle) {
                        rows.push(("css", file.clone(), line, format!("{selector} {{")));
                    }
                }
            }
        }
    }
    let cap = if full {
        usize::MAX
    } else {
        limit.unwrap_or(DEFAULT_SITES).max(1)
    };
    let mut out = String::new();
    for kind in ["import", "css"] {
        let group: Vec<_> = rows.iter().filter(|row| row.0 == kind).collect();
        for (_, file, line, text) in group.iter().take(cap) {
            let _ = writeln!(out, "{kind:<6} {file}:{line} {text}");
        }
        if group.len() > cap {
            let more = group.len() - cap;
            out.push_str(&crate::tf!(
                "       +{more} more (limit / full=true lists all)\n",
                "       +{more} további (limit / full=true: mind)\n"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_list_selectors_with_lines_and_skip_declarations_and_keyframes() {
        let css = ".card-box {\n  color: red;\n}\n/* x { */\n@media (min-width: 1px) {\n  .a, .b > i { margin: 0 }\n}\n@keyframes k {\n  from { top: 0 }\n}\n";
        let got = rules(css, 5);
        assert_eq!(
            got,
            [(5, ".card-box".to_owned()), (10, ".a, .b > i".to_owned())]
        );
    }

    #[test]
    fn vue_outline_shows_scoped_lang_and_selectors() {
        let src = "<template><div class=\"card-box\">c</div></template>\n<style scoped lang=\"scss\">\n.card-box { color: red; }\n</style>\n";
        assert_eq!(
            vue_outline(src),
            "  <style scoped lang=\"scss\">  L2-4\n    .card-box L3\n"
        );
    }

    #[test]
    fn whole_name_needs_identifier_boundaries() {
        assert!(has_whole(".card:hover", "card"));
        assert!(!has_whole(".card-box", "card"));
        assert!(!has_whole(".cards", "card"));
    }

    #[test]
    fn import_regex_takes_static_dynamic_and_require_sources() {
        for line in [
            "import Card from \"../comp/Card.vue\"",
            "const C = () => import('../comp/Card.vue')",
            "const C = require('../comp/Card.vue')",
            "export { x } from '../comp/Card.vue'",
        ] {
            assert_eq!(&IMPORT_PATH.captures(line).unwrap()[1], "../comp/Card.vue");
        }
    }
}
