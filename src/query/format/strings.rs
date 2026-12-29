//! `--strings`: string-literálok szűrt listája.

use crate::query::QueryResult;
use std::fmt::Write as _;

use super::Formatter;

pub struct Strings {
    pub filter: String,
    /// Kért korlát (`--limit N` / MCP `limit`): fájlonként és összesen ennyi találat; `None` = az alapértelmezett.
    pub limit: Option<usize>,
    /// Tesztfájlok találatainak kihagyása (számláló sorral); `--tests` / `--full` kapcsolja ki.
    pub skip_tests: bool,
}

/// Alapértelmezett korlát: legfeljebb ennyi találat fájlonként, illetve összesen (a `--full` korlát nélkül).
const DEFAULT_PER_FILE: usize = 40;
const DEFAULT_TOTAL: usize = 120;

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

/// Tesztfájl-e (`locate::rank::is_test_path`, kiegészítve a Rust `tests.rs` / `tests_*.rs` modulfájlokkal).
fn is_test_file(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    crate::locate::rank::is_test_path(path)
        || name == "tests.rs"
        || (name.starts_with("tests_") && name.ends_with(".rs"))
}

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
            match regex::RegexBuilder::new(&literal_dots(pattern))
                .case_insensitive(true)
                .build()
            {
                Ok(regex) => matcher.regex = Some(regex),
                Err(_) => matcher.invalid = true,
            }
        }
        matcher
    }

    /// A részlet vagy a regex illik-e a szövegre (az interpolációk kezelése nélkül).
    fn found(&self, text: &str) -> bool {
        text.to_lowercase().contains(&self.needle)
            || self.regex.as_ref().is_some_and(|re| re.is_match(text))
    }

    /// A régi részlet-illesztés mindig érvényes marad (`price (USD)` szó szerint is találat); a regex ráadás.
    /// Az interpolált PHP-sztring (`"Order $id not found"`) a változók nélküli, szóközöket összevont alakjára is
    /// illeszt (`Order not found`).
    fn is_match(&self, value: &str) -> bool {
        if self.found(value) {
            return true;
        }
        if !value.contains('$') {
            return false;
        }
        let bare = strip_interpolations(value);
        bare != value && (self.found(&bare) || bare.to_lowercase().contains(&squeeze(&self.needle)))
    }
}

/// A regex-mintában a két szókarakter közti `.` szó szerinti pont (`orders.show|orders.edit`: útvonalnév, ne
/// illjen az `orders/show`-ra); a `.*`, `.+`, `(.)`, `\w.` és a karakterosztálybeli pont változatlan.
fn literal_dots(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let mut out = String::with_capacity(pattern.len() + 4);
    // az előző karakter escape-elt volt-e (`\w`), és most escape után állunk-e
    let mut prev_escaped = false;
    let mut escaped = false;
    let mut class = false;
    for (at, &c) in chars.iter().enumerate() {
        if escaped {
            out.push(c);
            escaped = false;
            prev_escaped = true;
            continue;
        }
        let literal = c == '.'
            && !class
            && !prev_escaped
            && word(at.checked_sub(1).and_then(|p| chars.get(p)))
            && word(chars.get(at + 1));
        match c {
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            _ => {}
        }
        if literal {
            out.push('\\');
        }
        out.push(c);
        prev_escaped = false;
    }
    out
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
        for row in rows {
            template_hits(matcher, row, &mut hits);
        }
        hits.sort_by(|a, b| {
            (&a.file, a.line)
                .cmp(&(&b.file, b.line))
                .then_with(|| a.raw_line().cmp(&b.raw_line()))
        });
        hits
    }
}

