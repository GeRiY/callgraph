//! A hívásgráf és a belépési pontok tesztjei: kis, többfájlos PHP-projekt kézzel épített gráfokból.

use super::*;
use crate::model::{Call, Container, FileGraph, FileGraphBuilder, Method};

fn container(kind: &str, name: &str, implements: &[&str]) -> Container {
    Container {
        kind: kind.to_owned(),
        name: name.to_owned(),
        line: 1,
        end_line: 99,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: (!implements.is_empty())
            .then(|| implements.iter().map(|name| (*name).to_owned()).collect()),
        traits: None,
        doc: None,
    }
}

fn method(container: &str, name: &str, line: u32, is_abstract: bool) -> Method {
    Method {
        container: Some(container.to_owned()),
        name: name.to_owned(),
        line,
        end_line: Some(line + 2),
        visibility: None,
        is_static: false,
        is_abstract,
        kind: None,
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

/// Egy `App` névterű fájl egy konténerrel és metódusaival.
fn class_file(
    path: &str,
    kind: &str,
    name: &str,
    implements: &[&str],
    methods: &[(&str, bool)],
) -> FileGraph {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(container(kind, name, implements));
    for (at, (method_name, is_abstract)) in methods.iter().enumerate() {
        builder.method(method(name, method_name, 3 + 4 * at as u32, *is_abstract));
    }
    builder.build()
}

fn call(kind: &str, target: &str, resolved: Option<&str>, on: Option<&str>, line: u32) -> Call {
    Call::new(kind, target, "external_call")
        .at(line)
        .within(Some("Service".to_owned()), Some("run".to_owned()))
        .resolved(resolved.map(str::to_owned))
        .on(on.map(str::to_owned))
}

fn project() -> Vec<(String, FileGraph)> {
    let repo = class_file(
        "/p/app/Repo.php",
        "interface",
        "Repo",
        &[],
        &[("save", true)],
    );
    let sql = class_file(
        "/p/app/SqlRepo.php",
        "class",
        "SqlRepo",
        &["Repo"],
        &[("__construct", false), ("save", false)],
    );
    let helper = class_file(
        "/p/app/Helper.php",
        "class",
        "Helper",
        &[],
        &[("help", false)],
    );
    let mailer = class_file(
        "/p/app/Mailer.php",
        "class",
        "Mailer",
        &[],
        &[("deliver", false), ("publish", false)],
    );
    let feed = class_file(
        "/p/app/Feed.php",
        "class",
        "Feed",
        &[],
        &[("publish", false)],
    );
    let mut service = FileGraphBuilder::new("/p/app/Service.php");
    service.namespace_if_unset(Some("App".to_owned()));
    service.container(container("class", "Service", &[]));
    service.method(method("Service", "run", 5, false));
    service.call(call(
        "static_call",
        "Repo::save",
        Some("App\\Repo::save"),
        None,
        6,
    ));
    service.call(call(
        "static_call",
        "Helper::help",
        Some("App\\Helper::help"),
        None,
        7,
    ));
    service.call(call("method_call", "deliver", None, Some("$mailer"), 8));
    service.call(call("method_call", "publish", None, Some("$x"), 9));
    service.call(call("static_call", "DB::table", None, None, 10));
    let mut test = FileGraphBuilder::new("/p/tests/ServiceTest.php");
    test.namespace_if_unset(Some("Tests".to_owned()));
    test.container(container("class", "ServiceTest", &[]));
    test.method(method("ServiceTest", "test_run", 4, false));
    test.call(
        Call::new("static_call", "Service::run", "internal_helper")
            .at(5)
            .within(Some("ServiceTest".to_owned()), Some("test_run".to_owned()))
            .resolved(Some("App\\Service::run".to_owned())),
    );
    [
        ("/p/app/Repo.php", repo),
        ("/p/app/SqlRepo.php", sql),
        ("/p/app/Helper.php", helper),
        ("/p/app/Mailer.php", mailer),
        ("/p/app/Feed.php", feed),
        ("/p/app/Service.php", service.build()),
        ("/p/tests/ServiceTest.php", test.build()),
    ]
    .into_iter()
    .map(|(path, graph)| (path.to_owned(), graph))
    .collect()
}

fn build() -> CallGraph {
    let files = project();
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

fn edge_to(graph: &CallGraph, from: NodeId, to: NodeId) -> Option<Edge> {
    graph
        .callees(from)
        .iter()
        .find(|edge| edge.to == to)
        .copied()
}

#[test]
fn a_resolved_call_is_a_certain_edge() {
    let graph = build();
    let run = graph.node_of("App\\Service::run").unwrap();
    let help = graph.node_of("App\\Helper::help").unwrap();
    let edge = edge_to(&graph, run, help).unwrap();
    assert_eq!(edge.certainty, Certainty::Certain);
    assert_eq!(graph.file(edge.call_site.0), "/p/app/Service.php");
    assert_eq!(edge.call_site.1, 7);
    assert_eq!(graph.node(help).line, 3);
}

#[test]
fn an_interface_call_reaches_the_implementers_via() {
    let graph = build();
    let run = graph.node_of("App\\Service::run").unwrap();
    let interface = graph.node_of("App\\Repo::save").unwrap();
    let sql = graph.node_of("App\\SqlRepo::save").unwrap();
    assert_eq!(
        edge_to(&graph, run, interface).unwrap().certainty,
        Certainty::Certain
    );
    assert_eq!(edge_to(&graph, run, sql).unwrap().certainty, Certainty::Via);
}

#[test]
fn a_name_of_one_class_family_is_a_guess() {
    let graph = build();
    let run = graph.node_of("App\\Service::run").unwrap();
    let deliver = graph.node_of("App\\Mailer::deliver").unwrap();
    assert_eq!(
        edge_to(&graph, run, deliver).unwrap().certainty,
        Certainty::Guess
    );
}

#[test]
fn an_ambiguous_or_external_name_is_a_leaf() {
    let graph = build();
    let run = graph.node_of("App\\Service::run").unwrap();
    let leaves: Vec<(&str, Certainty)> = graph
        .callees(run)
        .iter()
        .filter(|edge| graph.node(edge.to).is_leaf())
        .map(|edge| (&*graph.node(edge.to).name, edge.certainty))
        .collect();
    // a `publish` két, egymással nem rokon osztályban is van: nem találgatható
    assert!(leaves.contains(&("?::publish", Certainty::Certain)));
    assert!(leaves.contains(&("DB::table", Certainty::Certain)));
    assert_eq!(leaves.len(), 2);
}

#[test]
fn callers_and_callees_are_symmetric() {
    let graph = build();
    for from in graph.ids() {
        for edge in graph.callees(from) {
            assert!(
                graph
                    .callers(edge.to)
                    .any(|(caller, back)| caller == from && back == edge),
                "missing back edge"
            );
        }
    }
    let total: usize = graph.ids().map(|node| graph.callers(node).count()).sum();
    assert_eq!(total, graph.edge_count());
}

#[test]
fn nodes_are_found_by_key() {
    let graph = build();
    assert!(graph.node_of("App\\Helper::help").is_some());
    assert!(graph.node_of("\\App\\Helper::help").is_some());
    assert!(graph.node_of("App\\Helper::nothing").is_none());
    let node = graph.node(graph.node_of("App\\SqlRepo::save").unwrap());
    assert_eq!(node.container.as_deref(), Some("SqlRepo"));
    assert_eq!(&*node.name, "save");
    assert!(graph.len() >= 9);
}

#[test]
fn entry_kinds_cover_tests_and_magic_methods() {
    let graph = build();
    let test = graph.node_of("Tests\\ServiceTest::test_run").unwrap();
    assert_eq!(entry_kinds(&graph, test), [EntryKind::Test]);
    let construct = graph.node_of("App\\SqlRepo::__construct").unwrap();
    assert_eq!(entry_kinds(&graph, construct), [EntryKind::Magic]);
    let help = graph.node_of("App\\Helper::help").unwrap();
    assert!(entry_kinds(&graph, help).is_empty());
}
