//! `--strings`: string-literálok szűrt listája.

use crate::query::QueryResult;
use std::fmt::Write as _;

use super::Formatter;

pub struct Strings {
    pub filter: String,
}

/// Egy találat a régi `sort -k1,1 -k2,2n` kulcsaival: fájl, sor, hívó, érték.
struct Hit {
    file: String,
    line: u32,
    caller: String,
    value: String,
}

impl Hit {
    /// A régi szűrő soralakja (`\t`-elválasztott); a `sort` holtverseny-feloldása erre megy.
    fn raw_line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}",
            self.file, self.line, self.caller, self.value
        )
    }
}

/// A minta regex-jelzői: ha ezek valamelyike benne van, a minta kis-/nagybetű-független regex (a `.` nem jelző).
const REGEX_META: [char; 12] = ['|', '^', '$', '(', ')', '[', ']', '\\', '*', '+', '?', '{'];

/// Regex-nek szánt-e a minta (van benne a jelzők egyike).
pub(crate) fn looks_like_regex(pattern: &str) -> bool {
    pattern.contains(REGEX_META)
}

/// A szűrő: a kisbetűs részlet, és ha a minta regex-nek látszik és érvényes, a fordított regex is.
struct Matcher {
    needle: String,
    regex: Option<regex::Regex>,
    /// A minta regex-nek látszott, de érvénytelen: szó szerinti keresés + egysoros tipp.
    invalid: bool,
}

impl Matcher {
    fn new(pattern: &str) -> Self {
        let mut matcher = Self {
            needle: pattern.to_lowercase(),
            regex: None,
            invalid: false,
        };
        if looks_like_regex(pattern) {
            match regex::RegexBuilder::new(pattern)
                .case_insensitive(true)
                .build()
            {
                Ok(regex) => matcher.regex = Some(regex),
                Err(_) => matcher.invalid = true,
            }
        }
        matcher
    }

    /// A régi részlet-illesztés mindig érvényes marad (`price (USD)` szó szerint is találat); a regex ráadás.
    /// Az interpolált PHP-sztring (`"Order $id not found"`) a változók nélküli, szóközöket összevont alakjára is
    /// illeszt (`Order not found`).
    fn is_match(&self, value: &str) -> bool {
        let found = |text: &str| {
            text.to_lowercase().contains(&self.needle)
                || self.regex.as_ref().is_some_and(|re| re.is_match(text))
        };
        if found(value) {
            return true;
        }
        if !value.contains('$') {
            return false;
        }
        let bare = strip_interpolations(value);
        bare != value && (found(&bare) || bare.to_lowercase().contains(&squeeze(&self.needle)))
    }
}

/// Az interpolációk (`$n`, `$a[k]`, `$o->p`, `{$x->y}`) elhagyása és a szóközök összevonása: `kész: $n kulcs` →
/// `kész: kulcs`.
fn strip_interpolations(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(value.len());
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c == '{' && chars.get(at + 1) == Some(&'$') {
            // `{$ ... }`: a záró kapcsos zárójelig (egymásba ágyazottan)
            let mut depth = 0;
            let mut end = at;
            while end < chars.len() {
                match chars[end] {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                end += 1;
            }
            at = end + 1;
        } else if c == '$'
            && chars
                .get(at + 1)
                .is_some_and(|n| n.is_alphabetic() || *n == '_')
        {
            at += 1;
            while chars.get(at).is_some_and(|n| ident(*n)) {
                at += 1;
            }
            // `$a[kulcs]` vagy `$o->tulajdonság`
            if chars.get(at) == Some(&'[') {
                if let Some(close) = chars[at..].iter().position(|n| *n == ']') {
                    at += close + 1;
                }
            } else if chars.get(at) == Some(&'-')
                && chars.get(at + 1) == Some(&'>')
                && chars
                    .get(at + 2)
                    .is_some_and(|n| n.is_alphabetic() || *n == '_')
            {
                at += 2;
                while chars.get(at).is_some_and(|n| ident(*n)) {
                    at += 1;
                }
            }
        } else {
            out.push(c);
            at += 1;
        }
    }
    squeeze(&out)
}

