//! Az outline procedurális ága (nincs class / interface / trait): a callgraph jq-szűrőjének mása —
//! kategóriánkénti célok, a felső szintű elágazások, végül a hívások soronként.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::i18n::Lang;
use crate::query::QueryResult;
use crate::query::snippet::{self, SourceLines};

/// A PHP-fájl felső szintű függvényei (`function f() {}`, konténer nélkül): `functions (N):` és soronként
/// `név(paraméterek)  Lx-y`. Más nyelvnél, vagy ha nincs függvény, nem ír semmit.
pub(super) fn functions(row: &QueryResult, s: &mut String, lang: Lang) {
    listed_functions(row, s, lang);
    // a fájl szintű closure-ök (Pest-tesztek, route-closure-ök): a függvények után
    super::outline_closures::file_level(row, lang, s);
}

fn listed_functions(row: &QueryResult, s: &mut String, lang: Lang) {
    let g = &row.graph;
    if !g.file.to_ascii_lowercase().ends_with(".php") {
        return;
    }
    let mut list: Vec<_> = g
        .methods
        .iter()
        .filter(|m| m.container.is_none() && m.kind.as_deref() == Some("function"))
        .filter(|m| row.methods.as_ref().is_none_or(|ms| ms.contains(&m.name)))
        .collect();
    if list.is_empty() {
        return;
    }
    list.sort_by_key(|m| m.line);
    writeln!(s, "  functions ({}):", list.len()).unwrap();
    for m in list {
        let mut line = String::new();
        super::outline::method_line(&mut line, m);
        s.push_str("  ");
        s.push_str(&line);
        super::outline_closures::lines(g, None, &m.name, 4, lang, s);
    }
}

/// `source`: a `--grep` nézetben a sor + a forrássor (`L12  f │ f($x);`) a „hívások sorrendben” listában.
/// `show_std` nélkül a szabványkönyvtári / beépített hívások (`native_*`) kimaradnak a kategória-sorokból és a
/// „hívások sorrendben” listából; a végén egy `(+N std calls, --full)` sor jelzi a számukat.
pub(super) fn procedural(
    row: &QueryResult,
    s: &mut String,
    lang: Lang,
    source: Option<&SourceLines>,
    show_std: bool,
) {
    let g = &row.graph;
    let listed = |c: &crate::model::Call| {
        c.kind != "closure" && (show_std || !super::outline::is_std_category(&c.category))
    };
    let calls = source.map(|lines| (row, lines));
    // PHP konfig- / nyelvfájl (`return [ … ];`): a kulcs-útvonalak, mint a JSON-fájlnál
    let keys = super::outline_config::keys(row, lang);
    if g.calls.is_empty() {
        s.push_str(lang.pick(
            "(no class/interface/trait, and no calls either)\n",
            "(nincs class/interface/trait, és nincs hívás sem)\n",
        ));
        if let Some(keys) = keys {
            s.push_str(&keys);
        }
        functions(row, s, lang);
        return;
    }
    s.push_str(lang.pick(
        "(procedural file — no class/interface/trait)\n",
        "(procedurális fájl — nincs class/interface/trait)\n",
    ));
    if let Some(keys) = keys {
        s.push_str(&keys);
    }
    functions(row, s, lang);
    // az elmaradt szabványkönyvtári / beépített hívások egyedi céljai
    let hidden: BTreeSet<String> = g
        .calls
        .iter()
        .filter(|&c| !listed(c) && c.kind != "closure")
        .map(call_target)
        .collect();
    category_lines(row, s, lang, &listed);
    flow_lines(row, s, lang);
    calls_in_order(row, s, lang, calls, &listed);
    let hidden: Vec<String> = hidden.into_iter().collect();
    super::outline::std_hidden_line(s, &hidden, lang, false);
}

/// A hívás célja: a feloldott név, különben a nyers.
fn call_target(c: &crate::model::Call) -> String {
    c.resolved.clone().unwrap_or_else(|| c.target.clone())
}

