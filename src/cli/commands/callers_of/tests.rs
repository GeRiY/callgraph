use super::*;
use crate::index::CallerIndex;
use crate::lang::rs::RustBackend;

fn graph_of(path: &str, text: &str) -> FileGraph {
    RustBackend::with_defaults()
        .analyze_source(path, text.as_bytes())
        .graph
}

const RANK: &str = "pub struct Role;\n\nimpl Role {\n    pub fn rank(&self) -> u8 {\n        1\n    }\n}\n\npub fn rank(files: Vec<u8>) -> Vec<u8> {\n    files\n}\n\npub fn run(files: Vec<u8>) -> Vec<u8> {\n    rank(files)\n}\n";
const USERS: &str = "pub fn order(x: &Unknown) -> u8 {\n    x.role.rank()\n}\n\npub fn start() -> u8 {\n    let _ = crate::rank::run(Vec::new());\n    0\n}\n";

fn output(method_at: usize, depth: usize) -> String {
    let rank = graph_of("/p/src/rank.rs", RANK);
    let users = graph_of("/p/src/users.rs", USERS);
    let index = CallerIndex::build([("/p/src/rank.rs", &rank), ("/p/src/users.rs", &users)]);
    let method = &rank.methods[method_at];
    let found = index
        .definition_callers("/p/src/rank.rs", &rank, method, depth)
        .unwrap();
    let range = |_: &str, _: Option<&str>, _: &str| -> Option<(u32, u32)> { None };
    let shorten = |_: &str, _: &str| -> Option<usize> { None };
    render(&View {
        root: Path::new("/p"),
        file: "/p/src/rank.rs",
        method,
        depth,
        found: &found,
        range: &range,
        shorten: &shorten,
        source: &SourceLines::default(),
        lang: Lang::En,
        full: false,
    })
}

fn method_named(container: &str) -> usize {
    graph_of("/p/src/rank.rs", RANK)
        .methods
        .iter()
        .position(|m| m.name == "rank" && m.container.as_deref() == Some(container))
        .unwrap()
}

/// A konfigból vezérelt belépő: a `config/workflow.php` bejegyzése és a kulcsot olvasó, dinamikusan hívó metódus.
#[test]
fn a_config_entry_pairs_the_writer_with_the_dynamic_dispatcher() {
    use crate::model::{Call, DYNAMIC_CALL, FileGraphBuilder, StringLit};
    let method = |class: &str, name: &str| Method {
        container: Some(class.to_owned()),
        name: name.to_owned(),
        line: 9,
        end_line: Some(14),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: None,
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    };
    let within = |call: Call, line: u32| {
        call.at(line)
            .within(Some("Dispatcher".to_owned()), Some("run".to_owned()))
    };
    let mut dispatcher = FileGraphBuilder::new("/p/app/Workflow/Dispatcher.php");
    dispatcher.namespace_if_unset(Some("App\\Workflow".to_owned()));
    dispatcher.method(method("Dispatcher", "run"));
    dispatcher.call(within(
        Call::new("func_call", "config", "external_call"),
        11,
    ));
    dispatcher.call(within(
        Call::new("method_call", "{$method}", DYNAMIC_CALL),
        13,
    ));
    dispatcher.string(StringLit {
        container: Some("Dispatcher".to_owned()),
        caller: Some("run".to_owned()),
        line: 11,
        end_line: None,
        value: "workflow.actions.".to_owned(),
        inline: false,
    });
    let dispatcher = dispatcher.build();
    let mut action = FileGraphBuilder::new("/p/app/Workflow/ArchiveAction.php");
    action.namespace_if_unset(Some("App\\Workflow".to_owned()));
    action.method(method("ArchiveAction", "handle"));
    action.method(method("ArchiveAction", "other"));
    let action = action.build();
    let config = crate::uses::config::ConfigFile::parse(
        "workflow",
        "config/workflow.php",
        "<?php\n\nreturn [\n    'actions' => [\n        'cancel' => 'App\\Services\\OrderService@cancel',\n        'archive' => \\App\\Workflow\\ArchiveAction::class,\n    ],\n];\n",
    );
    let files = [
        ("/p/app/Workflow/Dispatcher.php", &dispatcher),
        ("/p/app/Workflow/ArchiveAction.php", &action),
    ];
    let key = |file: &str| format!("/p/{file}");
    let found = dynamic_entries(
        &files,
        std::slice::from_ref(&config),
        &key,
        &action,
        &action.methods[0],
    );
    assert_eq!(
        found,
        [DynamicEntry {
            config: "/p/config/workflow.php".to_owned(),
            line: 6,
            key: "archive".to_owned(),
            file: "/p/app/Workflow/Dispatcher.php".to_owned(),
            container: Some("Dispatcher".to_owned()),
            caller: "run".to_owned(),
            call_line: 13,
        }]
    );
    // a konfig a `handle`-t (vagy `__invoke`-ot) hívja: más metódusnak nincs ilyen belépője
    assert!(dynamic_entries(&files, &[config], &key, &action, &action.methods[1]).is_empty());
    assert!(key_under("workflow.actions.archive", "workflow.actions."));
    assert!(!key_under("workflow.actions.archive", "workflow.act"));
}