/// A `.vue` fájl template-attribútumai (lekérdezéskor a forrásból): a statikus attribútum neve, értéke vagy
/// `név="érték"` alakja, a kötöttnek (`:data-state`) csak a neve illeszt. A sor `data-testid="order-row"` alakú; az
/// ugyanott álló, már meglévő érték-találat (`"order-row"`) ezt az alakot kapja, nem ismétlődik.
fn template_hits(matcher: &Matcher, row: &QueryResult, hits: &mut Vec<Hit>) {
    let file = &row.graph.file;
    if !file.to_ascii_lowercase().ends_with(".vue") {
        return;
    }
    let Ok(text) = crate::io::read_source_lossy(std::path::Path::new(file)) else {
        return;
    };
    // olcsó előszűrés: a részletre sehol sem illő fájlt nem kell elemezni (a regex `^` / `$` horgonya az egész
    // fájlra nem illene, ott nincs előszűrés)
    if matcher.regex.is_none() && !matcher.found(&text) {
        return;
    }
    let caller = row.graph.containers.first().map_or_else(
        || "template".to_owned(),
        |c| format!("{}::template", c.name),
    );
    for attr in crate::lang::js::template_attributes(&text) {
        let matched = matcher.found(&attr.name)
            || (!attr.bound
                && (attr.value.as_deref().is_some_and(|v| matcher.found(v))
                    || matcher.found(&attr.text())));
        if !matched {
            continue;
        }
        let shown: String = flatten(&attr.text()).chars().take(160).collect();
        let same_value = attr
            .value
            .as_deref()
            .filter(|_| !attr.bound)
            .map(|v| format!("\"{}\"", flatten(&v.chars().take(160).collect::<String>())));
        let known = hits.iter_mut().find(|hit| {
            hit.file == *file && hit.line == attr.line && Some(&hit.value) == same_value.as_ref()
        });
        match known {
            Some(hit) => hit.value = shown,
            None => hits.push(Hit {
                file: file.clone(),
                line: attr.line,
                caller: caller.clone(),
                value: shown,
            }),
        }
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

/// A számjegy-sorozatok `#`-ra cserélt alakja: `Sample label 17` → `Sample label #`.
fn digits_to_hash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_digits = false;
    for c in text.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('#');
            }
            in_digits = true;
        } else {
            in_digits = false;
            out.push(c);
        }
    }
    out
}

/// Egy találat sorsa a kimenetben.
enum Fold {
    /// Külön sor.
    Plain,
    /// Egy összevont csoport tagja (a fejsor mutatja).
    Skip,
    /// Egy összevont csoport fejsora: az utolsó sor, a darabszám és a `#`-os érték.
    Head { last: u32, n: usize, text: String },
}

/// A közel azonos értékek (számjegy-sorozatoktól eltekintve egyezők) összevonása fájlonként; legalább 3 tagnál.
/// A már sorozatba (`Run`) vont találatokat nem érinti.
fn digit_folds(hits: &[Hit], runs: &[Run]) -> Vec<Fold> {
    let mut folds: Vec<Fold> = hits.iter().map(|_| Fold::Plain).collect();
    let mut groups: std::collections::HashMap<(&str, String), Vec<usize>> =
        std::collections::HashMap::new();
    for (at, hit) in hits.iter().enumerate() {
        if runs.iter().any(|run| run.hits.contains(&at)) {
            continue;
        }
        groups
            .entry((hit.file.as_str(), digits_to_hash(&hit.value)))
            .or_default()
            .push(at);
    }
    for ((_, text), list) in groups {
        if list.len() < 3 {
            continue;
        }
        let (Some(&first), Some(&last)) = (list.first(), list.last()) else {
            continue;
        };
        for &at in &list[1..] {
            folds[at] = Fold::Skip;
        }
        folds[first] = Fold::Head {
            last: hits[last].line,
            n: list.len(),
            text,
        };
    }
    folds
}

