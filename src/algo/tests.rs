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

/// Egy nem PHP fájl: a fájl-szintű (`module`) konténere, a definíciói (konténer, név), az importjai és a hívásai.
fn source_file(
    path: &str,
    module: Option<&str>,
    defs: &[(&str, &str)],
    imports: &[(&str, &str)],
    calls: Vec<Call>,
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.module(module.map(str::to_owned));
    let top = defs.first().map_or("", |(owner, _)| *owner);
    builder.container(container("module", top, &[]));
    for (at, (owner, name)) in defs.iter().enumerate() {
        if *owner != top && !defs[..at].iter().any(|(other, _)| other == owner) {
            builder.container(container("class", owner, &[]));
        }
        builder.method(method(owner, name, 2 + 3 * at as u32, false));
    }
    for (alias, full) in imports {
        builder.import((*alias).to_owned(), (*full).to_owned());
    }
    for call in calls {
        builder.call(call);
    }
    (path.to_owned(), builder.build())
}

fn file_call(
    kind: &str,
    target: &str,
    resolved: Option<&str>,
    within: (&str, &str),
    line: u32,
) -> Call {
    Call::new(kind, target, "module_use")
        .at(line)
        .within(Some(within.0.to_owned()), Some(within.1.to_owned()))
        .resolved(resolved.map(str::to_owned))
}