#[test]
fn a_free_function_lists_path_calls_and_no_dot_calls() {
    let out = output(method_named("rank"), 1);
    assert!(
        out.starts_with("src/rank.rs  rank::rank()  L9-11\n== level 1 — direct callers\n"),
        "{out}"
    );
    assert!(
        out.contains("  src/rank.rs  rank::run()  L14-14\n    L14"),
        "{out}"
    );
    // `x.role.rank()` tag-hívás: szabad függvényt nem hívhat, a bizonytalanok között sincs
    assert!(!out.contains("users.rs"), "{out}");
    assert!(!out.contains("uncertain"), "{out}");
}

#[test]
fn a_method_lists_the_unknown_receiver_call_in_the_uncertain_section() {
    let out = output(method_named("Role"), 1);
    assert!(
        out.starts_with("src/rank.rs  Role::rank()  L4-6\n"),
        "{out}"
    );
    let (certain, uncertain) = out.split_once("== uncertain (?)").expect(&out);
    assert!(certain.contains("  (no certain caller)\n"), "{certain}");
    assert!(
        uncertain.contains("  src/users.rs  users::order()  L2-2\n    L2"),
        "{uncertain}"
    );
    // a puszta `rank(files)` hívás a szabad függvényé: a metódusnál nem szerepel
    assert!(!out.contains("rank::run()"), "{out}");
}

#[test]
fn a_probable_caller_gets_its_own_section_before_the_uncertain_one() {
    let php = |path: &str, text: &str| {
        crate::lang::php::PhpBackend::with_defaults()
            .analyze_source(path, text.as_bytes())
            .graph
    };
    let order = php(
        "/p/app/Order.php",
        "<?php\nclass Order {\n    public function tidyUp() {}\n}\n",
    );
    let svc = php(
        "/p/app/Svc.php",
        "<?php\nclass Svc {\n    public function run($x) {\n        $x->tidyUp();\n    }\n}\n",
    );
    let index = CallerIndex::build([("/p/app/Order.php", &order), ("/p/app/Svc.php", &svc)]);
    let method = &order.methods[0];
    let found = index
        .definition_callers("/p/app/Order.php", &order, method, 1)
        .unwrap();
    let range = |_: &str, _: Option<&str>, _: &str| -> Option<(u32, u32)> { None };
    let shorten = |_: &str, _: &str| -> Option<usize> { None };
    let out = render(&View {
        root: Path::new("/p"),
        file: "/p/app/Order.php",
        method,
        depth: 1,
        found: &found,
        range: &range,
        shorten: &shorten,
        source: &SourceLines::default(),
        lang: Lang::En,
        full: false,
    });
    assert!(out.contains("== probable (≈) — "), "{out}");
    assert!(out.contains("app/Svc.php  Svc::run()"), "{out}");
    assert!(!out.contains("uncertain (?)"), "{out}");
}