impl Formatter for Strings {
    fn format(&self, rows: &[QueryResult], lang: crate::i18n::Lang) -> String {
        let matcher = Matcher::new(&self.filter);
        let all = self.collect(&matcher, rows);
        // alapból a tesztfájlok találatai kimaradnak (egy számláló sor jelzi); `--full` / `--tests`: mind. Ha
        // minden találat tesztfájlban van, azok maradnak (a kérdező nyilván ott keres)
        let everything = rows.iter().any(|row| row.std_calls);
        let (hits, in_tests): (Vec<Hit>, Vec<Hit>) =
            if self.skip_tests && !everything && !all.iter().all(|hit| is_test_file(&hit.file)) {
                all.into_iter().partition(|hit| !is_test_file(&hit.file))
            } else {
                (all, Vec::new())
            };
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
        // `--full` (a sorok `std_calls` jelzője): minden találat külön sorban, korlát nélkül
        let full = rows.iter().any(|row| row.std_calls);
        let runs = if full { Vec::new() } else { series_runs(&hits) };
        let folds = if full {
            Vec::new()
        } else {
            digit_folds(&hits, &runs)
        };
        let (per_file, total) = match (full, self.limit) {
            (true, _) => (usize::MAX, usize::MAX),
            (false, Some(n)) => (n.max(1), n.max(1)),
            (false, None) => (DEFAULT_PER_FILE, DEFAULT_TOTAL),
        };
        let more_in_file = |n: usize| {
            ltf!(
                lang,
                "  … {n} more in this file (narrow the pattern, or full=true)\n",
                "  … még {n} ebben a fájlban (szűkítsd a mintát, vagy full=true)\n"
            )
        };
        let mut out = String::new();
        let mut prev: Option<&str> = None;
        // a jelenlegi fájl kiírt / elrejtett találatai, az összes kiírt és a korlát miatt kimaradt találatok
        let (mut in_file, mut hidden_in_file, mut shown, mut rest) =
            (0usize, 0usize, 0usize, 0usize);
        for (at, hit) in hits.iter().enumerate() {
            let run = runs.iter().find(|run| run.hits.contains(&at));
            if run.is_some_and(|run| run.hits.first() != Some(&at)) {
                continue;
            }
            if matches!(folds.get(at), Some(Fold::Skip)) {
                continue;
            }
            if prev != Some(hit.file.as_str()) {
                if hidden_in_file > 0 {
                    out.push_str(&more_in_file(hidden_in_file));
                }
                in_file = 0;
                hidden_in_file = 0;
                prev = Some(hit.file.as_str());
                if shown < total {
                    writeln!(
                        out,
                        "FILE  {}{}",
                        hit.file,
                        crate::io::protect_mark(&hit.file)
                    )
                    .unwrap();
                }
            }
            // előbb a fájlonkénti korlát (pontosabb sor), csak utána a teljes
            if in_file >= per_file {
                hidden_in_file += 1;
                continue;
            }
            if shown >= total {
                rest += 1;
                continue;
            }
            in_file += 1;
            shown += 1;
            match (run, folds.get(at)) {
                (Some(run), _) => {
                    let last = run.hits.last().map_or(hit.line, |&at| hits[at].line);
                    let n = run.hits.len();
                    let note = lang.pick("(--full expands)", "(--full kibontja)");
                    writeln!(
                        out,
                        "  L{}-{last} {} {} ×{n}  {note}",
                        hit.line, run.label, hit.value
                    )
                    .unwrap();
                }
                (None, Some(Fold::Head { last, n, text })) => {
                    writeln!(out, "  L{}-L{last} ×{n} {text}", hit.line).unwrap();
                }
                _ => writeln!(out, "  L{} {} {}", hit.line, hit.caller, hit.value).unwrap(),
            }
        }
        if hidden_in_file > 0 {
            out.push_str(&more_in_file(hidden_in_file));
        }
        if rest > 0 {
            out.push_str(&ltf!(
                lang,
                "… {rest} more matches (narrow the pattern, or full=true)\n",
                "… még {rest} találat (szűkítsd a mintát, vagy full=true)\n"
            ));
        }
        if !in_tests.is_empty() {
            let files: std::collections::HashSet<&str> =
                in_tests.iter().map(|hit| hit.file.as_str()).collect();
            let (n, m) = (in_tests.len(), files.len());
            let files_word = if m == 1 { "file" } else { "files" };
            let hits_word = if n == 1 { "hit" } else { "hits" };
            out.push_str(&ltf!(
                lang,
                "(tests: {n} {hits_word} in {m} {files_word} — add --tests)\n",
                "(tesztek: {n} találat {m} fájlban — add --tests)\n"
            ));
        }
        out.push_str(invalid);
        out
    }
}

/// Egy összevont találat-sorozat: a számozott testvér-metódusok (`MegaReport::buildSection001…140`) azonos értékű
/// találatai.
struct Run {
    /// A találatok sorszámai (növekvő).
    hits: Vec<usize>,
    /// A sorozat neve a konténerrel: `MegaReport::buildSection001…140`.
    label: String,
}

