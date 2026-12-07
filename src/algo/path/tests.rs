//! Az út-keresés tesztjei: kézzel épített, többfájlos PHP-gráf.

use super::*;
use crate::model::{Call, Container, FileGraph, FileGraphBuilder, Method};

fn class(name: &str) -> Container {
    Container {
        kind: "class".to_owned(),
        name: name.to_owned(),
        line: 1,
        end_line: 99,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    }
}

fn method(container: &str, name: &str, line: u32) -> Method {
    Method {
        container: Some(container.to_owned()),
        name: name.to_owned(),
        line,
        end_line: Some(line + 2),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: None,
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

/// Egy hívás: (cél, feloldott, fogadó, sor).
type Spec<'a> = (&'a str, Option<&'a str>, Option<&'a str>, u32);

/// Egy `App` névterű fájl egy osztállyal, egy metódussal (az 5. soron) és a hívásaival.
fn file(path: &str, class_name: &str, name: &str, calls: &[Spec<'_>]) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(class(class_name));
    builder.method(method(class_name, name, 5));
    for &(target, resolved, on, line) in calls {
        let (kind, category) = if on.is_some() {
            ("method_call", "external_call")
        } else {
            ("static_call", "static_call")
        };
        builder.call(
            Call::new(kind, target, category)
                .at(line)
                .within(Some(class_name.to_owned()), Some(name.to_owned()))
                .resolved(resolved.map(str::to_owned))
                .on(on.map(str::to_owned)),
        );
    }
    (path.to_owned(), builder.build())
}

/// `Ctl::store` → `Svc::charge` / `Alt::run` → `Deep::go`; a `C0::m` → … → `C4::m` lánc; `Guessy::start` → (név
/// szerint) `Mailer::deliver`.
fn project() -> CallGraph {
    let mut files = vec![
        file(
            "/p/app/Ctl.php",
            "Ctl",
            "store",
            &[
                ("Svc::charge", Some("App\\Svc::charge"), None, 10),
                ("Alt::run", Some("App\\Alt::run"), None, 11),
            ],
        ),
        file(
            "/p/app/Svc.php",
            "Svc",
            "charge",
            &[("Deep::go", Some("App\\Deep::go"), None, 7)],
        ),
        file(
            "/p/app/Alt.php",
            "Alt",
            "run",
            &[("Deep::go", Some("App\\Deep::go"), None, 8)],
        ),
        file("/p/app/Deep.php", "Deep", "go", &[]),
        file(
            "/p/app/Guessy.php",
            "Guessy",
            "start",
            &[("deliver", None, Some("$m"), 6)],
        ),
        file("/p/app/Mailer.php", "Mailer", "deliver", &[]),
    ];
    for n in 0..5 {
        let next = format!("App\\C{}::m", n + 1);
        let calls: Vec<Spec<'_>> = if n < 4 {
            vec![("C::m", Some(next.as_str()), None, 9)]
        } else {
            Vec::new()
        };
        files.push(file(
            &format!("/p/app/C{n}.php"),
            &format!("C{n}"),
            "m",
            &calls,
        ));
    }
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

fn id(graph: &CallGraph, key: &str) -> Vec<NodeId> {
    vec![graph.node_of(key).unwrap_or_else(|| panic!("{key}"))]
}

fn labels(graph: &CallGraph, path: &Found) -> Vec<String> {
    path.nodes.iter().map(|&n| def_label(graph, n)).collect()
}

fn ident(path: &str) -> String {
    path.to_owned()
}

#[test]
fn the_shortest_certain_paths_are_found_with_their_alternatives() {
    let graph = project();
    let Outcome::Paths { paths, guess } = find(
        &graph,
        &id(&graph, "App\\Ctl::store"),
        &id(&graph, "App\\Deep::go"),
        6,
    ) else {
        panic!("path expected");
    };
    assert!(!guess);
    assert_eq!(paths.len(), 2);
    assert!(paths.iter().all(|p| p.hops() == 2 && p.guesses() == 0));
    let chains: Vec<Vec<String>> = paths.iter().map(|p| labels(&graph, p)).collect();
    assert!(chains.contains(&vec![
        "Ctl::store".into(),
        "Svc::charge".into(),
        "Deep::go".into()
    ]));
    assert!(chains.contains(&vec![
        "Ctl::store".into(),
        "Alt::run".into(),
        "Deep::go".into()
    ]));
    // a hívási hely a hívó fájlja és sora
    let first = &paths[0];
    assert_eq!(graph.file(first.edges[0].call_site.0), "/p/app/Ctl.php");
    assert!([10, 11].contains(&first.edges[0].call_site.1));
}

#[test]
fn the_depth_limit_decides_whether_a_path_exists() {
    let graph = project();
    let (from, to) = (id(&graph, "App\\C0::m"), id(&graph, "App\\C4::m"));
    assert!(matches!(
        find(&graph, &from, &to, 3),
        Outcome::Missing { .. }
    ));
    let Outcome::Paths { paths, .. } = find(&graph, &from, &to, 4) else {
        panic!("a 4-hop path fits depth 4");
    };
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].hops(), 4);
}