#[test]
fn a_route_or_top_level_caller_is_one_place_line() {
    let php = |path: &str, text: &str| {
        crate::lang::php::PhpBackend::with_defaults()
            .analyze_source(path, text.as_bytes())
            .graph
    };
    let helpers = php(
        "/p/lib/helpers.php",
        "<?php\n\nfunction format_price($amount)\n{\n    return $amount;\n}\n",
    );
    let page = php(
        "/p/public/invoice.php",
        "<?php\nrequire 'helpers.php';\n\necho format_price(3);\n",
    );
    let index = CallerIndex::build([
        ("/p/lib/helpers.php", &helpers),
        ("/p/public/invoice.php", &page),
    ]);
    let method = &helpers.methods[0];
    let found = index
        .definition_callers("/p/lib/helpers.php", &helpers, method, 1)
        .unwrap();
    let range = |_: &str, _: Option<&str>, _: &str| -> Option<(u32, u32)> { None };
    let shorten = |_: &str, _: &str| -> Option<usize> { None };
    let out = render(&View {
        root: Path::new("/p"),
        file: "/p/lib/helpers.php",
        method,
        depth: 1,
        found: &found,
        range: &range,
        shorten: &shorten,
        source: &SourceLines::default(),
        lang: Lang::En,
        full: false,
    });
    // a procedurális függvény a puszta nevén áll, a fájl-szintű hívó `fájl:sor (top-level)` — nincs `__top__`
    assert!(
        out.starts_with("lib/helpers.php  format_price()  L3-6\n== level 1 — direct callers\n"),
        "{out}"
    );
    assert!(
        out.contains("  public/invoice.php:4 (top-level)\n"),
        "{out}"
    );
    assert!(!out.contains("__top__"), "{out}");
    // route-fájl: `routes/…php`, a mappa neve szegmensre illik
    assert!(is_route_file("/p/routes/api.php"));
    assert!(is_route_file("routes/web.php"));
    assert!(!is_route_file("/p/app/routes.php"));
    assert!(!is_route_file("/p/routes/web.ts"));
}

#[test]
fn the_paths_are_shown_from_the_working_folder_when_the_root_lies_below_it() {
    let cwd = std::env::current_dir().unwrap();
    // a gyökér a munkamappa alatt: az utak a munkamappától
    assert_eq!(display_base(&cwd.join("src").join("graph")), cwd);
    // a gyökér maga a munkamappa, vagy máshol van: marad
    assert_eq!(display_base(&cwd), cwd);
    let elsewhere = Path::new("/p-not-under-the-working-folder");
    assert_eq!(display_base(elsewhere), elsewhere);
    // a munkamappa a gyökér alatt (`<git>/ios`): az utak a munkamappától, mint a `show`-ban
    assert_eq!(
        display_base_from(Path::new("/repo"), Some(PathBuf::from("/repo/ios"))),
        PathBuf::from("/repo/ios")
    );
    assert_eq!(
        display_base_from(Path::new("/repo"), None),
        PathBuf::from("/repo")
    );
}

#[test]
fn deeper_levels_follow_the_certain_callers() {
    let out = output(method_named("rank"), 2);
    let expected =
        "== level 2 — calls the previous level\n  src/users.rs  users::start()  L6-6  ← ";
    assert!(out.contains(expected), "{out}");
}

#[test]
fn definitions_are_selected_by_name_or_container() {
    let rank = graph_of("/p/src/rank.rs", RANK);
    let of = |method: &str| {
        CallersOfCommand::new("x.rs".into(), method.into(), 1, None)
            .definitions(&rank)
            .iter()
            .map(|m| m.container.clone().unwrap_or_default())
            .collect::<Vec<_>>()
    };
    assert_eq!(of("rank"), ["Role", "rank"]);
    assert_eq!(of("Role::rank"), ["Role"]);
    assert_eq!(of("run"), ["rank"]);
    assert!(of("missing").is_empty());
}

