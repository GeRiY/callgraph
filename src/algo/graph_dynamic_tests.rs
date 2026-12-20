//! A hívásgráf találgatott élei: a dinamikus hívás céljai (konfig-térkép a lemezről, osztály-konstans térkép,
//! metódusnév-előtag), a ciklus-jelölés az éleken, és a ciklusváltozó lusta reláció-olvasásának éle.

use super::*;
use crate::model::{Constant, Container, FileGraphBuilder, LazyRead, LoopFact, Method, StringLit};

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

/// Egy fájl építője a `namespace` névtérben, egy osztállyal és a metódusaival (négy soronként).
fn class_file(path: &str, namespace: &str, name: &str, methods: &[&str]) -> FileGraphBuilder {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some(namespace.to_owned()));
    builder.container(class(name));
    for (at, method_name) in methods.iter().enumerate() {
        builder.method(method(name, method_name, 5 + 4 * at as u32));
    }
    builder
}

fn call(kind: &str, category: &str, target: &str, within: (&str, &str), line: u32) -> Call {
    Call::new(kind, target, category)
        .at(line)
        .within(Some(within.0.to_owned()), Some(within.1.to_owned()))
}

fn build(files: &[(String, FileGraph)]) -> CallGraph {
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

/// A `from` → `to` él, ha van: (bizonyosság, kategória, ciklusban áll-e).
fn edge(graph: &CallGraph, from: &str, to: &str) -> Option<(Certainty, &'static str, bool)> {
    let from = graph
        .node_of(from)
        .unwrap_or_else(|| panic!("no node {from}"));
    let to = graph.node_of(to).unwrap_or_else(|| panic!("no node {to}"));
    graph
        .callees(from)
        .iter()
        .find(|edge| edge.to == to)
        .map(|edge| (edge.certainty, category_name(edge.category), edge.in_loop))
}

#[test]
fn the_prefix_of_a_dynamic_method_name_is_read_from_the_marker() {
    assert_eq!(this_prefix("$this->{'on' . ucfirst($event)}"), Some("on"));
    assert_eq!(this_prefix("$this->{\"handle{$type}\"}"), Some("handle"));
    assert_eq!(this_prefix("$this->{ 'get' . $x }"), Some("get"));
    // nincs szöveges előtag, vagy más a fogadó
    assert_eq!(this_prefix("$this->{$method}"), None);
    assert_eq!(this_prefix("$this->$method"), None);
    assert_eq!(this_prefix("$obj->{'on' . $x}"), None);
    assert_eq!(this_prefix("$this->{'' . $x}"), None);
}

#[test]
fn config_keys_and_class_targets_are_parsed_from_text() {
    assert_eq!(
        config_key("workflow.actions."),
        Some(("workflow", vec!["actions".to_owned()]))
    );
    assert_eq!(config_key("payment"), Some(("payment", Vec::new())));
    assert_eq!(config_key("not a key"), None);
    assert_eq!(config_key(""), None);
    assert_eq!(
        class_targets(
            "['a' => ArchiveAction::class, 'b' => \\App\\X::class, 'c' => 'App\\Svc@run', 'd' => self::class]"
        ),
        vec![
            ("ArchiveAction".to_owned(), None),
            ("\\App\\X".to_owned(), None),
            ("App\\Svc".to_owned(), Some("run".to_owned())),
        ]
    );
}

#[test]
fn a_dynamic_method_name_with_a_prefix_guesses_the_own_methods() {
    let mut builder = class_file(
        "/p/app/Dispatcher.php",
        "App",
        "Dispatcher",
        &["notify", "onCancelled", "onPaid", "other"],
    );
    builder.call(call(
        "dynamic",
        "dynamic_call",
        "$this->{'on' . ucfirst($event)}",
        ("Dispatcher", "notify"),
        6,
    ));
    let files = [("/p/app/Dispatcher.php".to_owned(), builder.build())];
    let graph = build(&files);
    for target in ["App\\Dispatcher::onCancelled", "App\\Dispatcher::onPaid"] {
        assert_eq!(
            edge(&graph, "App\\Dispatcher::notify", target),
            Some((Certainty::Guess, "dynamic_call", false)),
            "{target}"
        );
    }
    assert_eq!(
        edge(&graph, "App\\Dispatcher::notify", "App\\Dispatcher::other"),
        None
    );
    // a jelölés (a `Leaf` él) megmarad a találgatott élek mellett
    let notify = graph.node_of("App\\Dispatcher::notify").unwrap();
    assert!(graph.callees(notify).iter().any(
        |edge| graph.node(edge.to).is_leaf() && category_name(edge.category) == "dynamic_call"
    ));
}

/// Egy ideiglenes projekt a lemezen: a konfig-fájlt a gráf-építés a rekord útjáról olvassa.
struct TempProject(std::path::PathBuf);

impl TempProject {
    fn new(config: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "callgraph-dynamic-edges-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::write(root.join("config").join("workflow.php"), config).unwrap();
        Self(root)
    }

    fn path(&self, rel: &str) -> String {
        let mut path = self.0.clone();
        for part in rel.split('/') {
            path.push(part);
        }
        path.to_string_lossy().into_owned()
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_dynamic_call_follows_the_config_map_the_method_reads() {
    let project = TempProject::new(
        "<?php\n\nreturn [\n    'actions' => [\n        'cancel' => 'App\\Services\\OrderService@cancel',\n        'archive' => \\App\\Workflow\\ArchiveAction::class,\n    ],\n    'other' => [\n        'x' => \\App\\Workflow\\Unrelated::class,\n    ],\n];\n",
    );
    let dispatcher_path = project.path("app/Workflow/Dispatcher.php");
    let mut dispatcher = class_file(
        &dispatcher_path,
        "App\\Workflow",
        "Dispatcher",
        &["run", "plain"],
    );
    dispatcher.call(call(
        "func_call",
        "global_helper",
        "config",
        ("Dispatcher", "run"),
        6,
    ));
    dispatcher.string(StringLit {
        container: Some("Dispatcher".to_owned()),
        caller: Some("run".to_owned()),
        line: 6,
        end_line: None,
        value: "workflow.actions.".to_owned(),
        inline: false,
    });
    dispatcher.call(
        call(
            "dynamic",
            "dynamic_call",
            "app($class)->{$method}",
            ("Dispatcher", "run"),
            7,
        )
        .looped(),
    );
    // konfig-olvasás nélküli metódus dinamikus hívása: nincs találgatás
    dispatcher.call(call(
        "dynamic",
        "dynamic_call",
        "app($class)->{$method}",
        ("Dispatcher", "plain"),
        11,
    ));
    let files = [
        (dispatcher_path, dispatcher.build()),
        (
            project.path("config/workflow.php"),
            FileGraphBuilder::new(project.path("config/workflow.php")).build(),
        ),
        (
            project.path("app/Services/OrderService.php"),
            class_file("x", "App\\Services", "OrderService", &["cancel", "refund"]).build(),
        ),
        (
            project.path("app/Workflow/ArchiveAction.php"),
            class_file("x", "App\\Workflow", "ArchiveAction", &["handle"]).build(),
        ),
        (
            project.path("app/Workflow/Unrelated.php"),
            class_file("x", "App\\Workflow", "Unrelated", &["handle"]).build(),
        ),
    ];
    let graph = build(&files);
    let run = "App\\Workflow\\Dispatcher::run";
    // `'Osztály@metódus'` → a metódus; `X::class` → `handle`; a ciklus-jelölés az élen
    for target in [
        "App\\Services\\OrderService::cancel",
        "App\\Workflow\\ArchiveAction::handle",
    ] {
        assert_eq!(
            edge(&graph, run, target),
            Some((Certainty::Guess, "dynamic_call", true)),
            "{target}"
        );
    }
    // csak az olvasott kulcs alatti értékek; a konfig-térkép nélküli metódus nem kap élt
    assert_eq!(
        edge(&graph, run, "App\\Services\\OrderService::refund"),
        None
    );
    assert_eq!(edge(&graph, run, "App\\Workflow\\Unrelated::handle"), None);
    let plain = "App\\Workflow\\Dispatcher::plain";
    assert_eq!(
        edge(&graph, plain, "App\\Services\\OrderService::cancel"),
        None
    );
}

#[test]
fn a_dynamic_call_follows_a_class_constant_map() {
    let mut builder = class_file("/p/app/Router.php", "App", "Router", &["dispatch"]);
    builder.import("Job".to_owned(), "App\\Jobs\\Job".to_owned());
    builder.constant(Constant {
        container: Some("Router".to_owned()),
        kind: "const".to_owned(),
        name: "HANDLERS".to_owned(),
        line: 3,
        value: Some("['a' => Job::class, 'b' => Local::class]".to_owned()),
        visibility: None,
        caller: None,
        doc: None,
        js: false,
    });
    let mut fetch = call(
        "const_fetch",
        "internal_helper",
        "self::HANDLERS",
        ("Router", "dispatch"),
        6,
    );
    fetch.resolved = Some("App\\Router::HANDLERS".to_owned());
    builder.call(fetch);
    builder.call(call(
        "dynamic",
        "dynamic_call",
        "new $class",
        ("Router", "dispatch"),
        7,
    ));
    let files = [
        ("/p/app/Router.php".to_owned(), builder.build()),
        (
            "/p/app/Jobs/Job.php".to_owned(),
            class_file("x", "App\\Jobs", "Job", &["__invoke"]).build(),
        ),
        (
            "/p/app/Local.php".to_owned(),
            class_file("x", "App", "Local", &["handle"]).build(),
        ),
    ];
    let graph = build(&files);
    // az import szerinti osztály `__invoke`-ja (nincs `handle`), és a névtérbeli osztály `handle`-je
    for target in ["App\\Jobs\\Job::__invoke", "App\\Local::handle"] {
        assert_eq!(
            edge(&graph, "App\\Router::dispatch", target),
            Some((Certainty::Guess, "dynamic_call", false)),
            "{target}"
        );
    }
}

#[test]
fn a_lazy_relation_read_in_a_loop_is_a_guessed_looped_edge_to_the_relation_method() {
    let mut order = class_file(
        "/p/app/Models/Order.php",
        "App\\Models",
        "Order",
        &["customer", "total"],
    );
    order.call(
        call(
            "method_call",
            "orm_relation",
            "belongsTo",
            ("Order", "customer"),
            6,
        )
        .on(Some("this".to_owned())),
    );
    let mut report = class_file("/p/app/Report.php", "App", "Report", &["names"]);
    let read = |name: &str, line: u32, call: bool| LazyRead {
        line,
        name: name.to_owned(),
        class: Some("App\\Models\\Order".to_owned()),
        text: format!("$order->{name}"),
        call,
    };
    report.loop_fact(LoopFact {
        container: Some("Report".to_owned()),
        caller: Some("names".to_owned()),
        line: 6,
        end_line: 9,
        kind: "foreach".to_owned(),
        source: Some("Order::latest()->get()".to_owned()),
        // reláció; nem reláció-metódus (`total()` sima metódus); ismeretlen név; metódus-alak (a rendes hívás-él viszi)
        lazy: vec![
            read("customer", 7, false),
            read("total", 8, false),
            read("missing", 8, false),
            read("customer", 9, true),
        ],
        unsure: false,
    });
    let files = [
        ("/p/app/Models/Order.php".to_owned(), order.build()),
        ("/p/app/Report.php".to_owned(), report.build()),
    ];
    let graph = build(&files);
    assert_eq!(
        edge(&graph, "App\\Report::names", "App\\Models\\Order::customer"),
        Some((Certainty::Guess, "orm_relation", true))
    );
    assert_eq!(
        edge(&graph, "App\\Report::names", "App\\Models\\Order::total"),
        None
    );
    let names = graph.node_of("App\\Report::names").unwrap();
    let sites: Vec<u32> = graph
        .callees(names)
        .iter()
        .map(|edge| edge.call_site.1)
        .collect();
    assert_eq!(sites, [7]);
}

#[test]
fn the_loop_flag_of_a_call_is_carried_by_its_edge() {
    let mut builder = class_file("/p/app/Report.php", "App", "Report", &["run", "helper"]);
    builder.call(
        call(
            "method_call",
            "internal_helper",
            "helper",
            ("Report", "run"),
            6,
        )
        .on(Some("this".to_owned()))
        .looped(),
    );
    builder.call(call(
        "static_call",
        "external_call",
        "Log::info",
        ("Report", "run"),
        7,
    ));
    let files = [("/p/app/Report.php".to_owned(), builder.build())];
    let graph = build(&files);
    assert_eq!(
        edge(&graph, "App\\Report::run", "App\\Report::helper"),
        Some((Certainty::Certain, "internal_helper", true))
    );
    let run = graph.node_of("App\\Report::run").unwrap();
    let plain: Vec<bool> = graph
        .callees(run)
        .iter()
        .filter(|edge| graph.node(edge.to).is_leaf())
        .map(|edge| edge.in_loop)
        .collect();
    assert_eq!(plain, [false]);
}

/// A bizonytalan ciklus (`->column(fn ($row) => …)`) hívása ciklusbeli, találgatott él (`Edge::loop_guess`); a
/// `foreach` törzsében álló hívásé biztos.
#[test]
fn a_call_in_a_row_closure_of_an_unknown_method_is_a_guessed_loop_edge() {
    let source = "<?php\nnamespace App;\nclass Report {\n  function run($table, $items) {\n    $table->column(fn ($row) => $this->helper($row->id));\n    foreach ($items as $item) {\n      $this->helper($item);\n    }\n    $this->helper(0);\n  }\n  function helper($id) {}\n}\n";
    let analyzed = crate::lang::php::PhpBackend::with_defaults()
        .analyze_source("/p/app/Report.php", source.as_bytes())
        .graph;
    let files = [("/p/app/Report.php".to_owned(), analyzed)];
    let graph = build(&files);
    let run = graph.node_of("App\\Report::run").unwrap();
    let helper = graph.node_of("App\\Report::helper").unwrap();
    let mut edges: Vec<(u32, bool, bool)> = graph
        .callees(run)
        .iter()
        .filter(|edge| edge.to == helper)
        .map(|edge| (edge.call_site.1, edge.in_loop, edge.loop_guess))
        .collect();
    edges.sort_unstable();
    // the arrow function on line 5 is its own node: its call is in the closure, the closure edge is the guessed loop
    assert_eq!(edges, [(7, true, false), (9, false, false)]);
    let closure = graph.node_of("App\\Report::run.{closure@5}").unwrap();
    let reference: Vec<(u32, bool, bool)> = graph
        .callees(run)
        .iter()
        .filter(|edge| edge.to == closure)
        .map(|edge| (edge.call_site.1, edge.in_loop, edge.loop_guess))
        .collect();
    assert_eq!(reference, [(5, true, true)]);
    let inner: Vec<(u32, bool, bool)> = graph
        .callees(closure)
        .iter()
        .filter(|edge| edge.to == helper)
        .map(|edge| (edge.call_site.1, edge.in_loop, edge.loop_guess))
        .collect();
    assert_eq!(inner, [(5, true, true)]);
}