/// A kategóriánkénti célok; a csomaghoz rendelt külső hívások külön sorban, a csomag címkéjével (`guzzle: …`;
/// csomagtérkép nélkül nincs).
fn category_lines(
    row: &QueryResult,
    s: &mut String,
    lang: Lang,
    listed: &dyn Fn(&crate::model::Call) -> bool,
) {
    let g = &row.graph;
    let mut groups: BTreeMap<(&str, Option<String>), BTreeSet<String>> = BTreeMap::new();
    for c in g.calls.iter().filter(|&c| listed(c)) {
        // Inertia render-hívásnál (`Route::inertia`) a page-fájllal: `→ Pages/About.vue`
        groups
            .entry((c.category.as_str(), super::outline::package_label(row, c)))
            .or_default()
            .insert(super::outline::shown_target(row, c, lang));
    }
    let mut ordered: Vec<_> = groups.iter().collect();
    ordered.sort_by_key(|((category, _), _)| crate::model::category_rank(category));
    for ((category, label), targets) in ordered {
        let list: Vec<&str> = targets.iter().map(String::as_str).collect();
        let label = label
            .as_deref()
            .map(|label| format!("{label}: "))
            .unwrap_or_default();
        writeln!(s, "  {category} {label}{}", list.join(", ")).unwrap();
    }
}

/// A felső szintű elágazások (`conditionals:`), sor szerint.
fn flow_lines(row: &QueryResult, s: &mut String, lang: Lang) {
    let mut flows: Vec<_> = row
        .graph
        .control_flow
        .iter()
        .filter(|cf| cf.caller.as_deref() == Some("__top__"))
        .collect();
    flows.sort_by_key(|cf| cf.line);
    if !flows.is_empty() {
        s.push_str(lang.pick("  conditionals:\n", "  elágazások:\n"));
        for cf in flows {
            let branches: Vec<String> = cf
                .branches
                .iter()
                .map(|b| format!("L{}-{}", b.start_line, b.end_line))
                .collect();
            writeln!(
                s,
                "    L{}  {} ({})  {} {}",
                cf.line,
                cf.kind,
                cf.cond.as_deref().unwrap_or(""),
                lang.pick("branches:", "ágak:"),
                branches.join(", ")
            )
            .unwrap();
        }
    }
}

/// A hívások soronként (`calls in order:`), a célok rendezve, ismétlés nélkül.
fn calls_in_order(
    row: &QueryResult,
    s: &mut String,
    lang: Lang,
    calls: Option<(&QueryResult, &SourceLines)>,
    listed: &dyn Fn(&crate::model::Call) -> bool,
) {
    let g = &row.graph;
    // jq: unique_by([.line, .t]) | group_by(.line) — soronként a célok rendezve, ismétlés nélkül
    let mut by_line: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    for c in g.calls.iter().filter(|&c| listed(c)) {
        by_line.entry(c.line).or_default().insert(call_target(c));
    }
    // ha minden hívás beépített (és elmaradt), a lista fejléce sem kell
    if !by_line.is_empty() {
        s.push_str(lang.pick("  calls in order:\n", "  hívások sorrendben:\n"));
    }
    for (line, targets) in by_line {
        let list: Vec<&str> = targets.iter().map(String::as_str).collect();
        let Some((row, source)) = calls else {
            writeln!(s, "    L{line}  {}", list.join(", ")).unwrap();
            continue;
        };
        let via = g
            .calls
            .iter()
            .filter(|c| c.line == line)
            .find_map(|c| row.via_of(c));
        let code = source.get(&g.file, line);
        let marks = snippet::call_line(lang, line, via, code.as_deref());
        // `L12 via X │ kód` → `L12  célok via X │ kód` (a célok a sor után, mint a sima nézetben)
        let rest = marks.strip_prefix(&format!("L{line}")).unwrap_or("");
        writeln!(s, "    L{line}  {}{rest}", list.join(", ")).unwrap();
    }
}
