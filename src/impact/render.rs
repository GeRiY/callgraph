//! The `impact` output: text (the L1 style: `root:` first line, no tips, no padding, no blank lines), `--compact`
//! (one line per changed symbol) and `--format json`; text above the 400-line cap falls back to the compact form.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use serde_json::{Value, json};

use super::diff::Status;
use super::links::RouteFact;
use super::map::Kind;
use super::test_reach::{MAX_HOPS, Traversal};
use super::{Caller, FileReport, Report, Request, SymbolReport, by_level, symbol_id};
use crate::i18n::{Lang, lang};
use crate::query::OutputLimit;

/// Names in one list (callers per level, tests, rules, other files) before `+N`.
const MAX_LIST: usize = 8;
/// Routes listed under one symbol before `+N`.
const MAX_ROUTES: usize = 3;
/// Validated fields listed before `+N`.
const MAX_FIELDS: usize = 6;

/// The counts of the header line.
struct Totals {
    symbols: usize,
    files: usize,
    callers: usize,
    routes: usize,
    pages: usize,
    test_files: usize,
}

fn totals(report: &Report) -> Totals {
    let mut callers: HashSet<(String, Option<String>, String)> = HashSet::new();
    let mut routes: HashSet<RouteFact> = HashSet::new();
    let mut pages: HashSet<String> = HashSet::new();
    let mut tests: HashSet<String> = HashSet::new();
    let mut symbols = 0;
    for file in &report.files {
        if let Some(page) = &file.page {
            pages.insert(page.name.clone());
            routes.extend(page.routes.iter().cloned());
        }
        for symbol in &file.symbols {
            if symbol.touched.kind != Kind::File {
                symbols += 1;
            }
            for caller in &symbol.callers {
                callers.insert((
                    caller.file.clone(),
                    caller.container.clone(),
                    caller.name.clone(),
                ));
            }
            for test in &symbol.tests {
                tests.insert(test.file.clone());
            }
            routes.extend(symbol.facts.routes.iter().cloned());
            pages.extend(symbol.facts.pages.iter().cloned());
        }
    }
    Totals {
        symbols,
        files: report.files.len(),
        callers: callers.len(),
        routes: routes.len(),
        pages: pages.len(),
        test_files: tests.len(),
    }
}

/// `3 routes` / `1 route` / (hu) `3 route`.
fn noun(n: usize, one: &str, many: &str, hu: &str) -> String {
    match lang() {
        Lang::En => format!("{n} {}", if n == 1 { one } else { many }),
        Lang::Hu => format!("{n} {hu}"),
    }
}

fn header(report: &Report) -> String {
    if report.files.is_empty() && report.other.is_empty() && report.deleted.is_empty() {
        return crate::t!("impact: no changes\n", "impact: nincs változás\n").to_owned();
    }
    let t = totals(report);
    let mut parts = vec![
        match lang() {
            Lang::En => format!(
                "{} in {}",
                noun(t.symbols, "changed symbol", "changed symbols", ""),
                noun(t.files, "file", "files", "")
            ),
            Lang::Hu => format!("{} módosult szimbólum {} fájlban", t.symbols, t.files),
        },
        noun(t.callers, "caller", "callers", "hívó"),
    ];
    if t.routes > 0 {
        parts.push(noun(t.routes, "route", "routes", "route"));
    }
    if t.pages > 0 {
        parts.push(noun(t.pages, "page", "pages", "oldal"));
    }
    parts.push(if t.test_files > 0 {
        match lang() {
            Lang::En => format!("tests: {}", noun(t.test_files, "file", "files", "")),
            Lang::Hu => format!("tesztek: {} fájl", t.test_files),
        }
    } else {
        crate::t!("tests: none", "tesztek: nincs").to_owned()
    });
    format!("impact: {}\n", parts.join(" · "))
}

fn root_line(report: &Report) -> String {
    let root = report.root.to_string_lossy();
    let shown = crate::query::strip_verbatim(root.trim_end_matches(std::path::MAIN_SEPARATOR));
    let branch = crate::query::branch::root_suffix(&report.root);
    crate::tf!("root: {shown}{branch}\n", "gyökér: {shown}{branch}\n")
}

/// `a · b · c · +2`
fn capped(items: &[String], max: usize) -> String {
    let mut text = items
        .iter()
        .take(max)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ");
    if items.len() > max {
        let _ = write!(text, " · +{}", items.len() - max);
    }
    text
}

