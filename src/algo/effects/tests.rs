//! A mellékhatás-bejárás tesztjei: kézzel épített, többfájlos PHP-gráf (a bekötés-élek az integrációs tesztben).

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

/// A `Service::run` hívása: (kind, kategória, cél, feloldott, fogadó, sor).
type Spec<'a> = (
    &'a str,
    &'a str,
    &'a str,
    Option<&'a str>,
    Option<&'a str>,
    u32,
);

/// Egy `App` névterű fájl egy osztállyal, egy metódussal (`name`) és a hívásaival.
fn file(path: &str, class_name: &str, name: &str, calls: &[Spec<'_>]) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(class(class_name));
    builder.method(method(class_name, name, 5));
    for &(kind, category, target, resolved, on, line) in calls {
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

fn project() -> CallGraph {
    let files = [
        file(
            "/p/app/Ctl.php",
            "Ctl",
            "store",
            &[
                (
                    "static_call",
                    "model_use",
                    "Order::create",
                    Some("App\\Models\\Order::create"),
                    None,
                    10,
                ),
                (
                    "static_call",
                    "static_call",
                    "Mail::to",
                    Some("Illuminate\\Support\\Facades\\Mail::to"),
                    None,
                    11,
                ),
                (
                    "new",
                    "instantiation",
                    "OrderMail",
                    Some("App\\Mail\\OrderMail"),
                    None,
                    11,
                ),
                (
                    "static_call",
                    "static_call",
                    "Svc::charge",
                    Some("App\\Svc::charge"),
                    None,
                    12,
                ),
                (
                    "method_call",
                    "external_call",
                    "touch",
                    None,
                    Some("$x"),
                    13,
                ),
            ],
        ),
        file(
            "/p/app/Svc.php",
            "Svc",
            "charge",
            &[
                (
                    "static_call",
                    "external_call",
                    "Http::post",
                    Some("Illuminate\\Support\\Facades\\Http::post"),
                    None,
                    7,
                ),
                (
                    "static_call",
                    "static_call",
                    "Deep::go",
                    Some("App\\Deep::go"),
                    None,
                    8,
                ),
                ("method_call", "external_call", "save", None, Some("$u"), 9),
            ],
        ),
        file(
            "/p/app/Deep.php",
            "Deep",
            "go",
            &[(
                "static_call",
                "external_call",
                "Cache::put",
                Some("Illuminate\\Support\\Facades\\Cache::put"),
                None,
                6,
            )],
        ),
        file(
            "/p/tests/CtlTest.php",
            "CtlTest",
            "run",
            &[(
                "static_call",
                "external_call",
                "Storage::put",
                Some("Illuminate\\Support\\Facades\\Storage::put"),
                None,
                6,
            )],
        ),
        file(
            "/p/app/Guessy.php",
            "Guessy",
            "start",
            &[
                (
                    "method_call",
                    "external_call",
                    "deliver",
                    None,
                    Some("$m"),
                    6,
                ),
                (
                    "static_call",
                    "external_call",
                    "CtlTest::run",
                    Some("App\\CtlTest::run"),
                    None,
                    7,
                ),
            ],
        ),
        file(
            "/p/app/Mailer.php",
            "Mailer",
            "deliver",
            &[(
                "static_call",
                "external_call",
                "Log::info",
                Some("Illuminate\\Support\\Facades\\Log::info"),
                None,
                6,
            )],
        ),
    ];
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

fn start(graph: &CallGraph, key: &str) -> Vec<NodeId> {
    vec![graph.node_of(key).unwrap_or_else(|| panic!("{key}"))]
}

fn labels(report: &Report, effect: Effect) -> Vec<String> {
    report
        .entries(effect)
        .into_iter()
        .map(|e| e.label)
        .collect()
}

#[test]
fn collects_effects_down_the_call_chain() {
    let graph = project();
    let report = analyze(&graph, &start(&graph, "App\\Ctl::store"), 4);
    assert_eq!(labels(&report, Effect::DbWrite)[0], "Order::create");
    // a `Mail::to` és a `new OrderMail` ugyanazon a soron: egy cél
    assert_eq!(labels(&report, Effect::Mail), ["Mail::to OrderMail"]);
    assert_eq!(labels(&report, Effect::Http), ["Http::post"]);
    assert_eq!(labels(&report, Effect::Cache), ["Cache::put"]);
    // a hívási hely a fájl és a sor
    let write = &report.entries(Effect::DbWrite)[0];
    assert_eq!(
        (graph.file(write.site.0), write.site.1),
        ("/p/app/Ctl.php", 10)
    );
    assert!(!write.guess);
    assert_eq!(report.visited, 3);
}

#[test]
fn depth_limits_the_walk_and_counts_what_is_beyond() {
    let graph = project();
    let one = analyze(&graph, &start(&graph, "App\\Ctl::store"), 1);
    assert!(labels(&one, Effect::Http).is_empty());
    assert_eq!(labels(&one, Effect::DbWrite)[0], "Order::create");
    assert_eq!(one.beyond, 1);
    let two = analyze(&graph, &start(&graph, "App\\Ctl::store"), 2);
    assert_eq!(labels(&two, Effect::Http), ["Http::post"]);
    assert!(labels(&two, Effect::Cache).is_empty());
    assert_eq!(two.beyond, 1);
    // a mélység a felső határra szorul
    assert_eq!(
        analyze(&graph, &start(&graph, "App\\Ctl::store"), 99).depth,
        MAX_DEPTH
    );
}

#[test]
fn name_only_calls_are_guessed_writes_or_counted_as_not_followed() {
    let graph = project();
    let report = analyze(&graph, &start(&graph, "App\\Ctl::store"), 4);
    // `$u->save()` ismeretlen fogadó: db write ?
    let writes = report.entries(Effect::DbWrite);
    let save = writes.iter().find(|e| e.label == "?::save").expect("save");
    assert!(save.guess);
    assert_eq!(
        (graph.file(save.site.0), save.site.1),
        ("/p/app/Svc.php", 9)
    );
    // `$x->touch()`: ismeretlen fogadó és nem jellegzetes név: nem követett hívás
    assert_eq!(report.name_only, 1);
}

#[test]
fn an_effect_behind_a_guess_edge_is_marked_and_tests_are_not_entered() {
    let graph = project();
    let report = analyze(&graph, &start(&graph, "App\\Guessy::start"), 4);
    let log = report.entries(Effect::Log);
    assert_eq!(log.len(), 1);
    assert!(log[0].guess, "{log:?}");
    // a teszt-metódusba nem lép be (a `CtlTest::run` fájl-írása nem hatás); maga a kezdő lehet teszt
    assert!(report.entries(Effect::Files).is_empty(), "{report:?}");
    let tests = analyze(&graph, &start(&graph, "App\\CtlTest::run"), 4);
    assert!(!tests.entries(Effect::Files).is_empty());
}

#[test]
fn render_shows_one_line_per_effect_with_a_footer_only_when_needed() {
    let graph = project();
    let report = analyze(&graph, &start(&graph, "App\\Ctl::store"), 4);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Ctl::store", &rel, Lang::En);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "effects of Ctl::store  (depth 4; 3 methods)");
    assert!(
        lines.contains(&"db write   Order::create  app/Ctl.php:10 · ?::save  app/Svc.php:9 ?"),
        "{text}"
    );
    assert!(
        lines.contains(&"mail       Mail::to OrderMail  app/Ctl.php:11"),
        "{text}"
    );
    assert!(
        lines.contains(&"http       Http::post  app/Svc.php:7"),
        "{text}"
    );
    assert_eq!(
        lines.last().copied(),
        Some("? not followed: 1 name-only call (--depth / callers to check)")
    );
    let hu = render(&graph, &report, "Ctl::store", &rel, Lang::Hu);
    assert!(
        hu.starts_with("hatások: Ctl::store  (mélység 4; 3 metódus)\n"),
        "{hu}"
    );
    // egy hatás, nincs lábléc
    let deep = analyze(&graph, &start(&graph, "App\\Deep::go"), 1);
    let one = render(&graph, &deep, "Deep::go", &rel, Lang::En);
    assert!(
        one.contains("cache      Cache::put  app/Deep.php:6\n"),
        "{one}"
    );
    assert!(!one.contains("not followed"), "{one}");
    // nincs hatás: egy sor
    let nothing = Report {
        depth: 4,
        ..Report::default()
    };
    let text = render(&graph, &nothing, "x", &rel, Lang::En);
    assert_eq!(
        text,
        "effects of x  (depth 4; 0 methods)\nno side effects found\n"
    );
}

#[test]
fn many_targets_are_capped_with_a_count() {
    let names: Vec<String> = ('A'..='G')
        .map(|letter| format!("App\\Models\\{letter}::create"))
        .collect();
    let calls: Vec<Spec<'_>> = names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            (
                "static_call",
                "model_use",
                "X::create",
                Some(name.as_str()),
                None,
                10 + n as u32,
            )
        })
        .collect();
    let files = [file("/p/app/Many.php", "Many", "all", &calls)];
    let graph = CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)));
    let report = analyze(&graph, &start(&graph, "App\\Many::all"), 2);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Many::all", &rel, Lang::En);
    let line = text.lines().find(|l| l.starts_with("db write")).unwrap();
    assert!(line.ends_with(" … +3"), "{line}");
    // az első cél teljes úttal, a többi ugyanabból a fájlból csak sorral
    assert!(
        line.contains("A::create  app/Many.php:10 · B::create  :11"),
        "{line}"
    );
}