fn build_from(files: &[(String, FileGraph)]) -> CallGraph {
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

/// Biztos él van-e a két (szimbólum-kulcsú) definíció között.
fn certain(graph: &CallGraph, from: &str, to: &str) -> bool {
    let from = graph
        .node_of(from)
        .unwrap_or_else(|| panic!("no node {from}"));
    let to = graph.node_of(to).unwrap_or_else(|| panic!("no node {to}"));
    edge_to(graph, from, to).is_some_and(|edge| edge.certainty == Certainty::Certain)
}

/// A `from` hívottjai között van-e ilyen szövegű `Leaf`.
fn leaf(graph: &CallGraph, from: &str, text: &str) -> bool {
    let from = graph.node_of(from).unwrap();
    graph.callees(from).iter().any(|edge| {
        let node = graph.node(edge.to);
        node.is_leaf() && &*node.name == text
    })
}

#[test]
fn js_import_targets_are_file_keyed_edges() {
    let files = [
        source_file(
            "/p/src/lib/cart.ts",
            Some("src/lib/cart.ts"),
            &[
                ("cart", "sum"),
                ("Cart", "total"),
                ("Cart", "make"),
                ("Cart", "constructor"),
            ],
            &[],
            // osztály-metódusból a fájl modul-szintű függvénye
            vec![file_call("func_call", "sum", None, ("Cart", "total"), 6)],
        ),
        source_file(
            "/p/src/main.ts",
            Some("src/main.ts"),
            &[("main", "run")],
            &[("lib", "src/lib/cart.ts::*")],
            vec![
                file_call(
                    "func_call",
                    "sum",
                    Some("src/lib/cart.ts::sum"),
                    ("main", "run"),
                    3,
                ),
                file_call(
                    "method_call",
                    "Cart.make",
                    Some("src/lib/cart.ts::Cart.make"),
                    ("main", "run"),
                    4,
                ),
                file_call(
                    "new",
                    "Cart",
                    Some("src/lib/cart.ts::Cart"),
                    ("main", "run"),
                    5,
                ),
                // nem létező export és nem névtér-import előtag: `Leaf` marad
                file_call(
                    "func_call",
                    "gone",
                    Some("src/lib/cart.ts::gone"),
                    ("main", "run"),
                    6,
                ),
                file_call(
                    "method_call",
                    "api.total",
                    Some("src/lib/cart.ts::api.total"),
                    ("main", "run"),
                    7,
                ),
            ],
        ),
        // Windows-út, `\`-es modul-kulccsal; a névtér-import (`lib.sum`) a modul függvénye
        source_file(
            "C:\\p\\src\\win.ts",
            Some("src\\win.ts"),
            &[("win", "go")],
            &[("lib", "src/lib/cart.ts::*")],
            vec![file_call(
                "method_call",
                "lib.sum",
                Some("src\\lib\\cart.ts::lib.sum"),
                ("win", "go"),
                3,
            )],
        ),
    ];
    let graph = build_from(&files);
    assert!(certain(&graph, "Cart::total", "cart::sum"));
    assert!(certain(&graph, "main::run", "cart::sum"));
    assert!(certain(&graph, "main::run", "Cart::make"));
    assert!(certain(&graph, "main::run", "Cart::constructor"));
    assert!(certain(&graph, "win::go", "cart::sum"));
    assert!(leaf(&graph, "main::run", "src/lib/cart.ts::gone"));
    assert!(leaf(&graph, "main::run", "src/lib/cart.ts::api.total"));
}

#[test]
fn module_functions_resolve_across_files_in_python_go_swift_and_kotlin() {
    let files = [
        // Python: `from pkg.util.helpers import slug`, `from pkg.util import helpers` (Windows-utakkal)
        source_file(
            "C:\\p\\pkg\\util\\helpers.py",
            None,
            &[("helpers.py", "slug"), ("Exporter", "write")],
            &[],
            vec![file_call(
                "func_call",
                "slug",
                None,
                ("Exporter", "write"),
                6,
            )],
        ),
        source_file(
            "C:\\p\\app\\main.py",
            None,
            &[("main.py", "run")],
            &[
                ("slug", "pkg.util.helpers.slug"),
                ("helpers", "pkg.util.helpers"),
            ],
            vec![
                file_call("func_call", "slug", None, ("main.py", "run"), 5),
                file_call("method_call", "helpers.slug", None, ("main.py", "run"), 6),
                // nem importált modul
                file_call("method_call", "os.getcwd", None, ("main.py", "run"), 7),
            ],
        ),
        // Go: az importált csomag mappája és a saját csomag másik fájlja
        source_file(
            "/p/goapp/util/util.go",
            None,
            &[("util.go", "Slug"), ("Store", "Save")],
            &[],
            vec![file_call("func_call", "Slug", None, ("Store", "Save"), 7)],
        ),
        source_file(
            "/p/goapp/helper.go",
            None,
            &[("helper.go", "helper")],
            &[],
            Vec::new(),
        ),
        // más csomag azonos nevű függvénye és egy szabványos könyvtárra hasonlító mappa: nem jelölt
        source_file(
            "/p/other/helper.go",
            None,
            &[("helper.go", "helper")],
            &[],
            Vec::new(),
        ),
        source_file(
            "/p/goapp/strings/case.go",
            None,
            &[("case.go", "ToUpper")],
            &[],
            Vec::new(),
        ),
        source_file(
            "/p/goapp/main.go",
            None,
            &[("main.go", "main")],
            &[("util", "example.com/goapp/util"), ("strings", "strings")],
            vec![
                file_call("method_call", "util.Slug", None, ("main.go", "main"), 6),
                file_call("func_call", "helper", None, ("main.go", "main"), 7),
                file_call(
                    "method_call",
                    "strings.ToUpper",
                    None,
                    ("main.go", "main"),
                    8,
                ),
            ],
        ),
        // Swift / Kotlin: az egyetlen ilyen nevű globális függvény
        source_file(
            "/p/ios/A.swift",
            None,
            &[("A.swift", "slug")],
            &[],
            Vec::new(),
        ),
        source_file(
            "/p/ios/B.swift",
            None,
            &[("B.swift", "show")],
            &[],
            vec![file_call("func_call", "slug", None, ("B.swift", "show"), 2)],
        ),
        source_file("/p/kt/A.kt", None, &[("A.kt", "slug")], &[], Vec::new()),
        source_file("/p/kt/C.kt", None, &[("C.kt", "twice")], &[], Vec::new()),
        source_file("/p/kt/D.kt", None, &[("D.kt", "twice")], &[], Vec::new()),
        source_file(
            "/p/kt/B.kt",
            None,
            &[("B.kt", "show")],
            &[],
            vec![
                file_call("func_call", "slug", None, ("B.kt", "show"), 2),
                // két fájl is definiálja: nem dönthető el
                file_call("func_call", "twice", None, ("B.kt", "show"), 3),
            ],
        ),
    ];
    let graph = build_from(&files);
    let node = |path: &str, name: &str| {
        graph
            .ids()
            .find(|&id| {
                let info = graph.node(id);
                !info.is_leaf() && &*info.name == name && graph.node_file(id) == path
            })
            .unwrap_or_else(|| panic!("no node {path}::{name}"))
    };
    let linked = |from: NodeId, to: NodeId| {
        edge_to(&graph, from, to).is_some_and(|edge| edge.certainty == Certainty::Certain)
    };
    let py_slug = node("C:\\p\\pkg\\util\\helpers.py", "slug");
    assert!(linked(
        node("C:\\p\\pkg\\util\\helpers.py", "write"),
        py_slug
    ));
    let py_run = node("C:\\p\\app\\main.py", "run");
    assert_eq!(
        graph
            .callees(py_run)
            .iter()
            .filter(|edge| edge.to == py_slug)
            .count(),
        2
    );
    let go_slug = node("/p/goapp/util/util.go", "Slug");
    let go_main = node("/p/goapp/main.go", "main");
    assert!(linked(node("/p/goapp/util/util.go", "Save"), go_slug));
    assert!(linked(go_main, go_slug));
    assert!(linked(go_main, node("/p/goapp/helper.go", "helper")));
    assert!(!linked(go_main, node("/p/other/helper.go", "helper")));
    assert!(!linked(
        go_main,
        node("/p/goapp/strings/case.go", "ToUpper")
    ));
    assert!(linked(
        node("/p/ios/B.swift", "show"),
        node("/p/ios/A.swift", "slug")
    ));
    let kt_show = node("/p/kt/B.kt", "show");
    assert!(linked(kt_show, node("/p/kt/A.kt", "slug")));
    assert!(!linked(kt_show, node("/p/kt/C.kt", "twice")));
    assert!(!linked(kt_show, node("/p/kt/D.kt", "twice")));
}

#[test]
fn a_composable_member_resolves_to_its_inner_function() {
    // `return { load, refresh: load }`: a hivatkozás-hívás `args`-ában a kulcs (`refresh`)
    let alias = file_call("func_call", "load", None, ("useX", "useX"), 9)
        .reference()
        .with_args(Some(vec!["refresh".to_owned()]));
    let files = [
        source_file(
            "/p/src/useX.js",
            Some("src/useX.js"),
            &[
                ("useX", "useX"),
                ("useX", "useX.load"),
                ("useX", "useX.run"),
            ],
            &[],
            vec![
                alias,
                // a saját fájl composable-ja (`::` nélküli feloldás)
                file_call(
                    "func_call",
                    "load",
                    Some("useX().load"),
                    ("useX", "useX.run"),
                    7,
                ),
            ],
        ),
        source_file(
            "/p/src/Page.vue",
            Some("src/Page.vue"),
            &[("Page", "go")],
            &[],
            vec![
                file_call(
                    "func_call",
                    "load",
                    Some("src/useX.js::useX().load"),
                    ("Page", "go"),
                    3,
                ),
                file_call(
                    "func_call",
                    "refresh",
                    Some("src/useX.js::useX().refresh"),
                    ("Page", "go"),
                    4,
                ),
                // feloldatlan alias-os import (nincs jsconfig `paths`): a fájl kulcsa a végével egyezik
                file_call(
                    "func_call",
                    "run",
                    Some("@/useX::useX().run"),
                    ("Page", "go"),
                    5,
                ),
                file_call(
                    "func_call",
                    "gone",
                    Some("src/useX.js::useX().gone"),
                    ("Page", "go"),
                    6,
                ),
            ],
        ),
    ];
    let graph = build_from(&files);
    assert!(certain(&graph, "Page::go", "useX::useX.load"));
    assert!(certain(&graph, "Page::go", "useX::useX.run"));
    assert!(certain(&graph, "useX::useX.run", "useX::useX.load"));
    let from = graph.node_of("Page::go").unwrap();
    let load = graph.node_of("useX::useX.load").unwrap();
    // a `load` és az alias (`refresh`) két hívási helye is ide fut
    let sites: Vec<u32> = graph
        .callees(from)
        .iter()
        .filter(|edge| edge.to == load)
        .map(|edge| edge.call_site.1)
        .collect();
    assert_eq!(sites, [3, 4]);
    // ismeretlen tag: `Leaf`
    assert!(leaf(&graph, "Page::go", "src/useX.js::useX().gone"));
}

#[test]
fn a_composable_member_resolves_through_a_windows_style_import_path() {
    // Windowson a feloldott import-út előtagja / elválasztója eltérhet a fájl kulcsától
    let files = [
        source_file(
            "C:\\p\\resources\\js\\composables\\useContacts.js",
            Some("resources\\js\\composables\\useContacts.js"),
            &[
                ("useContacts", "useContacts"),
                ("useContacts", "useContacts.load"),
            ],
            &[],
            vec![],
        ),
        source_file(
            "C:\\p\\resources\\js\\pages\\Api.vue",
            Some("resources\\js\\pages\\Api.vue"),
            &[("Api", "go")],
            &[],
            vec![file_call(
                "func_call",
                "load",
                Some("resources/js/composables/useContacts::useContacts().load"),
                ("Api", "go"),
                3,
            )],
        ),
    ];
    let graph = build_from(&files);
    assert!(certain(&graph, "Api::go", "useContacts::useContacts.load"));
}