/// Az azonos szövegű sorok egybe, a darabszámmal (`<anonymous>::up L10 (ref) ×33`); az első előfordulás helyén.
fn collapse(items: Vec<String>) -> Vec<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for item in items {
        match counts.iter_mut().find(|(seen, _)| *seen == item) {
            Some((_, count)) => *count += 1,
            None => counts.push((item, 1)),
        }
    }
    counts
        .into_iter()
        .map(|(item, count)| {
            if count > 1 {
                format!("{item} ×{count}")
            } else {
                item
            }
        })
        .collect()
}
fn caller_text(caller: &Caller) -> String {
    let mark = if caller.uncertain { "?" } else { "" };
    let reference = if caller.reference { " (ref)" } else { "" };
    if caller.name == "__top__" {
        format!("{} L{}{mark}{reference}", caller.file, caller.line)
    } else {
        format!("{} L{}{mark}{reference}", caller.who(), caller.line)
    }
}

/// Generic names (framework hooks): a name-only (`?`) match on them says nothing about the changed symbol.
fn generic_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "setup"
            | "up"
            | "down"
            | "handle"
            | "run"
            | "boot"
            | "register"
            | "__construct"
            | "__invoke"
            | "render"
            | "mount"
    )
}

/// The tests of a symbol for the text: name-only (`?`) matches on generic names are dropped (counted in the
/// second value) — a generic test name, or a generic changed symbol (Vue `setup`): the name says nothing.
fn text_tests<'a>(tests: &'a [Caller], symbol: &str) -> (Vec<&'a Caller>, usize) {
    let generic_symbol = generic_name(symbol);
    let (kept, dropped): (Vec<&Caller>, Vec<&Caller>) = tests
        .iter()
        .partition(|test| !(test.uncertain && (generic_symbol || generic_name(&test.name))));
    (kept, dropped.len())
}

/// One test without its file: `name`, `name?`, `name (2 hops)`, `name (ref)`.
fn test_item(test: &Caller) -> String {
    let name = if test.name == "__top__" {
        "(file-level)"
    } else {
        test.label.as_deref().unwrap_or(&test.name)
    };
    let mark = if test.uncertain { "?" } else { "" };
    let hops = if test.level > 1 {
        crate::tf!(" ({} hops)", " ({} lépés)", test.level)
    } else {
        String::new()
    };
    let reference = if test.reference { " (ref)" } else { "" };
    format!("{name}{mark}{hops}{reference}")
}

/// The tests grouped by file, `tests/FooTest.php: a · b (2 hops)`, at most `max` names in all, then `+N`.
fn tests_text(tests: &[&Caller], max: usize) -> String {
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for test in tests.iter().take(max) {
        let item = test_item(test);
        match groups.iter_mut().find(|(file, _)| *file == test.file) {
            Some((_, names)) => names.push(item),
            None => groups.push((test.file.as_str(), vec![item])),
        }
    }
    let mut text = groups
        .iter()
        .map(|(file, names)| format!("{file}: {}", names.join(" · ")))
        .collect::<Vec<_>>()
        .join(" | ");
    if tests.len() > max {
        let _ = write!(text, " · +{}", tests.len() - max);
    }
    text
}

fn file_head(file: &FileReport) -> String {
    let mut line = file.path.clone();
    match (file.status, &file.old_path) {
        (Status::Added, _) => line.push_str(&crate::tf!("  (new file)", "  (új fájl)")),
        (Status::Renamed, Some(old)) => {
            line.push_str(&crate::tf!(
                "  (renamed from {old})",
                "  (átnevezve: {old})"
            ));
        }
        _ => {}
    }
    if let Some(at) = file.syntax_error {
        line.push_str(&crate::tf!(
            "  ⚠ syntax error L{at}: the map may be partial",
            "  ⚠ szintaktikai hiba L{at}: a térkép hiányos lehet"
        ));
    }
    line
}

fn routes_text(routes: &[RouteFact], indent: &str, out: &mut String) {
    for route in routes.iter().take(MAX_ROUTES) {
        let _ = writeln!(out, "{indent}route {}", route.text());
    }
    if routes.len() > MAX_ROUTES {
        let rest = routes.len() - MAX_ROUTES;
        let _ = writeln!(out, "{indent}+{}", noun(rest, "route", "routes", "route"));
    }
}