/// Egy osztály több metódussal: (metódus, hívásai).
fn class_with(
    path: &str,
    class_name: &str,
    methods: &[(&str, &[Spec<'_>])],
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(class(class_name));
    for (at, (name, calls)) in methods.iter().enumerate() {
        builder.method(method(class_name, name, 5 + 4 * at as u32));
        for &(kind, category, target, resolved, on, line) in *calls {
            builder.call(
                Call::new(kind, target, category)
                    .at(line)
                    .within(Some(class_name.to_owned()), Some((*name).to_owned()))
                    .resolved(resolved.map(str::to_owned))
                    .on(on.map(str::to_owned)),
            );
        }
    }
    (path.to_owned(), builder.build())
}

fn graph_of(files: &[(String, FileGraph)]) -> CallGraph {
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

#[test]
fn a_this_call_is_certain_and_so_are_the_effects_behind_it() {
    // a frontend a `$this->b()` hívást `on = this`-szel, feloldás nélkül adja
    let files = [class_with(
        "/p/app/Own.php",
        "Own",
        &[
            (
                "a",
                &[("method_call", "internal_helper", "b", None, Some("this"), 6)],
            ),
            (
                "b",
                &[(
                    "static_call",
                    "external_call",
                    "Http::post",
                    Some("Illuminate\\Support\\Facades\\Http::post"),
                    None,
                    10,
                )],
            ),
        ],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Own::a"), 4);
    let http = report.entries(Effect::Http);
    assert_eq!(http.len(), 1);
    assert!(!http[0].guess, "{http:?}");
    assert_eq!(report.name_only, 0);
}

#[test]
fn a_db_table_chain_with_a_write_verb_is_one_certain_db_write() {
    let table = "Illuminate\\Support\\Facades\\DB::table";
    let files = [class_with(
        "/p/app/Repo.php",
        "Repo",
        &[(
            "run",
            &[
                (
                    "static_call",
                    "external_call",
                    "DB::table",
                    Some(table),
                    None,
                    11,
                ),
                (
                    "method_call",
                    "external_call",
                    "insertGetId",
                    None,
                    Some("<expr>"),
                    11,
                ),
                (
                    "static_call",
                    "external_call",
                    "DB::table",
                    Some(table),
                    None,
                    12,
                ),
                (
                    "method_call",
                    "external_call",
                    "get",
                    None,
                    Some("<expr>"),
                    12,
                ),
            ],
        )],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Repo::run"), 2);
    let writes = report.entries(Effect::DbWrite);
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].label, "DB::table→insertgetid");
    assert!(!writes[0].guess);
    assert_eq!(writes[0].site.1, 11);
    // a csak olvasó lánc db read, a `get` besorolatlan név szerinti hívás
    let reads = report.entries(Effect::DbRead);
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].site.1, 12);
}

#[test]
fn http_response_methods_are_not_effects() {
    let files = [class_with(
        "/p/app/Pay.php",
        "Pay",
        &[(
            "run",
            &[
                (
                    "static_call",
                    "external_call",
                    "Http::post",
                    Some("Illuminate\\Support\\Facades\\Http::post"),
                    None,
                    6,
                ),
                (
                    "static_call",
                    "external_call",
                    "Http::failed",
                    Some("Illuminate\\Support\\Facades\\Http::failed"),
                    None,
                    7,
                ),
            ],
        )],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Pay::run"), 1);
    assert_eq!(labels(&report, Effect::Http), ["Http::post"]);
}

#[test]
fn singular_counts_in_the_footer() {
    let graph = project();
    let report = Report {
        depth: 4,
        beyond: 1,
        name_only: 1,
        ..Report::default()
    };
    let text = render(&graph, &report, "x", &|p: &str| p.to_owned(), Lang::En);
    assert!(
        text.ends_with("? not followed: 1 name-only call, 1 method beyond depth 4 (--depth / callers to check)\n"),
        "{text}"
    );
}
