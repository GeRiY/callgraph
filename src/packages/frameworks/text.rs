//! A PHP-forrás szöveges alapműveletei, amelyeken a framework-kötések (Inertia, Laravel) osztoznak: sima string-literál,
//! legfelső szintű darabolás, zárójel-pár és a metódus törzse. Alsó réteg: sem az `inertia/`, sem a `laravel/` nem
//! függ egymás moduljaitól ezekért.

use regex::Regex;

use crate::core::srcscan::{self, Dialect};

/// Sima string-literál értéke (`'X'` / `"X"`, változó-behelyettesítés és levágás nélkül); más: `None`.
pub(crate) fn literal(arg: &str) -> Option<String> {
    let t = arg.trim();
    let quote = t.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let inner = t.strip_prefix(quote)?.strip_suffix(quote)?;
    let plain = !inner.is_empty()
        && !inner.contains(quote)
        && !inner.contains('\\')
        && !(quote == '"' && inner.contains('$'));
    plain.then(|| inner.to_owned())
}

/// A szöveg darabjai a legfelső szintű (stringeken és zárójeleken kívüli) `sep` mentén (PHP-forrás).
pub(crate) fn split_top<'a>(text: &'a str, sep: &str) -> Vec<&'a str> {
    srcscan::split_top(text, sep, Dialect::Php)
}

/// A `open` helyi nyitó zárójel párja (string- és beágyazás-tudóan); lezáratlan: `None`.
pub(crate) fn matching(text: &str, open: usize, to: usize) -> Option<usize> {
    srcscan::matching(text, open, to, Dialect::Php)
}

/// A tisztított szövegből a metódus (paraméter-lista, törzs); nincs ilyen metódus / törzs: `None`.
pub(crate) fn method_parts(clean: &str, name: &str) -> Option<(String, String)> {
    let pattern = format!(r"(?i)\bfunction\s+&?\s*{}\s*\(", regex::escape(name));
    let found = Regex::new(&pattern).ok()?.find(clean)?;
    let open = found.end() - 1;
    let close = matching(clean, open, clean.len())?;
    let params = clean.get(open + 1..close)?.to_owned();
    let brace = close + clean.get(close..)?.find(['{', ';'])?;
    if clean.as_bytes().get(brace) != Some(&b'{') {
        return None;
    }
    let end = matching(clean, brace, clean.len())?;
    Some((params, clean.get(brace + 1..end)?.to_owned()))
}
