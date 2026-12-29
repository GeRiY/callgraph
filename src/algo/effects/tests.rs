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
    assert_eq!(report.name_only_calls.len(), 1);
    let (name, site) = &report.name_only_calls[0];
    assert_eq!(
        (name.as_str(), graph.file(site.0), site.1),
        ("->touch", "/p/app/Ctl.php", 13)
    );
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
        Some("? 1 name-only call not followed (->touch app/Ctl.php:13)")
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
    assert!(line.ends_with(" … +3 (--full)"), "{line}");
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
        text.ends_with(
            "? 1 name-only call not followed\n\
             ? not followed: 1 method beyond depth 4 (--depth / callers to check)\n"
        ),
        "{text}"
    );
}

// --- őszinte hiány: dinamikus hívás, szabály nélküli nyelv; Python / Rust / Go szabályok a bejárásban ---

#[test]
fn dynamic_calls_are_listed_in_the_footer_once_per_line() {
    let files = [file(
        "/p/app/Dispatcher.php",
        "Dispatcher",
        "run",
        &[
            // `app($class)->{$method}($order)`: ugyanazon a soron két dinamikus jelölés és az `app()` hívás
            (
                "dynamic",
                "dynamic_call",
                "app($class)->{$method}",
                None,
                None,
                13,
            ),
            ("dynamic", "dynamic_call", "app($class)", None, None, 13),
            ("func_call", "global_helper", "app", None, None, 13),
            (
                "dynamic",
                "dynamic_call",
                "app($other)->{$name}",
                None,
                None,
                18,
            ),
        ],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Dispatcher::run"), 4);
    assert_eq!(report.dynamic.len(), 2, "{report:?}");
    assert_eq!(report.dynamic[0].1, 13);
    assert_eq!(report.dynamic[1].1, 18);
    // a dinamikus hívás nem név szerinti (`?::`) hívás, és nem hatás
    assert_eq!(report.name_only, 0);
    assert!(report.is_empty());
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Dispatcher::run", &rel, Lang::En);
    assert_eq!(
        text,
        "effects of Dispatcher::run  (depth 4; 1 method)\nno side effects found\n\
         ? 2 dynamic calls not followed (app/Dispatcher.php:13, :18)\n"
    );
    let hu = render(&graph, &report, "Dispatcher::run", &rel, Lang::Hu);
    assert!(
        hu.ends_with("? 2 dinamikus hívás nincs követve (app/Dispatcher.php:13, :18)\n"),
        "{hu}"
    );
}

#[test]
fn one_dynamic_call_is_singular_and_many_are_capped() {
    let graph = project();
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let one = Report {
        depth: 4,
        visited: 2,
        dynamic: vec![(0, 13)],
        ..Report::default()
    };
    let text = render(&graph, &one, "x", &rel, Lang::En);
    assert!(
        text.ends_with("? 1 dynamic call not followed (app/Ctl.php:13)\n"),
        "{text}"
    );
    let many = Report {
        depth: 4,
        visited: 2,
        dynamic: vec![(0, 3), (0, 4), (0, 5), (0, 6), (0, 7)],
        ..Report::default()
    };
    let text = render(&graph, &many, "x", &rel, Lang::En);
    assert!(
        text.ends_with("? 5 dynamic calls not followed (app/Ctl.php:3, :4, :5 … +2)\n"),
        "{text}"
    );
    // a név szerinti lábléc után áll, külön sorban
    let both = Report {
        depth: 4,
        visited: 2,
        name_only: 1,
        dynamic: vec![(0, 13)],
        ..Report::default()
    };
    let text = render(&graph, &both, "x", &rel, Lang::En);
    assert!(
        text.ends_with(
            "? 1 name-only call not followed\n\
             ? 1 dynamic call not followed (app/Ctl.php:13)\n"
        ),
        "{text}"
    );
}

#[test]
fn a_language_without_rules_is_named_instead_of_claiming_no_effects() {
    let files = [file(
        "/p/App/View.swift",
        "View",
        "load",
        &[(
            "method_call",
            "external_call",
            "URLSession.shared.dataTask",
            None,
            Some("URLSession.shared"),
            6,
        )],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\View::load"), 4);
    assert_eq!(report.unruled, [".swift"]);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "View::load", &rel, Lang::En);
    assert_eq!(
        text,
        "effects of View::load  (depth 4; 1 method)\n\
         no effect rules for .swift here (PHP / JS / Python / Rust / Go only)\n"
    );
    let hu = render(&graph, &report, "View::load", &rel, Lang::Hu);
    assert!(
        hu.ends_with("itt nincs hatás-szabály (.swift); csak: PHP / JS / Python / Rust / Go\n"),
        "{hu}"
    );
    // a szabállyal bíró nyelveknél marad a „nincs mellékhatás”
    let php = project();
    let quiet = analyze(&php, &start(&php, "App\\Ctl::store"), 4);
    assert!(quiet.unruled.is_empty(), "{quiet:?}");
}

#[test]
fn rust_file_and_process_calls_are_effects_with_short_labels() {
    let files = [file(
        "/p/src/store.rs",
        "store",
        "save",
        &[
            (
                "func_call",
                "native_rust",
                "fs::write",
                Some("std::fs::write"),
                None,
                6,
            ),
            (
                "static_call",
                "native_rust",
                "Command::new",
                Some("std::process::Command::new"),
                None,
                7,
            ),
            // a lánc vége ismeretlen fogadóval: nem hatás, nem követett hívás
            (
                "method_call",
                "external_call",
                "status",
                Some("?::status"),
                Some("Command::new(\"logger\")"),
                7,
            ),
            ("macro", "macro_use", "format!", None, None, 8),
        ],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\store::save"), 4);
    assert_eq!(labels(&report, Effect::Files), ["fs::write"]);
    assert_eq!(labels(&report, Effect::Exec), ["Command::new"]);
    assert!(!report.entries(Effect::Exec)[0].guess);
    assert_eq!(report.name_only, 1);
    assert!(report.unruled.is_empty());
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "store::save", &rel, Lang::En);
    assert!(
        text.contains("files      fs::write  src/store.rs:6\n"),
        "{text}"
    );
    assert!(
        text.contains("exec       Command::new  src/store.rs:7\n"),
        "{text}"
    );
}

#[test]
fn python_calls_are_effects_and_unresolved_object_methods_are_not_followed() {
    let files = [file(
        "/p/tools/sync.py",
        "Sync",
        "run",
        &[
            ("func_call", "native_python", "open", None, None, 6),
            (
                "method_call",
                "external_call",
                "requests.post",
                None,
                Some("requests"),
                7,
            ),
            // változónév szerinti fogadó: bizonytalan
            (
                "method_call",
                "external_call",
                "session.commit",
                None,
                Some("session"),
                8,
            ),
            // fel nem oldott objektum-metódus: a bejárás nem lát mögé
            (
                "method_call",
                "external_call",
                "builder.finish",
                None,
                Some("builder"),
                9,
            ),
            // beépített / szabványkönyvtári hívás: se hatás, se „nem követett”
            ("func_call", "native_python", "print", None, None, 10),
        ],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Sync::run"), 4);
    assert_eq!(labels(&report, Effect::Files), ["open()"]);
    assert_eq!(labels(&report, Effect::Http), ["requests.post"]);
    let writes = report.entries(Effect::DbWrite);
    assert_eq!(writes.len(), 1, "{report:?}");
    assert!(writes[0].guess);
    assert_eq!(writes[0].label, "session.commit");
    assert_eq!(report.name_only, 1);
}

#[test]
fn go_package_calls_are_effects() {
    let files = [file(
        "/p/cmd/main.go",
        "main",
        "run",
        &[
            (
                "method_call",
                "native_go",
                "os.WriteFile",
                None,
                Some("os"),
                6,
            ),
            (
                "method_call",
                "native_go",
                "exec.Command",
                None,
                Some("exec"),
                7,
            ),
            (
                "method_call",
                "external_call",
                "s.db.Exec",
                None,
                Some("s"),
                8,
            ),
            (
                "method_call",
                "native_go",
                "fmt.Println",
                None,
                Some("fmt"),
                9,
            ),
        ],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\main::run"), 4);
    assert_eq!(labels(&report, Effect::Files), ["os.WriteFile"]);
    assert_eq!(labels(&report, Effect::Exec), ["exec.Command"]);
    let writes = report.entries(Effect::DbWrite);
    assert_eq!(writes.len(), 1, "{report:?}");
    assert!(writes[0].guess);
    assert_eq!(report.name_only, 0);
}

#[test]
fn an_effect_two_calls_deep_names_the_call_that_enters_its_method() {
    let graph = project();
    let report = analyze(&graph, &start(&graph, "App\\Ctl::store"), 4);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Ctl::store", &rel, Lang::En);
    // `Ctl::store` → `Svc::charge` (1) → `Deep::go` (2): a Deep-beli hatás mellett a Svc 8. sora, ahol a folyam belép
    assert!(
        text.lines()
            .any(|l| l == "cache      Cache::put  app/Deep.php:6 ← Svc.php:8"),
        "{text}"
    );
    // a kezdőben és a közvetlen hívottjában lévő hatás mellett nincs (a hely maga a folyamban van)
    assert!(
        text.contains("http       Http::post  app/Svc.php:7\n"),
        "{text}"
    );
    let cache = &report.entries(Effect::Cache)[0];
    assert_eq!(
        cache.hop.map(|site| (graph.file(site.0), site.1)),
        Some(("/p/app/Svc.php", 8))
    );
    assert_eq!(def_label(&graph, cache.holder), "Deep::go");
    assert!(report.entries(Effect::Http)[0].hop.is_none());
}

/// Egy statikus, feloldott hívás a `file` segédhez.
fn static_call<'a>(target: &'a str, resolved: &'a str, line: u32) -> Spec<'a> {
    (
        "static_call",
        "static_call",
        target,
        Some(resolved),
        None,
        line,
    )
}

#[test]
fn the_entering_call_is_shown_once_per_effect_line() {
    let files = [
        file(
            "/p/app/A.php",
            "A",
            "a",
            &[static_call("B::b", "App\\B::b", 6)],
        ),
        file(
            "/p/app/B.php",
            "B",
            "b",
            &[
                static_call("C::c", "App\\C::c", 7),
                static_call("D::d", "App\\D::d", 8),
            ],
        ),
        file(
            "/p/app/C.php",
            "C",
            "c",
            &[static_call(
                "Http::post",
                "Illuminate\\Support\\Facades\\Http::post",
                6,
            )],
        ),
        file(
            "/p/app/D.php",
            "D",
            "d",
            &[static_call(
                "Http::get",
                "Illuminate\\Support\\Facades\\Http::get",
                9,
            )],
        ),
    ];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\A::a"), DEFAULT_DEPTH);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "A::a", &rel, Lang::En);
    assert!(
        text.lines()
            .any(|l| l == "http       Http::post  app/C.php:6 ← B.php:7 · Http::get  app/D.php:9"),
        "{text}"
    );
    // a második célnak is megvan a belépő helye, csak a sorban nem ismétlődik
    let http = report.entries(Effect::Http);
    assert_eq!(http.len(), 2, "{http:?}");
    assert_eq!(
        http[1].hop.map(|site| (graph.file(site.0), site.1)),
        Some(("/p/app/B.php", 8))
    );
}

#[test]
fn effect_kinds_parse_from_their_labels() {
    assert_eq!(parse_kind("http"), Some(Effect::Http));
    assert_eq!(parse_kind(" Mail "), Some(Effect::Mail));
    assert_eq!(parse_kind("DB write"), Some(Effect::DbWrite));
    assert_eq!(parse_kind("db-read"), Some(Effect::DbRead));
    assert_eq!(parse_kind("db_write"), Some(Effect::DbWrite));
    assert_eq!(parse_kind("db"), None);
    assert_eq!(parse_kind("Mailer::deliver"), None);
}

#[test]
fn the_direct_effects_of_one_method_fit_one_line_and_holders_group_by_method() {
    let graph = project();
    let svc = start(&graph, "App\\Svc::charge")[0];
    // csak a saját törzs: a `Deep::go` cache-írása nem a Svc közvetlen hatása
    assert_eq!(
        direct_line(&graph, svc).as_deref(),
        Some("db write ?::save :9 ? · http Http::post :7")
    );
    let found = holders(&graph, &start(&graph, "App\\Ctl::store"), 4, Effect::Cache);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(def_label(&graph, found[0].0), "Deep::go");
    assert_eq!(kind_text(Effect::Cache, &found[0].1), "cache Cache::put :6");
}

// --- N+1: ciklusbeli adatbázis-hatás (`×loop`), segéden át (`×loop?`), reláció-metódus; követett dinamikus hívás ---

/// A megadott sorok hívásai ciklus törzsébe téve (`Call::in_loop`).
fn looped(mut file: (String, FileGraph), lines: &[u32]) -> (String, FileGraph) {
    for call in &mut file.1.calls {
        if lines.contains(&call.line) {
            call.in_loop = true;
        }
    }
    file
}

/// A ciklus forrása: `Customer::all()` a 6. sorban.
const ALL: Spec<'static> = (
    "static_call",
    "model_use",
    "Customer::all",
    Some("App\\Models\\Customer::all"),
    None,
    6,
);

/// `Order::where(..)` a megadott sorban.
fn order_where(line: u32) -> Spec<'static> {
    (
        "static_call",
        "model_use",
        "Order::where",
        Some("App\\Models\\Order::where"),
        None,
        line,
    )
}

/// `Log::info(..)` a megadott sorban.
fn log_info(line: u32) -> Spec<'static> {
    (
        "static_call",
        "external_call",
        "Log::info",
        Some("Illuminate\\Support\\Facades\\Log::info"),
        None,
        line,
    )
}

#[test]
fn a_db_call_in_a_loop_is_marked_and_other_kinds_are_not() {
    let run: &[Spec<'_>] = &[ALL, order_where(7), log_info(7)];
    let files = [looped(
        class_with("/p/app/Report.php", "Report", &[("run", run)]),
        &[7],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Report::run"), 4);
    let reads = report.entries(Effect::DbRead);
    assert_eq!(
        labels(&report, Effect::DbRead),
        ["Customer::all", "Order::where"]
    );
    // a ciklus forrása (a fejléc hívása) nem ciklusbeli, a törzs hívása igen
    assert_eq!(reads[0].looped, None);
    assert_eq!(reads[1].looped, Some(LoopMark::Direct));
    // csak adatbázis-hatás kap jelet
    let logs = report.entries(Effect::Log);
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].looped, None);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Report::run", &rel, Lang::En);
    assert!(text.contains("Order::where  :7 ×loop"), "{text}");
    assert_eq!(text.matches("×loop").count(), 1, "{text}");
}

#[test]
fn a_query_in_a_helper_called_from_a_loop_is_flagged_with_the_hop() {
    let totals: &[Spec<'_>] = &[
        ALL,
        (
            "method_call",
            "internal_helper",
            "spent",
            None,
            Some("this"),
            7,
        ),
    ];
    let spent: &[Spec<'_>] = &[order_where(12)];
    let files = [looped(
        class_with(
            "/p/app/Region.php",
            "Region",
            &[("totals", totals), ("spent", spent)],
        ),
        &[7],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Region::totals"), 4);
    let reads = report.entries(Effect::DbRead);
    assert_eq!(
        labels(&report, Effect::DbRead),
        ["Customer::all", "Order::where"]
    );
    assert_eq!(reads[0].looped, None);
    // a segéd lekérdezése a ciklusbeli hívás helyével jelölt
    let Some(LoopMark::Via(site)) = reads[1].looped else {
        panic!("{reads:?}");
    };
    assert_eq!(site.1, 7);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Region::totals", &rel, Lang::En);
    assert!(
        text.contains("Order::where  :12 ×loop? ← Region.php:7"),
        "{text}"
    );
    // a segéd önmagában (nem ciklusból indítva) nem jelölt
    let alone = analyze(&graph, &start(&graph, "App\\Region::spent"), 4);
    let reads = alone.entries(Effect::DbRead);
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].looped, None);
}

#[test]
fn a_pure_helper_called_from_a_loop_adds_nothing() {
    let labels_of: &[Spec<'_>] = &[
        ALL,
        (
            "method_call",
            "internal_helper",
            "label",
            None,
            Some("this"),
            7,
        ),
    ];
    let label: &[Spec<'_>] = &[("func_call", "native_php", "strtoupper", None, None, 12)];
    let files = [looped(
        class_with(
            "/p/app/Region.php",
            "Region",
            &[("labels", labels_of), ("label", label)],
        ),
        &[7],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Region::labels"), 4);
    assert_eq!(labels(&report, Effect::DbRead), ["Customer::all"]);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Region::labels", &rel, Lang::En);
    assert!(!text.contains("×loop"), "{text}");
}

#[test]
fn a_relation_method_called_in_a_loop_is_a_db_read_and_outside_a_loop_it_is_not_listed() {
    let relation: &[Spec<'_>] = &[(
        "method_call",
        "orm_relation",
        "hasMany",
        None,
        Some("this"),
        6,
    )];
    let customer = class_with("/p/app/Customer.php", "Customer", &[("orders", relation)]);
    let orders = |line: u32| -> Spec<'static> {
        (
            "method_call",
            "model_use",
            "orders",
            Some("App\\Customer::orders"),
            Some("$customer"),
            line,
        )
    };
    let lifetime: &[Spec<'_>] = &[orders(7)];
    let once: &[Spec<'_>] = &[orders(11)];
    let report_file = looped(
        class_with(
            "/p/app/Report.php",
            "Report",
            &[("lifetime", lifetime), ("once", once)],
        ),
        &[7],
    );
    let files = [customer, report_file];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Report::lifetime"), 4);
    let reads = report.entries(Effect::DbRead);
    assert_eq!(labels(&report, Effect::DbRead), ["Customer::orders"]);
    assert_eq!(reads[0].looped, Some(LoopMark::Direct));
    assert_eq!(reads[0].site.1, 7);
    assert!(!reads[0].guess);
    // cikluson kívül a reláció-hívás nem kerül a listába (a kimenet a régi)
    let outside = analyze(&graph, &start(&graph, "App\\Report::once"), 4);
    assert!(outside.is_empty(), "{outside:?}");
}

#[test]
fn a_followed_dynamic_call_is_reported_as_followed_and_its_effects_are_uncertain() {
    // `$this->{'on' . ucfirst($e)}()`: a gráf a saját `on…` metódusra találgatott élt húz
    let notify: &[Spec<'_>] = &[(
        "dynamic",
        "dynamic_call",
        "$this->{'on' . ucfirst($event)}",
        None,
        None,
        7,
    )];
    let handler: &[Spec<'_>] = &[log_info(12)];
    let other: &[Spec<'_>] = &[("dynamic", "dynamic_call", "$fn", None, None, 16)];
    let files = [class_with(
        "/p/app/Dispatcher.php",
        "Dispatcher",
        &[
            ("notify", notify),
            ("onCancelled", handler),
            ("plain", other),
        ],
    )];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Dispatcher::notify"), 4);
    let logs = report.entries(Effect::Log);
    assert_eq!(logs.len(), 1, "{report:?}");
    assert!(logs[0].guess);
    assert_eq!(report.dynamic.len(), 1);
    assert_eq!(report.dynamic_followed, report.dynamic);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Dispatcher::notify", &rel, Lang::En);
    assert!(
        text.ends_with("? 1 dynamic call followed by config / name (app/Dispatcher.php:7)\n"),
        "{text}"
    );
    let hu = render(&graph, &report, "Dispatcher::notify", &rel, Lang::Hu);
    assert!(
        hu.ends_with("? 1 dinamikus hívás konfig / név alapján követve (app/Dispatcher.php:7)\n"),
        "{hu}"
    );
    // a nem követhető dinamikus hívás lábléce a régi
    let plain = analyze(&graph, &start(&graph, "App\\Dispatcher::plain"), 4);
    assert!(plain.dynamic_followed.is_empty());
    let text = render(&graph, &plain, "Dispatcher::plain", &rel, Lang::En);
    assert!(
        text.ends_with("? 1 dynamic call not followed (app/Dispatcher.php:16)\n"),
        "{text}"
    );
}

#[test]
fn the_flow_helper_classifies_db_calls_without_the_graph() {
    let call = |spec: Spec<'_>| {
        let (kind, category, target, resolved, on, line) = spec;
        Call::new(kind, target, category)
            .at(line)
            .resolved(resolved.map(str::to_owned))
            .on(on.map(str::to_owned))
    };
    let query = call(order_where(7));
    assert_eq!(db_effect_of(&query, "app/Report.php"), Some(false));
    assert_eq!(call_label(&query, "app/Report.php"), "Order::where");
    // ismeretlen fogadón író ige: bizonytalan; olvasó / tiszta hívás: nem lekérdezés
    let save = call((
        "method_call",
        "external_call",
        "save",
        None,
        Some("$item"),
        8,
    ));
    assert_eq!(db_effect_of(&save, "app/Report.php"), Some(true));
    let count = call((
        "method_call",
        "external_call",
        "count",
        None,
        Some("<expr>"),
        9,
    ));
    assert_eq!(db_effect_of(&count, "app/Report.php"), None);
    assert_eq!(db_effect_of(&call(log_info(10)), "app/Report.php"), None);
}

// --- minden hívási hely, vendor-hívások, lezárt reláció-lánc ---

/// `$order->save()` (a fogadó típusa ismert: `App\Models\Order::save`) a megadott sorban.
fn order_save(line: u32) -> Spec<'static> {
    (
        "method_call",
        "model_use",
        "save",
        Some("App\\Models\\Order::save"),
        Some("$order"),
        line,
    )
}

#[test]
fn every_call_site_of_a_target_is_listed_and_the_rest_is_counted() {
    let calls: Vec<Spec<'_>> = [10, 14, 18, 20, 22].into_iter().map(order_save).collect();
    let files = [file("/p/app/Svc.php", "Svc", "run", &calls)];
    let graph = graph_of(&files);
    let starts = start(&graph, "App\\Svc::run");
    let report = analyze(&graph, &starts, 2);
    // egy cél (címke), az első helye után a többi négy
    let writes = report.entries(Effect::DbWrite);
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].site.1, 10);
    let more: Vec<u32> = writes[0].more.iter().map(|place| place.site.1).collect();
    assert_eq!(more, [14, 18, 20, 22]);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    // a tömör alak négy helyet mutat (az út egyszer), a többi `+N (--full)`
    let text = render(&graph, &report, "Svc::run", &rel, Lang::En);
    assert!(
        text.lines()
            .any(|l| l == "db write   Order::save  app/Svc.php:10 · :14 · :18 · :20 +1 (--full)"),
        "{text}"
    );
    // a teljes alak mindet
    let full = render_full(&graph, &report, "Svc::run", &rel, true, Lang::En);
    assert!(
        full.lines()
            .any(|l| l == "db write   Order::save  app/Svc.php:10 · :14 · :18 · :20 · :22"),
        "{full}"
    );
    // a `trace --to` záró sora is a helyeket sorolja
    assert_eq!(
        direct_line(&graph, starts[0]).as_deref(),
        Some("db write Order::save :10 · :14 · :18 · :20 +1")
    );
}

#[test]
fn the_full_form_lists_every_target_of_a_line() {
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
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Many::all"), 2);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let full = render_full(&graph, &report, "Many::all", &rel, true, Lang::En);
    let line = full.lines().find(|l| l.starts_with("db write")).unwrap();
    assert!(line.ends_with("G::create  :16"), "{line}");
    assert!(!line.contains('…'), "{line}");
}

#[test]
fn unclassified_vendor_calls_are_named_in_the_footer_and_client_verbs_are_http_guesses() {
    let calls: &[Spec<'_>] = &[
        // `app(Client::class)->table('orders')->query()`: a lánc a vendor-osztályé
        (
            "method_call",
            "external_call",
            "table",
            Some("Acme\\Sdk\\Client::table"),
            Some("<expr>"),
            10,
        ),
        (
            "method_call",
            "external_call",
            "query",
            None,
            Some("<expr>ret:Acme\\Sdk\\Client::table"),
            10,
        ),
        // kliens-nevű vendor-osztály kérés-igéje: http, de csak találgatás
        (
            "method_call",
            "external_call",
            "post",
            Some("Acme\\Sdk\\BillingApi::post"),
            Some("<expr>"),
            12,
        ),
        // a keretrendszer be nem sorolt hívása nem vendor-hívás
        (
            "method_call",
            "external_call",
            "input",
            Some("Illuminate\\Http\\Request::input"),
            Some("$request"),
            13,
        ),
        // a máshol álló név szerinti hívás név szerinti marad
        (
            "method_call",
            "external_call",
            "touch",
            None,
            Some("$x"),
            14,
        ),
    ];
    let files = [file("/p/app/Sync.php", "Sync", "push", calls)];
    let graph = graph_of(&files);
    let starts = start(&graph, "App\\Sync::push");
    let report = analyze(&graph, &starts, 2);
    let mut vendor: Vec<(&str, u32)> = report
        .vendor
        .iter()
        .map(|(label, site)| (label.as_str(), site.1))
        .collect();
    vendor.sort_unstable();
    assert_eq!(vendor, [("Client::query", 10), ("Client::table", 10)]);
    assert_eq!(report.name_only, 1, "{report:?}");
    let http = report.entries(Effect::Http);
    assert_eq!(http.len(), 1, "{http:?}");
    assert_eq!(http[0].label, "BillingApi::post");
    assert!(http[0].guess);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Sync::push", &rel, Lang::En);
    assert!(
        text.lines()
            .any(|l| l == "http       BillingApi::post  app/Sync.php:12 ?"),
        "{text}"
    );
    let footer = text
        .lines()
        .find(|l| l.starts_with("? 2 vendor calls not followed (Client::"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(footer.contains(" app/Sync.php:10, Client::"), "{text}");
    assert!(footer.ends_with(" :10)"), "{text}");
    assert!(
        text.lines()
            .any(|l| l == "? 1 name-only call not followed (->touch app/Sync.php:14)"),
        "{text}"
    );
    let hu = render(&graph, &report, "Sync::push", &rel, Lang::Hu);
    assert!(
        hu.contains("? 2 vendor-hívás nincs követve (Client::"),
        "{hu}"
    );
    // a `trace --to <fajta>` „nincs elérhető” sorának toldaléka
    let note = unfollowed_note(&graph, &starts, 2, &rel, Lang::En).expect("note");
    assert!(
        note.starts_with("2 vendor calls not followed (Client::"),
        "{note}"
    );
    assert!(note.ends_with(" app/Sync.php:10 …)"), "{note}");
    // vendor-hívás nélkül nincs toldalék
    let plain = project();
    assert_eq!(
        unfollowed_note(&plain, &start(&plain, "App\\Ctl::store"), 4, &rel, Lang::En),
        None
    );
}

#[test]
fn a_relation_call_closed_by_an_aggregate_is_a_db_read_outside_a_loop_too() {
    let relation = |line: u32| -> Spec<'static> {
        (
            "method_call",
            "orm_relation",
            "hasMany",
            None,
            Some("this"),
            line,
        )
    };
    let items: &[Spec<'_>] = &[relation(6)];
    let notes: &[Spec<'_>] = &[relation(10)];
    let order = class_with(
        "/p/app/Order.php",
        "Order",
        &[("items", items), ("notes", notes)],
    );
    let call = |name: &'static str, resolved: &'static str, line: u32| -> Spec<'static> {
        (
            "method_call",
            "model_use",
            name,
            Some(resolved),
            Some("$m"),
            line,
        )
    };
    let closing = |name: &'static str, line: u32| -> Spec<'static> {
        ("method_call", "external_call", name, None, Some("$x"), line)
    };
    // `$m->items()->count() === 0 && $m->notes()->exists()`, majd egy le nem zárt reláció-hívás
    let empty: &[Spec<'_>] = &[
        call("items", "App\\Order::items", 7),
        closing("count", 7),
        call("notes", "App\\Order::notes", 8),
        closing("exists", 8),
        call("items", "App\\Order::items", 9),
    ];
    let helper = class_with("/p/app/Helper.php", "Helper", &[("isEmpty", empty)]);
    let files = [order, helper];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Helper::isEmpty"), 4);
    assert_eq!(
        labels(&report, Effect::DbRead),
        ["Order::items", "Order::notes"]
    );
    let reads = report.entries(Effect::DbRead);
    // a le nem zárt hívás (9. sor) cikluson kívül nem találat; ciklus-jel sincs
    assert!(reads[0].more.is_empty(), "{reads:?}");
    assert_eq!(reads[0].site.1, 7);
    assert_eq!(reads[1].site.1, 8);
    assert!(reads.iter().all(|read| read.looped.is_none()), "{reads:?}");
    // a lezáró hívás a reláció találatába olvadt: a metódus saját törzsében nincs „név szerinti” hívás
    let own = analyze(&graph, &start(&graph, "App\\Helper::isEmpty"), 1);
    assert_eq!(own.name_only, 0, "{own:?}");
    assert_eq!(
        labels(&own, Effect::DbRead),
        ["Order::items", "Order::notes"]
    );
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Helper::isEmpty", &rel, Lang::En);
    assert!(
        text.lines()
            .any(|l| l == "db read    Order::items  app/Helper.php:7 · Order::notes  :8"),
        "{text}"
    );
}

#[test]
fn a_model_override_of_save_is_a_db_write_at_the_call_and_through_parent() {
    // `Customer::save` felülírás: a törzse `parent::save(..)`; `Quiet::delete` felülírás felismerhető hívás nélkül
    let parent: &[Spec<'_>] = &[(
        "static_call",
        "framework_use",
        "parent::save",
        Some("Illuminate\\Database\\Eloquent\\Model::save"),
        None,
        7,
    )];
    let customer = class_with("/p/app/Customer.php", "Customer", &[("save", parent)]);
    let none: &[Spec<'_>] = &[];
    let quiet = class_with("/p/app/Quiet.php", "Quiet", &[("delete", none)]);
    let calls: &[Spec<'_>] = &[
        (
            "method_call",
            "model_use",
            "save",
            Some("App\\Customer::save"),
            Some("$customer"),
            6,
        ),
        (
            "method_call",
            "model_use",
            "delete",
            Some("App\\Quiet::delete"),
            Some("$quiet"),
            7,
        ),
    ];
    let repo = class_with("/p/app/Repo.php", "Repo", &[("store", calls)]);
    let files = [customer, quiet, repo];
    let graph = graph_of(&files);
    // a hívási helyen egy db write célonként; a `parent::save` nem számít még egyszer
    let report = analyze(&graph, &start(&graph, "App\\Repo::store"), 4);
    assert_eq!(
        labels(&report, Effect::DbWrite),
        ["Customer::save", "Quiet::delete"]
    );
    let writes = report.entries(Effect::DbWrite);
    assert!(writes.iter().all(|write| !write.guess), "{writes:?}");
    assert_eq!(
        (graph.file(writes[0].site.0), writes[0].site.1),
        ("/p/app/Repo.php", 6)
    );
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Repo::store", &rel, Lang::En);
    assert!(
        text.lines()
            .any(|l| l == "db write   Customer::save  app/Repo.php:6 · Quiet::delete  :7"),
        "{text}"
    );
    // a felülírásból indulva a `parent::save(..)` maga a db write
    let own = analyze(&graph, &start(&graph, "App\\Customer::save"), 4);
    assert_eq!(labels(&own, Effect::DbWrite), ["Model::save"]);
    assert_eq!(own.entries(Effect::DbWrite)[0].site.1, 7);
}

#[test]
fn name_only_calls_are_listed_in_the_footer_up_to_three() {
    let call = |name: &'static str, line: u32| -> Spec<'static> {
        ("method_call", "external_call", name, None, Some("$x"), line)
    };
    let calls: &[Spec<'_>] = &[
        call("settle", 6),
        call("recount", 7),
        call("flush", 8),
        call("notifyAll", 9),
    ];
    let files = [file("/p/app/Close.php", "Close", "run", calls)];
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Close::run"), 2);
    assert_eq!(report.name_only, 4);
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let text = render(&graph, &report, "Close::run", &rel, Lang::En);
    assert!(
        text.ends_with(
            "? 4 name-only calls not followed (->settle app/Close.php:6, ->recount :7, ->flush :8 … +1)\n"
        ),
        "{text}"
    );
    let hu = render(&graph, &report, "Close::run", &rel, Lang::Hu);
    assert!(
        hu.contains("? 4 név szerinti hívás nincs követve (->settle app/Close.php:6"),
        "{hu}"
    );
}

#[test]
fn a_write_through_a_relation_is_labelled_with_the_related_model() {
    let sources = [
        (
            "/p/app/Models/User.php",
            "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\nuse Illuminate\\Database\\Eloquent\\Relations\\HasMany;\n\nclass User extends Model {\n  public function posts(): HasMany { return $this->hasMany(Post::class); }\n}\n",
        ),
        (
            "/p/app/Models/Post.php",
            "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\n\nclass Post extends Model {}\n",
        ),
        (
            "/p/app/Http/Ctl.php",
            "<?php\nnamespace App\\Http;\n\nuse App\\Models\\User;\n\nclass Ctl {\n  public function store(User $u) {\n    $u->posts()->create([]);\n  }\n}\n",
        ),
    ];
    let files: Vec<(String, FileGraph)> = sources
        .iter()
        .map(|(path, src)| {
            let analyzed =
                crate::lang::php::PhpBackend::with_defaults().analyze_source(path, src.as_bytes());
            ((*path).to_owned(), analyzed.graph)
        })
        .collect();
    let graph = graph_of(&files);
    let report = analyze(&graph, &start(&graph, "App\\Http\\Ctl::store"), 3);
    assert_eq!(labels(&report, Effect::DbWrite), ["Post::create"]);
}
