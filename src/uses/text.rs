//! A `uses` szöveg-alapú forrásai: metódus-hívás (`call`), tömb- / string-kulcs (`key`), osztály-konstans (`const`),
//! metódus- és konstans-deklaráció (`def`), Blade-sablon (`tpl`). Soronkénti keresés a PHP-fájlokon (a komment-sorok
//! nélkül); a mező-hozzáférést (`read` / `write`) az AST-szkenner adja (`access`).
//!
//! `Osztály.x`-nél: a deklaráció csak az osztály családjának fájljaiban, a kulcs ott és az osztályra hivatkozó fájlokban számít; a hívás biztos, ha
//! `Osztály::x(`, a család fájljában `$this->x(` / `self::x(`, vagy a változó neve az osztályra utal (`$order->x(`), más
//! fogadón `?`. Csupasz névnél a hívás csak akkor kerül be, ha a nevet valahol metódusként deklarálják (különben
//! minden `->name(` zaj lenne). Ha az `Osztály::metódus` hívásait a hívó-index adja (`calls::from_index`), a
//! szöveg-keresés nem ad `call` sort (`index_calls`).

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use regex::Regex;

use super::{Item, Kind, Query};
use crate::field::access::{Access, names_the_class};
use crate::field::rel_path;

/// A környezet-sor legfeljebb ennyi karakter.
const SNIPPET: usize = 70;

/// A lekérdezés lefordított mintái.
struct Ctx<'a> {
    name: &'a str,
    /// `Osztály.x`: az osztály neve és a család.
    member: Option<(&'a str, &'a Access)>,
    quoted: bool,
    /// A hívásokat a hívó-index adja: itt nem keletkezik `call` sor.
    index_calls: bool,
    key: Regex,
    lit: Regex,
    method_def: Regex,
    call: Regex,
    scoped: Regex,
    const_decl: Regex,
    arrow: Regex,
    class_decl: Regex,
    word: Regex,
}