fn symbol_text(
    symbol: &SymbolReport,
    closures: usize,
    seen_tests: &mut Option<String>,
    out: &mut String,
) {
    let touched = &symbol.touched;
    let mut head = vec![touched.label()];
    if !touched.span().is_empty() {
        head.push(touched.span());
    }
    let changed = touched.changed_text();
    if !changed.is_empty() {
        head.push(format!("({changed})"));
    }
    if closures > 0 {
        head.push(crate::tf!("+{closures} closures", "+{closures} closure"));
    }
    let _ = writeln!(out, "  {}", head.join("  "));
    if touched.kind == Kind::File {
        return;
    }
    let facts = &symbol.facts;
    routes_text(&facts.routes, "    ", out);
    for page in &facts.pages {
        let _ = writeln!(out, "    page {page}");
    }
    if !facts.rules.is_empty() {
        let from = if facts.requests.is_empty() {
            "inline".to_owned()
        } else {
            facts.requests.join("+")
        };
        let mut fields: Vec<String> = facts.rules.iter().take(MAX_FIELDS).cloned().collect();
        if facts.rules.len() > MAX_FIELDS {
            fields.push(format!("+{}", facts.rules.len() - MAX_FIELDS));
        }
        let _ = writeln!(out, "    rules {from}: {}", fields.join(", "));
    }
    let levels = by_level(&symbol.callers);
    if levels.is_empty() {
        let entry = if facts.routes.is_empty() && symbol.route_entries == 0 {
            ""
        } else {
            crate::t!(" (route entry)", " (route-belépő)")
        };
        let _ = writeln!(
            out,
            "    {}{entry}",
            crate::t!("callers: none in code", "hívók: nincs a kódban")
        );
    }
    for (level, callers) in levels {
        let items: Vec<String> =
            collapse(callers.iter().map(|caller| caller_text(caller)).collect());
        if level == 1 {
            let _ = writeln!(
                out,
                "    {}: {}",
                crate::t!("callers", "hívók"),
                capped(&items, MAX_LIST)
            );
        } else {
            let _ = writeln!(out, "    depth {level}: {}", capped(&items, MAX_LIST));
        }
    }
    let (tests, name_only) = text_tests(&symbol.tests, &touched.name);
    if !tests.is_empty() || name_only > 0 {
        let items: Vec<String> = tests.iter().map(|test| test.who_in_file()).collect();
        // az azonos tesztlistát fájlonként egyszer írjuk ki
        let key = format!("{}\n{name_only}", items.join("\n"));
        if seen_tests.as_deref() == Some(key.as_str()) {
            let _ = writeln!(
                out,
                "    {}",
                crate::t!("tests: same as above", "tesztek: mint fent")
            );
        } else {
            let mut line = format!("    {}", crate::t!("tests", "tesztek"));
            if !tests.is_empty() {
                let _ = write!(line, " ({}): {}", tests.len(), tests_text(&tests, MAX_LIST));
            }
            if name_only > 0 {
                let sep = if tests.is_empty() { ": " } else { " · " };
                let _ = write!(line, "{sep}+{name_only} name-only ?");
            }
            let _ = writeln!(out, "{line}");
            *seen_tests = Some(key);
        }
    }
}

/// The `usually changed together:` line of a file (empty when there are no partners).
fn together_text(file: &FileReport) -> Option<String> {
    (!file.together.is_empty()).then(|| {
        let list: Vec<String> = file
            .together
            .iter()
            .map(|t| format!("{} ({}/{})", t.file, t.together, t.of))
            .collect();
        crate::tf!(
            "usually changed together: {}",
            "általában együtt változik: {}",
            list.join(" · ")
        )
    })
}
fn file_page_text(file: &FileReport, out: &mut String) {
    let Some(page) = &file.page else { return };
    let mut line = format!("  page {}", page.name);
    if let Some(by) = &page.rendered_by {
        let _ = write!(
            line,
            "  {}",
            crate::tf!("rendered by {by}", "renderelő: {by}")
        );
    }
    let _ = writeln!(out, "{line}");
    routes_text(&page.routes, "  ", out);
}

/// `run: php artisan test --filter 'test_a|test_b'` per known test runner.
fn run_text(report: &Report, out: &mut String) {
    for command in &report.run {
        let _ = writeln!(
            out,
            "{}",
            crate::tf!("run: {command}", "futtatás: {command}")
        );
    }
}

fn tail_text(report: &Report, out: &mut String) {
    if !report.deleted.is_empty() {
        let _ = writeln!(
            out,
            "{}: {}",
            crate::t!("deleted", "törölve"),
            capped(&report.deleted, MAX_LIST)
        );
    }
    if !report.other.is_empty() {
        let n = report.other.len();
        let names = capped(&report.other, 3);
        let _ = writeln!(
            out,
            "{}",
            crate::tf!(
                "also changed: {n} other files ({names})",
                "még módosult: {n} másik fájl ({names})"
            )
        );
    }
    let cut = report
        .files
        .iter()
        .flat_map(|file| &file.symbols)
        .filter(|symbol| symbol.traversal.test_search_cut())
        .count();
    if cut > 0 {
        let _ = writeln!(
            out,
            "{}",
            crate::tf!(
                "note: test search stopped at the hop/visit limit for {cut} symbol(s); results may be incomplete",
                "megjegyzés: a tesztkeresés {cut} szimbólumnál elérte az ugrás-/látogatáskorlátot; az eredmény hiányos lehet"
            )
        );
    }
}

