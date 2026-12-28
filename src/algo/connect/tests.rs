//! Az összekötő fa tesztjei: kézzel épített, osztályonként egy `m` metódusú gráfok.

use super::*;
use crate::algo::fixtures::{borrowed, class};

fn ident(path: &str) -> String {
    path.to_owned()
}

fn no_links(_: &str, _: &str) -> Option<String> {
    None
}

/// Osztályonként egy `m` metódus; a második elem a hívottak osztályai (a hívás sora 10-től).
fn graph(specs: &[(&str, &[&str])]) -> CallGraph {
    let files: Vec<_> = specs
        .iter()
        .map(|(name, calls)| {
            let calls: Vec<(String, u32)> = calls
                .iter()
                .enumerate()
                .map(|(i, callee)| (format!("App\\{callee}::m"), 10 + i as u32))
                .collect();
            let calls: Vec<(&str, u32)> = calls.iter().map(|(c, l)| (c.as_str(), *l)).collect();
            class(
                &format!("/p/app/{name}.php"),
                name,
                &[("m", 5, calls.as_slice())],
            )
        })
        .collect();
    CallGraph::build(borrowed(&files))
}

fn symbols<'a>(graph: &CallGraph, names: &[&'a str]) -> Vec<(&'a str, Vec<NodeId>)> {
    names
        .iter()
        .map(|&name| {
            let node = graph.node_of(&format!("App\\{name}::m")).expect(name);
            (name, vec![node])
        })
        .collect()
}

fn terminals(symbols: &[(&str, Vec<NodeId>)]) -> Vec<Vec<NodeId>> {
    symbols.iter().map(|(_, nodes)| nodes.clone()).collect()
}

fn text(
    graph: &CallGraph,
    names: &[&str],
    depth: usize,
    links: &dyn Fn(&str, &str) -> Option<String>,
) -> String {
    let symbols = symbols(graph, names);
    let found = connect(graph, &terminals(&symbols), depth);
    render(
        graph,
        &found,
        &symbols,
        (depth, false),
        links,
        &ident,
        Lang::En,
    )
}

#[test]
fn a_star_is_connected_through_its_centre_with_the_call_directions() {
    let graph = graph(&[
        ("A", &[]),
        ("B", &[]),
        ("C", &[]),
        ("Center", &["A", "B", "C"]),
    ]);
    let out = text(&graph, &["A", "B", "C"], 6, &no_links);
    assert_eq!(
        out,
        "connect 3 symbols · 4 nodes · 3 hops\n\
         A::m  /p/app/A.php:5 *\n\
         \x20 ← Center::m  /p/app/Center.php:10\n\
         \x20   → B::m  /p/app/Center.php:11 *\n\
         \x20   → C::m  /p/app/Center.php:12 *\n"
    );
}

#[test]
fn a_chain_is_one_line_per_node_and_the_depth_limit_decides() {
    let graph = graph(&[
        ("C0", &["C1"]),
        ("C1", &["C2"]),
        ("C2", &["C3"]),
        ("C3", &["C4"]),
        ("C4", &[]),
    ]);
    let out = text(&graph, &["C0", "C3"], 6, &no_links);
    assert_eq!(
        out,
        "connect 2 symbols · 4 nodes · 3 hops\n\
         C0::m  /p/app/C0.php:5 *\n\
         \x20 → C1::m  /p/app/C0.php:10\n\
         \x20   → C2::m  /p/app/C1.php:10\n\
         \x20     → C3::m  /p/app/C2.php:10 *\n"
    );
    // 4 ugrás kell, 3 mélységgel nincs kapcsolat
    let near = text(&graph, &["C0", "C4"], 3, &no_links);
    assert!(
        near.contains("missing: C4 (no link within 3 hops"),
        "{near}"
    );
    let far = text(&graph, &["C0", "C4"], 4, &no_links);
    assert!(
        far.starts_with("connect 2 symbols · 5 nodes · 4 hops"),
        "{far}"
    );
}

#[test]
fn a_hub_is_avoided_when_a_quiet_method_connects_just_as_well() {
    // A-t és B-t egyaránt hívja a `Hub` (ami még tucatnyi másikat is) és a `Small` (közös hívó: fel, majd le)
    let noise: Vec<String> = (0..12).map(|n| format!("N{n}")).collect();
    let mut hub_calls: Vec<&str> = vec!["A", "B"];
    hub_calls.extend(noise.iter().map(String::as_str));
    let mut specs: Vec<(&str, Vec<&str>)> = vec![
        ("A", vec![]),
        ("B", vec![]),
        ("Hub", hub_calls),
        ("Small", vec!["A", "B"]),
    ];
    for name in &noise {
        specs.push((name.as_str(), vec![]));
    }
    let specs: Vec<(&str, &[&str])> = specs
        .iter()
        .map(|(name, calls)| (*name, calls.as_slice()))
        .collect();
    let graph = graph(&specs);
    let out = text(&graph, &["A", "B"], 6, &no_links);
    assert!(out.contains("Small::m"), "{out}");
    assert!(!out.contains("Hub::m"), "{out}");
}