impl<'a> Ctx<'a> {
    fn new(query: &'a Query, family: Option<&'a Access>, index_calls: bool) -> Option<Self> {
        let name = query.name();
        let n = regex::escape(name);
        let re = |pattern: String| Regex::new(&pattern).ok();
        Some(Self {
            name,
            member: match (query, family) {
                (Query::Member { class, .. }, Some(access)) => Some((class.as_str(), access)),
                _ => None,
            },
            quoted: matches!(query, Query::Quoted(_)),
            index_calls,
            key: re(format!(
                r#"['"](?:[\w*]+\.)*{n}(?:\.[\w*]+)*['"]\s*=>|['"]{n}['"]\s*[,\])]|\(\s*['"]{n}['"]"#
            ))?,
            lit: re(format!(r#"'{n}'|"{n}""#))?,
            method_def: re(format!(r"\bfunction\s+&?\s*{n}\s*\("))?,
            call: re(format!(r"(?:\?->|->)\s*{n}\s*\("))?,
            scoped: re(format!(r"([\w\\]+)\s*::\s*{n}\b(\s*\()?"))?,
            const_decl: re(format!(r"\bconst\s+(?:[\w\\?|]+\s+)?{n}\s*="))?,
            word: re(format!(r"\b{n}\b"))?,
            arrow: re(format!(r"(?:\?->|->)\s*{n}\b(\s*\()?"))?,
            class_decl: re(
                r"^\s*(?:(?:abstract|final|readonly)\s+)*(?:class|trait|interface|enum)\s+(\w+)"
                    .to_owned(),
            )?,
        })
    }
}

/// A sor rövidítve (a környezet-szöveghez).
pub(super) fn snippet(trimmed: &str) -> String {
    if trimmed.chars().count() <= SNIPPET {
        return trimmed.to_owned();
    }
    let head: String = trimmed.chars().take(SNIPPET - 1).collect();
    format!("{head}…")
}

/// A `->` előtti `$változó` neve a sorban (a `at` a `->` / `?->` kezdete); `None`, ha a fogadó nem egyszerű változó.
fn receiver(line: &str, at: usize) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut end = at.min(bytes.len());
    while end > 0 && bytes[end - 1] == b' ' {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    (start > 0 && start < end && bytes[start - 1] == b'$').then(|| &line[start..end])
}

/// A `Név\Szóval` minősítő utolsó szegmense.
fn short(qualifier: &str) -> &str {
    qualifier.rsplit('\\').next().unwrap_or(qualifier)
}

/// Egy fájl érintései; a `bool`: van-e itt (az osztály családjában) `function <név>(` deklaráció.
fn scan_file(ctx: &Ctx, file: &str, source: &str) -> (Vec<Item>, bool) {
    let blade = file.ends_with(".blade.php");
    let twig = file.ends_with(".twig");
    let config = file.starts_with("config/");
    let family_file = ctx
        .member
        .is_some_and(|(_, access)| access.family_files.contains(file));
    // kulcs: a család fájljaiban és minden fájlban, ami az osztályra hivatkozik (FormRequest, controller `validate`)
    let key_file = family_file || ctx.member.is_some_and(|(class, _)| source.contains(class));
    let mut items = Vec::new();
    let mut has_method = false;
    let mut current: Option<String> = None;
    for (index, raw) in source.lines().enumerate() {
        let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !blade
            && !twig
            && (trimmed.starts_with("//")
                || trimmed.starts_with('#')
                || trimmed.starts_with('*')
                || trimmed.starts_with("/*"))
        {
            continue;
        }
        if let Some(found) = ctx.class_decl.captures(raw) {
            current = Some(found[1].to_owned());
        }
        let mut push = |kind: Kind, unsure: bool| {
            items.push(Item {
                kind,
                file: file.to_owned(),
                line,
                text: snippet(trimmed),
                unsure,
            });
        };
        if ctx.quoted {
            if ctx.lit.is_match(raw) {
                push(if config { Kind::Def } else { Kind::Key }, false);
            }
            continue;
        }
        // Twig: a `{{ }}` / `{% %}` sorban álló név (`order.status`, `status`)
        if twig {
            if (raw.contains("{{") || raw.contains("{%")) && ctx.word.is_match(raw) {
                let unsure = ctx.member.is_some_and(|(class, _)| {
                    !raw.contains(&format!("{}.", class.to_ascii_lowercase()))
                });
                push(Kind::Tpl, unsure);
            }
            continue;
        }
        // a család osztályában deklarált-e (csupasz névnél minden osztály számít)
        let own_class = match ctx.member {
            // a család fájljában: a más névterű, azonos nevű osztály (teljes névvel kért osztálynál) nem családtag
            Some((_, access)) => {
                family_file
                    && current
                        .as_deref()
                        .is_some_and(|c| access.family.contains(c))
            }
            None => true,
        };
        if (ctx.member.is_none() || key_file) && ctx.key.is_match(raw) {
            push(if config { Kind::Def } else { Kind::Key }, false);
        }
        if own_class && ctx.const_decl.is_match(raw) {
            push(Kind::Def, false);
        }
        if own_class && ctx.method_def.is_match(raw) {
            push(Kind::Def, false);
            has_method = true;
        }
        if blade {
            for found in ctx.arrow.find_iter(raw) {
                let unsure = match ctx.member {
                    Some((class, _)) => {
                        !receiver(raw, found.start()).is_some_and(|v| names_the_class(v, class))
                    }
                    None => false,
                };
                push(Kind::Tpl, unsure);
            }
            continue;
        }
        if ctx.index_calls {
            // a hívások az indexből jönnek; itt csak az osztály-konstans (`Osztály::X`) marad
            for found in ctx.scoped.captures_iter(raw) {
                if found.get(2).is_none() && scoped_is_ours(ctx, family_file, short(&found[1])) {
                    push(Kind::Const, false);
                }
            }
            continue;
        }
        for found in ctx.call.find_iter(raw) {
            let unsure = match ctx.member {
                None => false,
                Some((class, _)) => match receiver(raw, found.start()) {
                    Some("this") if family_file => false,
                    // egy másik osztály saját metódusa
                    Some("this") => continue,
                    Some(var) => !names_the_class(var, class),
                    None => true,
                },
            };
            push(Kind::Call, unsure);
        }
        for found in ctx.scoped.captures_iter(raw) {
            if !scoped_is_ours(ctx, family_file, short(&found[1])) {
                continue;
            }
            push(
                if found.get(2).is_some() {
                    Kind::Call
                } else {
                    Kind::Const
                },
                false,
            );
        }
    }
    (items, has_method)
}

/// A `Minősítő::név` minősítője a kért osztályé-e: az osztály, a család tagja, vagy a család fájljában `self` /
/// `static` / `parent`. Csupasz névnél minden minősítő számít.
fn scoped_is_ours(ctx: &Ctx, family_file: bool, qualifier: &str) -> bool {
    let Some((class, access)) = ctx.member else {
        return true;
    };
    let own = matches!(
        qualifier.to_ascii_lowercase().as_str(),
        "self" | "static" | "parent"
    ) && family_file;
    own || qualifier == class || access.family.contains(qualifier)
}

/// A `files` (a `root`-hoz képest) érintései; a hívások csak akkor maradnak, ha a név metódusként deklarált.
/// `index_calls`: a hívásokat a hívó-index adja, a szöveg-keresés nem ad `call` sort.
pub(super) fn scan(
    root: &Path,
    files: &[PathBuf],
    query: &Query,
    family: Option<&Access>,
    index_calls: bool,
) -> Vec<Item> {
    let Some(ctx) = Ctx::new(query, family, index_calls) else {
        return Vec::new();
    };
    let scanned: Vec<(Vec<Item>, bool)> = files
        .par_iter()
        .filter_map(|path| {
            let bytes = std::fs::read(path).ok()?;
            let source = String::from_utf8_lossy(&bytes);
            if !source.contains(ctx.name) {
                return None;
            }
            Some(scan_file(&ctx, &rel_path(root, path), &source))
        })
        .collect();
    let any_method = scanned.iter().any(|(_, method)| *method);
    scanned
        .into_iter()
        .flat_map(|(items, _)| items)
        .filter(|item| item.kind != Kind::Call || any_method)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receiver_is_the_variable_before_the_arrow() {
        let line = "echo $order ->total(); $a->b->c();";
        assert_eq!(receiver(line, line.find("->total").unwrap()), Some("order"));
        assert_eq!(receiver(line, line.find("->c").unwrap()), None);
        assert_eq!(receiver("->x()", 0), None);
    }

    #[test]
    fn snippets_are_cut_on_char_boundaries() {
        let long = "é".repeat(100);
        assert_eq!(snippet(&long).chars().count(), SNIPPET);
        assert_eq!(snippet("short"), "short");
    }
}