/// The full text.
fn text(report: &Report) -> String {
    let mut out = root_line(report);
    out.push_str(&header(report));
    for file in &report.files {
        let mut seen_tests = None;
        out.push_str(&file_head(file));
        out.push('\n');
        file_page_text(file, &mut out);
        if let Some(line) = together_text(file) {
            let _ = writeln!(out, "  {line}");
        }
        // a változott metódus closure-jai a metódus bejegyzésébe olvadnak (`+7 closures`), a JSON alakja változatlan
        let parents: HashSet<(Option<&str>, &str)> = file
            .symbols
            .iter()
            .filter(|s| !crate::model::is_closure_name(&s.touched.name))
            .map(|s| (s.touched.container.as_deref(), s.touched.name.as_str()))
            .collect();
        let mut folded: HashMap<(Option<&str>, &str), usize> = HashMap::new();
        let mut skipped: HashSet<usize> = HashSet::new();
        for (at, symbol) in file.symbols.iter().enumerate() {
            let touched = &symbol.touched;
            let Some(cut) = touched.name.rfind(".{closure@") else {
                continue;
            };
            let key = (touched.container.as_deref(), &touched.name[..cut]);
            if parents.contains(&key) {
                *folded.entry(key).or_default() += 1;
                skipped.insert(at);
            }
        }
        for (at, symbol) in file.symbols.iter().enumerate() {
            if skipped.contains(&at) {
                continue;
            }
            let key = (
                symbol.touched.container.as_deref(),
                symbol.touched.name.as_str(),
            );
            let closures = folded.get(&key).copied().unwrap_or(0);
            symbol_text(symbol, closures, &mut seen_tests, &mut out);
        }
    }
    run_text(report, &mut out);
    tail_text(report, &mut out);
    out
}

/// One line per changed symbol: `file  label  L20-23  callers 3 · routes 1 · tests 2`.
fn compact(report: &Report) -> String {
    let mut out = root_line(report);
    out.push_str(&header(report));
    for file in &report.files {
        if let Some(page) = &file.page {
            let _ = writeln!(
                out,
                "{}  page {}  {} {}",
                file.path,
                page.name,
                crate::t!("routes", "route"),
                page.routes.len()
            );
        }
        if let Some(line) = together_text(file) {
            let _ = writeln!(out, "{}  {line}", file.path);
        }
        for symbol in &file.symbols {
            let touched = &symbol.touched;
            if touched.kind == Kind::File {
                continue;
            }
            let mut counts: Vec<String> = vec![format!(
                "{} {}",
                crate::t!("callers", "hívók"),
                symbol
                    .callers
                    .iter()
                    .map(|caller| (&caller.file, &caller.container, &caller.name))
                    .collect::<HashSet<_>>()
                    .len()
            )];
            if !symbol.facts.routes.is_empty() {
                counts.push(format!(
                    "{} {}",
                    crate::t!("routes", "route"),
                    symbol.facts.routes.len()
                ));
            }
            if !symbol.facts.pages.is_empty() {
                counts.push(format!(
                    "{} {}",
                    crate::t!("pages", "oldal"),
                    symbol.facts.pages.len()
                ));
            }
            let test_files: HashSet<&String> = symbol.tests.iter().map(|test| &test.file).collect();
            if !test_files.is_empty() {
                counts.push(format!(
                    "{} {}",
                    crate::t!("tests", "tesztek"),
                    test_files.len()
                ));
            }
            let _ = writeln!(
                out,
                "{}  {}  {}  {}",
                file.path,
                touched.label(),
                touched.span(),
                counts.join(" · ")
            );
        }
    }
    run_text(report, &mut out);
    tail_text(report, &mut out);
    out
}

pub(super) fn caller_json(caller: &Caller) -> Value {
    let mut value = json!({
        "level": caller.level,
        "file": caller.file,
        "container": caller.container,
        "caller": caller.name,
        "line": caller.line,
        "uncertain": caller.uncertain,
        "fqn": caller.fqn,
        "id": symbol_id(&caller.file, &caller.fqn),
    });
    // hivatkozás (nem hívás): `via: "reference"`; hívásnál a mező hiányzik
    if caller.reference {
        value["via"] = json!("reference");
    }
    if !caller.attributes.is_empty() {
        value["attributes"] = json!(caller.attributes);
    }
    if let Some(label) = &caller.label {
        value["label"] = json!(label);
    }
    value
}

/// The traversal limits of a search: `complete` / `truncated`, the `reasons` (`max_hops`, `max_visited`,
/// `max_searched`, `max_name_only`), the nodes `visited` and the hop limit.
fn traversal_json(traversal: &Traversal) -> Value {
    json!({
        "complete": traversal.complete(),
        "truncated": !traversal.complete(),
        "reasons": traversal.reasons,
        "visited": traversal.visited,
        "maxHops": MAX_HOPS,
    })
}

fn route_json(route: &RouteFact) -> Value {
    json!({"verb": route.verb, "uri": route.uri, "name": route.name})
}