#[test]
fn the_selector_splits_into_container_name_and_line() {
    let parsed = |selector: &'static str| {
        let wanted = Wanted::parse(selector);
        (wanted.container, wanted.name, wanted.line)
    };
    assert_eq!(parsed("save"), (None, "save", None));
    assert_eq!(parsed("B::save"), (Some("B"), "save", None));
    assert_eq!(parsed("B.save"), (Some("B"), "save", None));
    assert_eq!(parsed("save@L5"), (None, "save", Some(5)));
    assert_eq!(parsed("B::save@L5"), (Some("B"), "save", Some(5)));
    assert_eq!(
        parsed("App\\Services\\Mailer::send"),
        (Some("App\\Services\\Mailer"), "send", None)
    );
    assert_eq!(parsed("a.py::free"), (Some("a.py"), "free", None));
    assert_eq!(parsed("mail@Lists"), (None, "mail@Lists", None));
}

/// Egy fájl gráfja a megadott (konténer, név, sor) metódusokkal, a konténerek osztályok.
fn graph_with(namespace: Option<&str>, methods: &[(&str, &str, u32)]) -> FileGraph {
    let mut builder = crate::model::FileGraphBuilder::new("/p/a.ts");
    builder.namespace_if_unset(namespace.map(str::to_owned));
    for (container, name, line) in methods {
        builder.method(Method {
            container: Some((*container).to_owned()),
            name: (*name).to_owned(),
            line: *line,
            end_line: Some(*line),
            visibility: None,
            is_static: false,
            is_abstract: false,
            kind: None,
            params: Vec::new(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        });
    }
    builder.build()
}

fn selected(graph: &FileGraph, method: &str) -> Vec<String> {
    CallersOfCommand::new("a.ts".into(), method.into(), 1, None)
        .definitions(graph)
        .iter()
        .map(|m| format!("{}::{}", m.container.as_deref().unwrap_or(""), m.name))
        .collect()
}

#[test]
fn a_line_marked_definition_is_selected_by_name_container_or_line() {
    // JS / TS: a fájl második és harmadik `save` definíciója `save@L<sor>` néven áll a gráfban
    let graph = graph_with(
        None,
        &[
            ("A", "save", 2),
            ("B", "save@L5", 5),
            ("B", "run", 6),
            ("a", "save@L9", 9),
        ],
    );
    assert_eq!(
        selected(&graph, "save"),
        ["A::save", "B::save@L5", "a::save@L9"]
    );
    assert_eq!(selected(&graph, "B::save"), ["B::save@L5"]);
    assert_eq!(selected(&graph, "B.save"), ["B::save@L5"]);
    assert_eq!(selected(&graph, "save@L5"), ["B::save@L5"]);
    assert_eq!(selected(&graph, "save@L2"), ["A::save"]);
    assert_eq!(selected(&graph, "a::save"), ["a::save@L9"]);
    assert!(selected(&graph, "C::save").is_empty());
    assert!(selected(&graph, "save@L7").is_empty());
}

#[test]
fn a_bare_name_in_several_containers_lists_the_candidates() {
    let graph = graph_with(
        None,
        &[("A", "save", 2), ("B", "save@L5", 5), ("B", "run", 6)],
    );
    let listing = |method: &str| {
        let command = CallersOfCommand::new("a.ts".into(), method.into(), 1, None);
        let definitions = command.definitions(&graph);
        command.candidates(Path::new("/p"), "/p/a.ts", &graph, &definitions, Lang::En)
    };
    let out = listing("save").expect("two containers define save");
    assert!(
        out.starts_with("⚠ 2 definitions named save in a.ts"),
        "{out}"
    );
    assert!(out.contains("\n  A::save  L2-2  [method]\n"), "{out}");
    assert!(out.contains("\n  B::save  L5-5  [method]\n"), "{out}");
    // egyértelmű kérés: nincs lista
    assert_eq!(listing("B::save"), None);
    assert_eq!(listing("save@L5"), None);
    assert_eq!(listing("run"), None);
}

#[test]
fn a_namespaced_container_selects_the_definition() {
    let graph = graph_with(
        Some("App\\Services"),
        &[("ClientService", "delete", 10), ("Other", "delete", 20)],
    );
    let wanted = ["ClientService::delete"];
    assert_eq!(selected(&graph, "ClientService::delete"), wanted);
    assert_eq!(
        selected(&graph, "App\\Services\\ClientService::delete"),
        wanted
    );
    assert_eq!(
        selected(&graph, "\\App\\Services\\ClientService::delete"),
        wanted
    );
    assert!(selected(&graph, "App\\Models\\ClientService::delete").is_empty());
}

#[test]
fn the_whole_output_is_capped_unless_full() {
    let text: String = (1..=10).map(|n| format!("line {n}\n")).collect();
    let cut = capped(text.clone(), 4, false, Lang::En);
    assert!(
        cut.starts_with("line 1\nline 2\nline 3\nline 4\n⚠ … truncated at 4 of 10 lines"),
        "{cut}"
    );
    assert_eq!(cut.lines().count(), 5, "{cut}");
    assert!(cut.contains("--full"), "{cut}");
    // `--full` és a korláton belüli kimenet: változatlan
    assert_eq!(capped(text.clone(), 4, true, Lang::En), text);
    assert_eq!(capped(text.clone(), 10, false, Lang::En), text);
}

/// A bizonytalan szakasz `--full` nélkül levágott, `+N` jelzéssel; `--full`-lal teljes.
#[test]
fn the_uncertain_section_is_capped_unless_full() {
    let users: String = (0..20)
        .map(|n| format!("pub fn f{n}(x: &Unknown) -> u8 {{\n    x.role.rank()\n}}\n"))
        .collect();
    let rank = graph_of("/p/src/rank.rs", RANK);
    let users = graph_of("/p/src/users.rs", &users);
    let index = CallerIndex::build([("/p/src/rank.rs", &rank), ("/p/src/users.rs", &users)]);
    let method = &rank.methods[method_named("Role")];
    let found = index
        .definition_callers("/p/src/rank.rs", &rank, method, 1)
        .unwrap();
    let range = |_: &str, _: Option<&str>, _: &str| -> Option<(u32, u32)> { None };
    let shorten = |_: &str, _: &str| -> Option<usize> { None };
    let show = |full: bool| {
        render(&View {
            root: Path::new("/p"),
            file: "/p/src/rank.rs",
            method,
            depth: 1,
            found: &found,
            range: &range,
            shorten: &shorten,
            source: &SourceLines::default(),
            lang: Lang::En,
            full,
        })
    };
    let capped = show(false);
    let section = capped.split_once("== uncertain (?)").unwrap().1;
    assert!(section.contains("more callers (--full)"), "{capped}");
    assert_eq!(section.lines().count(), 1 + UNCERTAIN_LINES + 1, "{capped}");
    let all = show(true);
    assert!(!all.contains("more callers"), "{all}");
    assert!(all.contains("users::f19()"), "{all}");
}

/// `modul::függvény`: a szabad függvényt a fájl modulneve választja ki (fájlnév törzse, `mod.rs` mappája).
#[test]
fn a_module_prefix_selects_the_free_function_of_that_file() {
    let source = "pub fn must_pass() -> u8 {\n    1\n}\n";
    let dominators = graph_of("/p/src/dominators.rs", source);
    let other = graph_of("/p/src/other.rs", source);
    let nested = graph_of("/p/src/graph/mod.rs", source);
    assert!(defines(&dominators, "dominators::must_pass"));
    assert!(defines(&dominators, "algo::dominators::must_pass"));
    assert!(!defines(&other, "dominators::must_pass"));
    assert!(defines(&nested, "graph::must_pass"));
    assert!(!defines(&nested, "mod::other_name"));
}