#[test]
fn an_unreachable_symbol_is_reported_with_the_nearest_node_or_a_file_link() {
    let graph = graph(&[("A", &["B"]), ("B", &[]), ("Z", &[])]);
    let out = text(&graph, &["A", "B", "Z"], 6, &no_links);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "connect 3 symbols · 2 nodes · 1 hops");
    assert!(
        lines[lines.len() - 1].starts_with("missing: Z (no link within 6 hops"),
        "{out}"
    );
    // a hívás nélküli fájl-kapcsolat `≈` sor, nem `missing`
    let linked = text(&graph, &["A", "B", "Z"], 6, &|a, _| {
        (a == "/p/app/Z.php").then(|| "usually changed together (4 commits)".to_owned())
    });
    assert!(
        linked.ends_with("≈ Z ~ A: usually changed together (4 commits)\n"),
        "{linked}"
    );
    assert!(!linked.contains("missing"), "{linked}");
}

#[test]
fn the_result_is_deterministic_and_the_tree_is_capped_without_full() {
    let star = graph(&[
        ("A", &[]),
        ("B", &[]),
        ("C", &[]),
        ("Center", &["A", "B", "C"]),
    ]);
    assert_eq!(
        text(&star, &["B", "C", "A"], 6, &no_links),
        text(&star, &["B", "C", "A"], 6, &no_links)
    );
    // sok szimbólum: 25 sor `--full` nélkül, a végén a „+N” sor; `--full`-lal mind
    let names: Vec<String> = (0..30).map(|n| format!("Q{n}")).collect();
    let leaves: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut specs: Vec<(&str, &[&str])> = leaves.iter().map(|&name| (name, &[][..])).collect();
    specs.push(("Hub", leaves.as_slice()));
    let big = graph(&specs);
    let symbols = symbols(&big, &leaves);
    let found = connect(&big, &terminals(&symbols), 6);
    let capped = render(
        &big,
        &found,
        &symbols,
        (6, false),
        &no_links,
        &ident,
        Lang::En,
    );
    assert_eq!(capped.lines().count(), MAX_LINES, "{capped}");
    assert!(capped.trim_end().ends_with("more (--full)"), "{capped}");
    let all = render(
        &big,
        &found,
        &symbols,
        (6, true),
        &no_links,
        &ident,
        Lang::En,
    );
    assert!(all.lines().count() > MAX_LINES, "{all}");
}

#[test]
fn a_file_level_registration_node_is_never_an_intermediate_node() {
    // a route-fájl `__top__` csomópontja „hívja” az összes akciót: két akció között nem kapcsolat
    let files = vec![
        class("/p/app/A.php", "A", &[("m", 5, &[])]),
        class("/p/app/B.php", "B", &[("m", 5, &[])]),
        class(
            "/p/app/R.php",
            "R",
            &[("__top__", 5, &[("App\\A::m", 10), ("App\\B::m", 11)])],
        ),
    ];
    let graph = CallGraph::build(borrowed(&files));
    let out = text(&graph, &["A", "B"], 6, &no_links);
    assert!(out.contains("missing: B"), "{out}");
    assert!(!out.contains("__top__"), "{out}");
}

#[test]
fn two_callers_of_one_callee_are_not_connected_but_two_callees_of_one_caller_are() {
    // `A → Y ← B`: „mindketten hívják Y-t" nem összefüggés
    let graph = graph(&[("A", &["Y"]), ("B", &["Y"]), ("Y", &[])]);
    let symbols = symbols(&graph, &["A", "B"]);
    let found = connect(&graph, &terminals(&symbols), 6);
    assert_eq!(found.missing, vec![1], "{found:?}");
    let out = text(&graph, &["A", "B"], 6, &no_links);
    assert!(out.contains("missing: B"), "{out}");
    // `A ← X → B`: „X mindkettőt hívja" igen
    let graph = graph_of_common_caller();
    let found = connect(&graph, &terminals(&symbols_of(&graph)), 6);
    assert!(found.missing.is_empty(), "{found:?}");
}

fn graph_of_common_caller() -> CallGraph {
    graph(&[("A", &[]), ("B", &[]), ("X", &["A", "B"])])
}

fn symbols_of(graph: &CallGraph) -> Vec<(&'static str, Vec<NodeId>)> {
    symbols(graph, &["A", "B"])
}