pub(super) fn symbol_json(file: &str, symbol: &SymbolReport) -> Value {
    let touched = &symbol.touched;
    // callers / tests reached only through name-guess edges
    let uncertain = symbol
        .callers
        .iter()
        .chain(&symbol.tests)
        .filter(|caller| caller.uncertain)
        .count();
    let mut traversal = traversal_json(&symbol.traversal);
    traversal["uncertainEdges"] = json!(uncertain);
    let mut value = json!({
        "kind": match touched.kind {
            Kind::Method => "method",
            Kind::Class => "class",
            Kind::File => "file",
        },
        "container": touched.container,
        "name": touched.name,
        "fqn": symbol.fqn,
        "id": symbol_id(file, &symbol.fqn),
        "start": touched.start,
        "end": touched.end,
        "changed": touched.changed.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
        "removedAfter": touched.removed_after,
        "routes": symbol.facts.routes.iter().map(route_json).collect::<Vec<_>>(),
        "pages": symbol.facts.pages,
        "requests": symbol.facts.requests,
        "rules": symbol.facts.rules,
        "routeEntries": symbol.route_entries,
        "uncertainEdges": uncertain,
        "traversal": traversal,
        "callers": symbol.callers.iter().map(caller_json).collect::<Vec<_>>(),
        "tests": symbol.tests.iter().map(caller_json).collect::<Vec<_>>(),
    });
    // a PHP-attribútumok (`#[Test]` …) csak ha vannak: a kimenet additív
    if !symbol.attributes.is_empty() {
        value["attributes"] = json!(symbol.attributes);
    }
    value
}

/// Files without a full analysis (`syntax_error` with its line, `unsupported`, `unmapped`).
fn unanalyzed_json(report: &Report) -> Vec<Value> {
    let mut out: Vec<Value> = report
        .unanalyzed
        .iter()
        .map(|item| json!({"file": item.file, "reason": item.reason}))
        .collect();
    for file in &report.files {
        if let Some(line) = file.syntax_error {
            out.push(json!({"file": file.path, "reason": "syntax_error", "line": line}));
        }
    }
    out
}

/// Changed line ranges outside every symbol (file-level code, or lines removed after one), per file.
fn unmapped_json(report: &Report) -> Vec<Value> {
    let mut out = Vec::new();
    for file in &report.files {
        for symbol in &file.symbols {
            let touched = &symbol.touched;
            if touched.kind == Kind::File {
                out.push(json!({
                    "file": file.path,
                    "changed": touched.changed.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
                    "removedAfter": touched.removed_after,
                }));
            }
        }
    }
    out
}

/// The structured object of `--format json`.
fn to_json(report: &Report) -> String {
    let t = totals(report);
    let mut traversal = Traversal::default();
    for symbol in report.files.iter().flat_map(|file| &file.symbols) {
        traversal.merge(&symbol.traversal);
    }
    let mut traversal = traversal_json(&traversal);
    traversal["uncertainEdges"] = json!(
        report
            .files
            .iter()
            .flat_map(|file| &file.symbols)
            .flat_map(|symbol| symbol.callers.iter().chain(&symbol.tests))
            .filter(|caller| caller.uncertain)
            .count()
    );
    let files: Vec<Value> = report
        .files
        .iter()
        .map(|file| {
            let mut entry = json!({
                "file": file.path,
                "oldPath": file.old_path,
                "status": match file.status {
                    Status::Modified => "modified",
                    Status::Added => "added",
                    Status::Deleted => "deleted",
                    Status::Renamed => "renamed",
                },
                "syntaxErrorLine": file.syntax_error,
                "page": file.page.as_ref().map(|page| json!({
                    "name": page.name,
                    "renderedBy": page.rendered_by,
                    "routes": page.routes.iter().map(route_json).collect::<Vec<_>>(),
                })),
                "symbols": file.symbols.iter().map(|symbol| symbol_json(&file.path, symbol)).collect::<Vec<_>>(),
            });
            // only when the history names a missing partner (an absent key = none; existing consumers see no change)
            if !file.together.is_empty() {
                entry["cochange"] = json!(
                    file.together
                        .iter()
                        .map(|t| json!({"file": t.file, "together": t.together, "of": t.of}))
                        .collect::<Vec<_>>()
                );
            }
            entry
        })
        .collect();
    let value = json!({
        "root": report.root.to_string_lossy(),
        "depth": report.depth,
        "summary": {
            "symbols": t.symbols,
            "files": t.files,
            "callers": t.callers,
            "routes": t.routes,
            "pages": t.pages,
            "testFiles": t.test_files,
        },
        "files": files,
        "deleted": report.deleted,
        "traversal": traversal,
        "unanalyzed": unanalyzed_json(report),
        "unmapped": unmapped_json(report),
        "other": report.other,
        "run": report.run,
    });
    let mut text = serde_json::to_string_pretty(&value).unwrap_or_default();
    text.push('\n');
    text
}

