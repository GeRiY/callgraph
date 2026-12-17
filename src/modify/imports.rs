//! Automatikus import (PHP): az új (beírt) kódban használt, még nem importált osztálynevek `use` sora — csak
//! egyértelmű névre. A feloldás a generátor láncával megy (explicit import → a projekt PSR-4 osztálya → a projektben
//! már használt importok → PHP-globálisok → Laravel-osztályok): a nem egyértelmű név nem kerül be, a válasz megnevezi
//! a jelölteket. A meglévő kódhoz nem nyúl: csak a beírt sorok neveit nézi.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::generate::edit::{add_imports, parse_use_line};
use crate::generate::fs::Env;
use crate::generate::project::Psr4;
use crate::generate::resolve::{PhpScan, Resolution, ResolverChain};
use crate::model::FileGraph;

/// Az automatikus import eredménye.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Added {
    /// A beírt `use` sorok rövid nevei.
    pub names: Vec<String>,
    /// A nem egyértelmű nevek a jelöltjeikkel (`Response → A\Response | B\Response`).
    pub ambiguous: Vec<String>,
    /// Az első beszúrt sor indexe és a beszúrt sorok száma (a jelentés sorszámainak eltolásához).
    pub at: usize,
    pub count: usize,
}

fn patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            // new X, instanceof X, extends X, implements X, catch (X
            r"(?:^|[^\w\\$])(?:new|instanceof|extends|implements|catch\s*\()\s*([A-Z]\w*)\b",
            // X::foo, X::class
            r"(?:^|[^\w\\$>:])([A-Z]\w*)::",
            // paraméter-típus: (X $a, ?X $b, X &$c, X ...$d
            r"[(,]\s*\??([A-Z]\w*)\s+&?\s*(?:\.\.\.)?\$",
            // visszatérési típus: ): X / ): ?X
            r"\)\s*:\s*\??([A-Z]\w*)\b",
            // tulajdonság-típus: private X $a
            r"\b(?:public|protected|private|readonly)\s+(?:readonly\s+)?\??([A-Z]\w*)\s+\$",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("valid pattern"))
        .collect()
    })
}

/// A sorokban osztálynévként használt rövid nevek (a teljes névvel — `\A\B` — írtak és a `self` / `static` /
/// `parent` nem számítanak).
pub fn referenced(lines: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in lines {
        let code = line.trim_start();
        if code.starts_with("//")
            || code.starts_with('*')
            || code.starts_with('#')
            || code.starts_with("use ")
        {
            continue;
        }
        let line = without_comment(line);
        for pattern in patterns() {
            for found in pattern.captures_iter(line) {
                let name = &found[1];
                if !matches!(name, "self" | "static" | "parent") {
                    out.insert(name.to_owned());
                }
            }
        }
    }
    out
}

/// A sor kódja a záró `//` / `#` megjegyzés nélkül (az idézőjeles szövegben lévő `//` nem megjegyzés).
fn without_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match quote {
            Some(_) if c == b'\\' => i += 1,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'\'' || c == b'"' => quote = Some(c),
            None if c == b'/' && bytes.get(i + 1) == Some(&b'/') => return &line[..i],
            None if c == b'#' && bytes.get(i + 1) != Some(&b'[') => return &line[..i],
            None => {}
        }
        i += 1;
    }
    line
}

/// Az új sorokban használt osztályok importja a fájl `use` blokkjába. `graph`: a régi szöveg gráfja (a fájl saját
/// osztályai és az első deklaráció helye).
pub fn add(
    env: Env<'_>,
    lines: &mut Vec<String>,
    new_lines: &[String],
    graph: Option<&FileGraph>,
) -> Added {
    let wanted = referenced(new_lines);
    if wanted.is_empty() {
        return Added::default();
    }
    // a fájl mostani importjai (`alias → FQCN`), névtere és saját osztályai
    let existing: Vec<(String, String)> = lines
        .iter()
        .filter_map(|l| parse_use_line(l))
        .map(|(fqcn, alias)| {
            let short =
                alias.unwrap_or_else(|| fqcn.rsplit('\\').next().unwrap_or(&fqcn).to_owned());
            (short, fqcn)
        })
        .collect();
    let namespace = lines
        .iter()
        .find_map(|l| {
            l.trim()
                .strip_prefix("namespace ")
                .map(|n| n.trim_end_matches(';').trim().to_owned())
        })
        .unwrap_or_default();
    let own: BTreeSet<String> = graph
        .map(|g| {
            g.containers
                .iter()
                .map(|c| c.name.rsplit('\\').next().unwrap_or(&c.name).to_owned())
                .collect()
        })
        .unwrap_or_default();
    let missing: Vec<&String> = wanted
        .iter()
        .filter(|name| !own.contains(*name) && !existing.iter().any(|(alias, _)| alias == *name))
        .collect();
    if missing.is_empty() {
        return Added::default();
    }
    let psr4 = Psr4::load(env.fs, env.root);
    let scan = PhpScan::new(env.fs, env.root, &psr4);
    let chain = ResolverChain::php(existing.clone(), &scan, &psr4, psr4.is_laravel());
    let mut imports: Vec<(String, Option<String>)> = Vec::new();
    let mut added = Added::default();
    for name in missing {
        match chain.resolve_all(name) {
            Resolution::One(fqcn) => {
                let home = fqcn.rsplit_once('\\').map_or("", |(ns, _)| ns);
                if home != namespace {
                    added.names.push(name.clone());
                    imports.push((fqcn, None));
                }
            }
            Resolution::Ambiguous(found) => {
                added
                    .ambiguous
                    .push(format!("{name} → {}", found.join(" | ")));
            }
            Resolution::Unknown => {}
        }
    }
    if imports.is_empty() {
        return added;
    }
    // az első deklaráció fölött (a régi gráfból; ha nincs, a fájl vége)
    let limit = graph
        .and_then(|g| g.containers.iter().map(|c| c.line as usize).min())
        .map_or(lines.len(), |line| line.saturating_sub(1));
    let before = lines.clone();
    added.count = add_imports(lines, limit, &imports);
    added.at = before
        .iter()
        .zip(lines.iter())
        .position(|(a, b)| a != b)
        .unwrap_or(before.len());
    added
}