/// Egy találat-csoport: (fájl, konténer, érték) és a találatok sorszámai.
type RunGroup<'a> = ((&'a str, &'a str, &'a str), Vec<usize>);

/// A hívó metódus neve a konténer nélkül.
fn method_name(caller: &str) -> &str {
    caller.rsplit("::").next().unwrap_or(caller)
}

/// A számozott testvér-sorozatok (`series::find`) a találatok között: egy fájl azonos konténerű, azonos értékű
/// találatai, ha a hívó metódusok neve csak a záró számban tér el és a számozás hézagmentes.
fn series_runs(hits: &[Hit]) -> Vec<Run> {
    // az első előfordulás sorrendjében
    let mut groups: Vec<RunGroup<'_>> = Vec::new();
    for (at, hit) in hits.iter().enumerate() {
        let Some((container, _)) = hit.caller.rsplit_once("::") else {
            continue;
        };
        let id = (hit.file.as_str(), container, hit.value.as_str());
        match groups.iter_mut().find(|(seen, _)| *seen == id) {
            Some((_, list)) => list.push(at),
            None => groups.push((id, vec![at])),
        }
    }
    let mut runs = Vec::new();
    for ((_, container, _), list) in groups {
        // metódusonként egy tag (egy metódus több azonos találata a taggal együtt vonódik össze)
        let mut names: Vec<&str> = Vec::new();
        for &at in &list {
            let name = method_name(&hits[at].caller);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let members: Vec<(&str, Option<String>)> = names
            .iter()
            .map(|name| (*name, Some(String::new())))
            .collect();
        for series in super::series::find(&members) {
            let alike: Vec<&str> = series.alike.iter().map(|&at| names[at]).collect();
            let mut found: Vec<usize> = list
                .iter()
                .copied()
                .filter(|&at| alike.contains(&method_name(&hits[at].caller)))
                .collect();
            found.sort_unstable();
            runs.push(Run {
                hits: found,
                label: format!("{container}::{}", series.label),
            });
        }
    }
    runs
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

    fn hit(caller: &str, line: u32, value: &str) -> Hit {
        Hit {
            file: "a.php".to_owned(),
            line,
            caller: caller.to_owned(),
            value: value.to_owned(),
        }
    }

    #[test]
    fn a_numbered_sibling_series_with_one_value_is_one_run() {
        let mut hits: Vec<Hit> = (1..=6)
            .map(|n| hit(&format!("Mega::build{n:02}"), n * 10, "total"))
            .collect();
        hits.push(hit("Mega::other", 90, "total"));
        hits.push(hit("Mega::build03", 91, "sum"));
        let runs = series_runs(&hits);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].hits, [0, 1, 2, 3, 4, 5]);
        assert_eq!(runs[0].label, "Mega::build01…06");
        // hézag a számozásban vagy négy tag: nincs összevonás
        let gap: Vec<Hit> = [1u32, 2, 4, 5, 6]
            .into_iter()
            .map(|n| hit(&format!("Mega::build{n}"), n * 10, "v"))
            .collect();
        assert!(series_runs(&gap).is_empty());
        let short: Vec<Hit> = (1..=4)
            .map(|n| hit(&format!("Mega::build{n}"), n * 10, "v"))
            .collect();
        assert!(series_runs(&short).is_empty());
        // konténer nélküli hívó (`<file>`, sima függvény) nem sorozat-tag
        let bare: Vec<Hit> = (1..=6).map(|n| hit(&format!("f{n}"), n, "v")).collect();
        assert!(series_runs(&bare).is_empty());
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
    fn a_dot_between_words_is_literal_in_a_regex() {
        assert_eq!(
            literal_dots("orders.show|orders.edit"),
            "orders\\.show|orders\\.edit"
        );
        // helyettesítő marad: `.*`, `(.)`, escape után, karakterosztályban, már escape-elve
        for pattern in ["a.*b", "a(.)b", "\\w.x", "[a.b]", "orders\\.(show|edit)"] {
            assert_eq!(literal_dots(pattern), pattern, "{pattern}");
        }
        let routes = Matcher::new("orders.show|orders.edit");
        assert!(routes.is_match("orders.show") && routes.is_match("orders.edit"));
        assert!(!routes.is_match("Orders/Show"));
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
