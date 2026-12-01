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
    fn is_match(&self, value: &str) -> bool {
        value.to_lowercase().contains(&self.needle)
            || self.regex.as_ref().is_some_and(|re| re.is_match(value))
    }
}

impl Strings {
    fn collect(&self, matcher: &Matcher, rows: &[QueryResult]) -> Vec<Hit> {
        let mut hits = Vec::new();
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
                hits.push(Hit {
                    file: row.graph.file.clone(),
                    line: s.line,
                    caller: flatten(&caller),
                    value: format!("\"{}\"", flatten(&value)),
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