#[test]
fn a_name_only_edge_is_used_only_when_no_certain_path_exists_and_is_marked() {
    let graph = project();
    let Outcome::Paths { paths, guess } = find(
        &graph,
        &id(&graph, "App\\Guessy::start"),
        &id(&graph, "App\\Mailer::deliver"),
        6,
    ) else {
        panic!("guess path expected");
    };
    assert!(guess);
    assert_eq!(paths[0].hops(), 1);
    assert_eq!(paths[0].guesses(), 1);
    let outcome = Outcome::Paths { paths, guess: true };
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "path Guessy::start → Mailer::deliver  (1 hop; ? = name-only guess)"
    );
    assert!(lines[1].ends_with(":6 ?"), "{text}");
}

#[test]
fn without_a_path_the_frontier_is_the_deepest_reached_nodes() {
    let graph = project();
    let outcome = find(
        &graph,
        &id(&graph, "App\\Ctl::store"),
        &id(&graph, "App\\Mailer::deliver"),
        6,
    );
    let Outcome::Missing { frontier, capped } = &outcome else {
        panic!("no path expected");
    };
    assert!(!capped);
    let names: Vec<String> = frontier.iter().map(|&n| def_label(&graph, n)).collect();
    assert_eq!(names, ["Deep::go", "Svc::charge", "Alt::run"]);
    let text = render(
        &graph,
        &outcome,
        ("Ctl::store", "Mailer::deliver"),
        6,
        &ident,
        Lang::En,
    );
    assert!(
        text.starts_with("? no path Ctl::store → Mailer::deliver within depth 6\n"),
        "{text}"
    );
    assert!(
        text.contains("reached: Deep::go /p/app/Deep.php:5"),
        "{text}"
    );
    assert!(
        text.contains("(--depth 8 / callers Mailer::deliver)"),
        "{text}"
    );
}

#[test]
fn the_rendered_path_lists_call_sites_the_definition_and_alternatives() {
    let graph = project();
    let outcome = find(
        &graph,
        &id(&graph, "App\\Ctl::store"),
        &id(&graph, "App\\Deep::go"),
        6,
    );
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "path Ctl::store → Deep::go  (2 hops)", "{text}");
    assert!(lines[1].starts_with("1. Ctl::store "), "{text}");
    assert!(lines[1].contains("/p/app/Ctl.php:1"), "{text}");
    assert!(lines[3].ends_with("/p/app/Deep.php:5"), "{text}");
    assert!(lines[4].starts_with("alt: Ctl::store → "), "{text}");
    assert_eq!(lines.len(), 5, "{text}");
}

#[test]
fn a_one_hop_path_counts_hops_in_the_language_of_the_output() {
    let graph = project();
    let outcome = find(
        &graph,
        &id(&graph, "App\\Svc::charge"),
        &id(&graph, "App\\Deep::go"),
        6,
    );
    let hu = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::Hu);
    assert!(
        hu.starts_with("path Svc::charge → Deep::go  (1 ugrás)"),
        "{hu}"
    );
    let en = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    assert!(
        en.starts_with("path Svc::charge → Deep::go  (1 hop)"),
        "{en}"
    );
}