/// A szóköz-sorozatok egy szóközzé vonása.
fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Strings {
    fn collect(&self, matcher: &Matcher, rows: &[QueryResult]) -> Vec<Hit> {
        let mut hits = Vec::new();
        // a forrásfájlok soronként, egyszer olvasva (csak az inline-HTML találatoknál)
        let mut sources: std::collections::HashMap<String, Option<Vec<String>>> =
            std::collections::HashMap::new();
        for row in rows {
            for s in row
                .graph
                .strings
                .iter()
                .filter(|s| matcher.is_match(&s.value))
            {
                let caller = match (&s.container, &s.caller) {
                    (Some(c), Some(m)) => format!("{c}::{m}"),
                    (_, Some(m)) => m.clone(),
                    _ => "<file>".to_owned(),
                };
                let value: String = s.value.chars().take(160).collect();
                // PHP-nézet HTML-szövege: a literál mellett a forrássor a hasznos környezet
                let context = if s.inline {
                    source_line(&mut sources, &row.graph.file, s.line)
                } else {
                    None
                };
                hits.push(Hit {
                    file: row.graph.file.clone(),
                    line: s.line,
                    caller: flatten(&caller),
                    value: context.unwrap_or_else(|| format!("\"{}\"", flatten(&value))),
                });
            }
        }
        hits.sort_by(|a, b| {
            (&a.file, a.line)
                .cmp(&(&b.file, b.line))
                .then_with(|| a.raw_line().cmp(&b.raw_line()))
        });
        hits
    }
}

/// A fájl `line`. sora (1-től) levágva, legfeljebb 100 karakter, a végén `…`; a fájlt egyszer olvassa be.
fn source_line(
    cache: &mut std::collections::HashMap<String, Option<Vec<String>>>,
    file: &str,
    line: u32,
) -> Option<String> {
    let lines = cache.entry(file.to_owned()).or_insert_with(|| {
        crate::io::read_source_lossy(std::path::Path::new(file))
            .ok()
            .map(|text| text.lines().map(str::to_owned).collect())
    });
    let text = lines.as_ref()?.get(line.checked_sub(1)? as usize)?;
    let text = flatten(text.trim());
    if text.is_empty() {
        return None;
    }
    if text.chars().count() > 100 {
        let mut cut: String = text.chars().take(100).collect();
        cut.push('…');
        return Some(cut);
    }
    Some(text)
}

fn flatten(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

impl Formatter for Strings {
    fn format(&self, rows: &[QueryResult], lang: crate::i18n::Lang) -> String {
        let matcher = Matcher::new(&self.filter);
        let hits = self.collect(&matcher, rows);
        // érvénytelen regex: szó szerint kerestünk, egy sor tippel a végén
        let invalid = if matcher.invalid {
            crate::query::hint::invalid_strings_regex(lang)
        } else {
            ""
        };
        if hits.is_empty() {
            // nulla találat: a „nincs találat” mellett az illesztési szabály és a következő lépés
            let mut out = lang.pick("(no matches)\n", "(nincs találat)\n").to_owned();
            out.push_str(if matcher.regex.is_some() {
                crate::query::hint::empty_strings_regex(lang)
            } else {
                crate::query::hint::empty_strings(lang)
            });
            out.push_str(invalid);
            return out;
        }
        let mut out = String::new();
        let mut prev: Option<&str> = None;
        for hit in &hits {
            if prev != Some(hit.file.as_str()) {
                writeln!(
                    out,
                    "FILE  {}{}",
                    hit.file,
                    crate::io::protect_mark(&hit.file)
                )
                .unwrap();
                prev = Some(hit.file.as_str());
            }
            writeln!(out, "  L{} {} {}", hit.line, hit.caller, hit.value).unwrap();
        }
        out.push_str(invalid);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_metacharacters_make_a_regex() {
        for pattern in [
            "a|b", "^a", "a$", "(a)", "[ab]", "a\\d", "a*", "a+", "a?", "a{2}",
        ] {
            assert!(looks_like_regex(pattern), "{pattern}");
        }
        for pattern in ["a.b", "plain text", "a-b", "100%", "a/b"] {
            assert!(!looks_like_regex(pattern), "{pattern}");
        }
    }

    #[test]
    fn interpolated_values_match_raw_and_without_the_variables() {
        let value = "kész: $n kulcs és {$x->y} vége $a[k] $o->p.";
        assert_eq!(strip_interpolations(value), "kész: kulcs és vége .");
        for query in ["kész: $n", "kész: kulcs", "KÉSZ: kulcs és vége", "$a[k]"] {
            assert!(Matcher::new(query).is_match(value), "{query}");
        }
        assert!(Matcher::new("Order not found").is_match("Order $id not found"));
        assert!(!Matcher::new("Order found").is_match("Order $id not found"));
        // `$` nélküli érték: változatlan
        assert!(!Matcher::new("a  b").is_match("a b"));
    }

    #[test]
    fn matcher_is_case_insensitive_regex_with_literal_fallback() {
        let regex = Matcher::new("FOO|bar");
        assert!(regex.is_match("a foo") && regex.is_match("BAR") && !regex.is_match("baz"));
        // érvénytelen regex: szó szerint keres, jelzéssel
        let invalid = Matcher::new("foo[");
        assert!(invalid.invalid && invalid.is_match("x Foo[1]") && !invalid.is_match("foo"));
        // jelző nélkül a régi részlet-illesztés
        let plain = Matcher::new("A.B");
        assert!(plain.is_match("xa.by") && !plain.is_match("axb") && !plain.invalid);
    }
}