/// The rendered answer: JSON, compact, or text; text above the line cap becomes compact, and compact above it is cut.
pub(crate) fn render(report: &Report, request: &Request) -> String {
    if request.json {
        return to_json(report);
    }
    let limit = OutputLimit::from_env(request.full).limit;
    if request.compact {
        return cap_at(compact(report), limit, request.full);
    }
    let full = text(report);
    let lines = full.lines().count();
    if request.full || lines <= limit {
        return full;
    }
    let short = compact(report);
    let (head, rest) = short.split_once('\n').unwrap_or((short.as_str(), ""));
    let note = crate::tf!(
        "⚠ impact output would be {lines} lines — one line per changed symbol instead. Narrow it: a revision range or --depth 1; full output: --full.",
        "⚠ az impact kimenete {lines} sor lenne — helyette szimbólumonként egy sor. Szűkíts: revízió-tartomány vagy --depth 1; a teljes kimenet: --full."
    );
    cap_at(format!("{head}\n{note}\n{rest}"), limit, request.full)
}

/// At most `limit` lines; the rest is one `… +N` line (`full`: never cut).
fn cap_at(text: String, limit: usize, full: bool) -> String {
    let lines = text.lines().count();
    if full || lines <= limit {
        return text;
    }
    let keep = limit.saturating_sub(1);
    let mut out: String = text.lines().take(keep).collect::<Vec<_>>().join("\n");
    let rest = lines - keep;
    let _ = write!(
        out,
        "\n{}\n",
        crate::tf!(
            "… +{rest} more lines (narrow the range or --depth; --full lifts the cap)",
            "… +{rest} további sor (szűkíts a tartományon vagy a --depth-en; a --full feloldja a korlátot)"
        )
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::impact::links::Facts;
    use crate::impact::map::Touched;
    use std::path::PathBuf;

    fn caller(
        file: &str,
        container: &str,
        name: &str,
        line: u32,
        level: usize,
        uncertain: bool,
    ) -> Caller {
        Caller {
            file: file.to_owned(),
            container: Some(container.to_owned()),
            name: name.to_owned(),
            line,
            level,
            uncertain,
            fqn: format!("{container}::{name}"),
            reference: false,
            attributes: Vec::new(),
            label: None,
        }
    }

    fn sample() -> Report {
        let touched = Touched {
            kind: Kind::Method,
            container: Some("OrganizationsController".into()),
            name: "destroy".into(),
            start: 94,
            end: 99,
            changed: vec![(96, 96)],
            removed_after: Vec::new(),
            label: None,
        };
        let symbol = SymbolReport {
            touched,
            fqn: "OrganizationsController::destroy".into(),
            traversal: Traversal::default(),
            attributes: Vec::new(),
            callers: vec![
                caller("app/A.php", "A", "edit", 71, 1, false),
                caller("app/B.php", "B", "index", 20, 1, true),
                caller("app/C.php", "C", "run", 3, 2, false),
            ],
            tests: vec![
                caller("tests/OrgTest.php", "OrgTest", "test_delete", 12, 1, false),
                caller("tests/OrgTest.php", "OrgTest", "test_purge", 30, 3, true),
            ],
            route_entries: 1,
            facts: Facts {
                routes: vec![RouteFact {
                    verb: "DELETE".into(),
                    uri: "/organizations/{organization}".into(),
                    name: Some("organizations.destroy".into()),
                }],
                pages: Vec::new(),
                requests: vec!["DestroyRequest".into()],
                rules: vec!["reason*".into(), "note".into()],
            },
        };
        Report {
            root: PathBuf::from("/nonexistent/project"),
            files: vec![FileReport {
                path: "app/Http/Controllers/OrganizationsController.php".into(),
                old_path: None,
                status: Status::Modified,
                syntax_error: None,
                symbols: vec![symbol],
                page: None,
                together: Vec::new(),
            }],
            other: vec!["README.md".into(), "composer.json".into()],
            deleted: Vec::new(),
            unanalyzed: Vec::new(),
            depth: 2,
            run: vec!["php artisan test --filter 'test_delete'".into()],
        }
    }

    #[test]
    fn identical_callers_collapse_and_a_repeated_test_list_is_printed_once() {
        let items = vec!["a L1".to_owned(), "b".to_owned(), "a L1".to_owned()];
        assert_eq!(collapse(items), vec!["a L1 ×2".to_owned(), "b".to_owned()]);
        let report = sample();
        let symbol = &report.files[0].symbols[0];
        let (mut seen, mut out) = (None, String::new());
        symbol_text(symbol, 0, &mut seen, &mut out);
        symbol_text(symbol, 0, &mut seen, &mut out);
        assert_eq!(out.matches("(2):").count(), 1, "{out}");
        assert!(
            out.contains("same as above") || out.contains("mint fent"),
            "{out}"
        );
    }

    #[test]
    fn tests_are_grouped_by_file_and_generic_name_only_matches_are_counted() {
        let mut report = sample();
        report.files[0].symbols[0].tests = vec![
            caller("tests/ATest.php", "ATest", "one", 1, 1, false),
            caller("tests/ATest.php", "ATest", "two", 2, 2, false),
            caller("tests/BTest.php", "BTest", "three", 3, 1, false),
            caller("tests/CTest.php", "CTest", "setUp", 4, 1, true),
            caller("tests/CTest.php", "CTest", "handle", 5, 1, true),
        ];
        let out = text(&report);
        assert!(
            out.contains("    tests (3): tests/ATest.php: one · two (2 hops) | tests/BTest.php: three · +2 name-only ?\n"),
            "{out}"
        );
        // a JSON megtartja az alakját: minden teszt (a `uncertain` jelzővel) benne marad
        let value: Value = serde_json::from_str(&to_json(&report)).unwrap();
        assert_eq!(
            value["files"][0]["symbols"][0]["tests"][3]["uncertain"],
            true
        );
    }

    #[test]
    fn a_generic_changed_symbol_drops_its_name_only_tests() {
        // Vue `setup()`: a `?` teszt rajta semmit nem mond; a biztos teszt marad, a JSON mindet tartja
        let mut report = sample();
        let symbol = &mut report.files[0].symbols[0];
        symbol.touched.name = "setup".into();
        symbol.tests = vec![
            caller("src/Foo.spec.ts", "", "__top__", 1, 1, false),
            caller("src/TestHarness.ts", "", "mountIt", 4, 1, true),
        ];
        let out = text(&report);
        assert!(
            out.contains("    tests (1): src/Foo.spec.ts: (file-level) · +1 name-only ?\n"),
            "{out}"
        );
        let value: Value = serde_json::from_str(&to_json(&report)).unwrap();
        assert_eq!(
            value["files"][0]["symbols"][0]["tests"][1]["uncertain"],
            true
        );
    }

    #[test]
    fn the_closures_of_a_changed_method_fold_into_its_entry() {
        let mut report = sample();
        for line in [10, 20] {
            let mut closure = sample().files.remove(0).symbols.remove(0);
            closure.touched.name = format!("destroy.{{closure@{line}}}");
            report.files[0].symbols.push(closure);
        }
        let out = text(&report);
        assert!(!out.contains("{closure@"), "{out}");
        assert!(out.contains("+2 closures"), "{out}");
        // a JSON alakja változatlan: minden szimbólum külön bejegyzés
        let value: Value = serde_json::from_str(&to_json(&report)).unwrap();
        assert_eq!(value["files"][0]["symbols"].as_array().unwrap().len(), 3);
    }
    fn en() -> Request {
        Request::default()
    }

    #[test]
    fn json_has_the_summary_and_the_callers() {
        let value: Value =
            serde_json::from_str(&render(&sample(), &Request { json: true, ..en() })).unwrap();
        assert_eq!(value["summary"]["symbols"], 1);
        assert_eq!(value["summary"]["callers"], 3);
        assert_eq!(value["summary"]["testFiles"], 1);
        let symbol = &value["files"][0]["symbols"][0];
        assert_eq!(symbol["kind"], "method");
        assert_eq!(symbol["routes"][0]["verb"], "DELETE");
        assert_eq!(symbol["callers"][1]["uncertain"], true);
        assert_eq!(symbol["tests"][0]["file"], "tests/OrgTest.php");
        assert_eq!(symbol["tests"][1]["level"], 3);
        assert_eq!(value["run"][0], "php artisan test --filter 'test_delete'");
        assert_eq!(value["other"][0], "README.md");
    }

    #[test]
    fn json_marks_truncation_unanalyzed_files_and_names() {
        let mut report = sample();
        let mut cut = Traversal::default();
        cut.note("max_hops");
        report.files[0].symbols[0].traversal = cut;
        report.files[0].syntax_error = Some(7);
        report.unanalyzed.push(crate::impact::Unanalyzed {
            file: "data.bin".into(),
            reason: "unsupported",
        });
        let value: Value =
            serde_json::from_str(&render(&report, &Request { json: true, ..en() })).unwrap();
        let symbol = &value["files"][0]["symbols"][0];
        assert_eq!(symbol["traversal"]["complete"], false);
        assert_eq!(symbol["traversal"]["reasons"][0], "max_hops");
        assert_eq!(symbol["traversal"]["maxHops"], 8);
        assert_eq!(symbol["uncertainEdges"], 2);
        assert_eq!(value["traversal"]["truncated"], true);
        assert_eq!(value["unanalyzed"][0]["reason"], "unsupported");
        assert_eq!(value["unanalyzed"][1]["reason"], "syntax_error");
        assert_eq!(value["unanalyzed"][1]["line"], 7);
        assert_eq!(symbol["fqn"], "OrganizationsController::destroy");
        assert_eq!(
            symbol["id"],
            "app/Http/Controllers/OrganizationsController.php#OrganizationsController::destroy"
        );
        assert_eq!(symbol["callers"][0]["fqn"], "A::edit");
        assert_eq!(symbol["callers"][0]["id"], "app/A.php#A::edit");
        assert!(
            text(&report)
                .contains("note: test search stopped at the hop/visit limit for 1 symbol(s)")
        );
        assert!(!text(&sample()).contains("note: test search"));
    }

    #[test]
    fn cochange_partners_are_one_line_per_file_and_a_json_key_only_when_present() {
        let mut report = sample();
        assert!(!text(&report).contains("together"));
        assert!(!compact(&report).contains("together"));
        let none: Value = serde_json::from_str(&to_json(&report)).unwrap();
        assert!(none["files"][0].get("cochange").is_none());
        report.files[0].together = vec![
            crate::impact::Together {
                file: "app/Http/Requests/StoreX.php".into(),
                together: 7,
                of: 9,
            },
            crate::impact::Together {
                file: "resources/js/Pages/X.vue".into(),
                together: 5,
                of: 9,
            },
        ];
        let line = "usually changed together: app/Http/Requests/StoreX.php (7/9) · resources/js/Pages/X.vue (5/9)";
        assert_eq!(text(&report).matches(line).count(), 1);
        assert!(text(&report).contains(&format!("\n  {line}\n")));
        assert_eq!(compact(&report).matches(line).count(), 1);
        let value: Value = serde_json::from_str(&to_json(&report)).unwrap();
        assert_eq!(
            value["files"][0]["cochange"][0]["file"],
            "app/Http/Requests/StoreX.php"
        );
        assert_eq!(value["files"][0]["cochange"][0]["together"], 7);
        assert_eq!(value["files"][0]["cochange"][1]["of"], 9);
        // the existing keys keep their place
        assert_eq!(value["files"][0]["status"], "modified");
    }
    #[test]
    fn text_lists_route_rules_callers_by_level_and_tests() {
        let out = text(&sample());
        assert!(
            out.lines().next().unwrap().contains("/nonexistent/project"),
            "{out}"
        );
        assert!(out.contains("impact: 1 "), "{out}");
        assert!(
            out.contains("app/Http/Controllers/OrganizationsController.php\n"),
            "{out}"
        );
        assert!(
            out.contains("OrganizationsController::destroy()  L94-99  ("),
            "{out}"
        );
        assert!(
            out.contains("route DELETE /organizations/{organization} (organizations.destroy)"),
            "{out}"
        );
        assert!(out.contains("rules DestroyRequest: reason*, note"), "{out}");
        assert!(out.contains("A::edit L71 · B::index L20?"), "{out}");
        assert!(out.contains("depth 2: C::run L3"), "{out}");
        assert!(
            out.contains("    tests (2): tests/OrgTest.php: test_delete · test_purge? (3 hops)\n"),
            "{out}"
        );
        assert!(
            out.contains("run: php artisan test --filter 'test_delete'\n"),
            "{out}"
        );
        assert!(out.contains("README.md · composer.json"), "{out}");
        assert!(!out.contains("\n\n"), "no blank lines: {out}");
    }

    #[test]
    fn compact_is_one_line_per_symbol() {
        let out = compact(&sample());
        let symbol_lines: Vec<&str> = out.lines().filter(|l| l.contains("destroy()")).collect();
        assert_eq!(symbol_lines.len(), 1, "{out}");
        assert!(symbol_lines[0].contains(" 3 · "), "{out}");
        assert!(symbol_lines[0].ends_with(" 1"), "{out}");
    }

    #[test]
    fn an_empty_report_says_so() {
        let report = Report {
            root: PathBuf::from("/p"),
            files: Vec::new(),
            other: Vec::new(),
            unanalyzed: Vec::new(),
            deleted: Vec::new(),
            depth: 1,
            run: Vec::new(),
        };
        let out = text(&report);
        assert!(out.contains("impact: "), "{out}");
        assert_eq!(out.lines().count(), 2, "{out}");
    }

    #[test]
    fn a_long_compact_list_is_cut_with_a_count() {
        let long: String = (0..30).map(|n| format!("line {n}\n")).collect();
        let out = cap_at(long.clone(), 10, false);
        assert_eq!(out.lines().count(), 10);
        assert!(out.contains("+21"), "{out}");
        assert_eq!(cap_at(long.clone(), 10, true), long);
    }

    #[test]
    fn a_reference_is_marked_in_text_and_via_in_json() {
        let mut reference = caller("app/A.php", "A", "wire", 7, 1, false);
        reference.reference = true;
        let plain = caller("app/A.php", "A", "run", 9, 1, false);
        assert_eq!(caller_text(&reference), "A::wire L7 (ref)");
        assert_eq!(caller_text(&plain), "A::run L9");
        assert_eq!(caller_json(&reference)["via"], "reference");
        assert!(caller_json(&plain).get("via").is_none());
    }
}
