//! The second `--depth` level: several references from one top-level caller stay separate rows.

use super::CallerIndex;
use crate::model::{Call, FileGraph, FileGraphBuilder};

fn graph(file: &str, namespace: &str, calls: Vec<Call>) -> FileGraph {
    let mut b = FileGraphBuilder::new(file);
    b.namespace_if_unset(Some(namespace.to_owned()));
    for call in calls {
        b.call(call);
    }
    b.build()
}

fn call(target: &str, resolved: &str, line: u32, container: Option<&str>, caller: &str) -> Call {
    Call::new("static_call", target, "external_call")
        .at(line)
        .within(container.map(str::to_owned), Some(caller.to_owned()))
        .resolved(Some(resolved.to_owned()))
}

#[test]
fn two_routes_to_one_action_stay_two_rows() {
    let songs = graph(
        "/p/SongController.php",
        "App\\Http",
        vec![call(
            "SongService::deleteSongs",
            "App\\SongService::deleteSongs",
            14,
            Some("SongController"),
            "destroy",
        )],
    );
    let routes = graph(
        "/p/routes.php",
        "",
        vec![
            call(
                "SongController::destroy",
                "App\\Http\\SongController::destroy",
                5,
                None,
                "__top__",
            ),
            call(
                "SongController::destroy",
                "App\\Http\\SongController::destroy",
                6,
                None,
                "__top__",
            ),
        ],
    );
    let index = CallerIndex::build([
        ("/p/SongController.php", &songs),
        ("/p/routes.php", &routes),
    ]);
    let first = index.callers("SongService::deleteSongs", 1).unwrap();
    let (rows, _) = index.parents_of_with_skips(&first, 2, false);
    let mut lines: Vec<u32> = rows
        .iter()
        .filter(|row| row.level == 2)
        .map(|row| row.line)
        .collect();
    lines.sort();
    assert_eq!(lines, vec![5, 6]);
}

#[test]
fn top_level_caller_keeps_one_row_per_referenced_target() {
    let blog = graph(
        "/p/BlogController.php",
        "App\\Http",
        vec![
            call(
                "Article::published",
                "App\\Article::published",
                17,
                Some("BlogController"),
                "list",
            ),
            call(
                "Article::published",
                "App\\Article::published",
                38,
                Some("BlogController"),
                "show",
            ),
        ],
    );
    let routes = graph(
        "/p/routes.php",
        "",
        vec![
            call(
                "BlogController::list",
                "App\\Http\\BlogController::list",
                41,
                None,
                "__top__",
            ),
            call(
                "BlogController::show",
                "App\\Http\\BlogController::show",
                42,
                None,
                "__top__",
            ),
        ],
    );
    let index = CallerIndex::build([("/p/BlogController.php", &blog), ("/p/routes.php", &routes)]);
    let first = index.callers("Article::published", 1).unwrap();
    assert_eq!(first.len(), 2);
    let (rows, _) = index.parents_of_with_skips(&first, 2, false);
    let mut lines: Vec<(u32, &str)> = rows
        .iter()
        .filter(|row| row.level == 2)
        .map(|row| (row.line, row.target.as_str()))
        .collect();
    lines.sort();
    assert_eq!(
        lines,
        vec![
            (41, "App\\Http\\BlogController::list"),
            (42, "App\\Http\\BlogController::show"),
        ]
    );
}

/// A diamond (`go` → `left` / `right` → `run`), two call sites in one caller, a recursive call and a
/// name-only (unresolved) caller: the traversal order of both depth walks is pinned row by row.
fn diamond() -> Vec<(&'static str, FileGraph)> {
    let own = |target: &str, line: u32, container: &str, caller: &str| {
        call(target, target, line, Some(container), caller)
    };
    vec![
        (
            "/p/mid.ts",
            graph(
                "/p/mid.ts",
                "",
                vec![
                    own("Leaf::run", 10, "Mid", "left"),
                    own("Leaf::run", 11, "Mid", "left"),
                    own("Leaf::run", 20, "Mid", "right"),
                ],
            ),
        ),
        (
            "/p/top.ts",
            graph(
                "/p/top.ts",
                "",
                vec![
                    own("Mid::left", 5, "Top", "go"),
                    own("Mid::right", 6, "Top", "go"),
                    own("Top::go", 7, "Top", "go"),
                ],
            ),
        ),
        (
            "/p/main.ts",
            graph("/p/main.ts", "", vec![own("Top::go", 3, "Main", "boot")]),
        ),
        (
            "/p/loose.ts",
            graph(
                "/p/loose.ts",
                "",
                vec![
                    Call::new("function_call", "go", "external_call")
                        .at(9)
                        .within(Some("Loose".to_owned()), Some("poke".to_owned())),
                ],
            ),
        ),
    ]
}

fn shape(rows: &[super::CallerRow]) -> Vec<(usize, &str, &str, u32)> {
    rows.iter()
        .map(|row| (row.level, row.file.as_str(), row.caller.as_str(), row.line))
        .collect()
}

#[test]
fn diamond_with_recursion_keeps_the_level_walk_order() {
    let graphs = diamond();
    let index = CallerIndex::build(graphs.iter().map(|(path, graph)| (*path, graph)));
    let rows = index.callers("Leaf::run", 5).unwrap();
    assert_eq!(
        shape(&rows),
        vec![
            (1, "/p/mid.ts", "left", 10),
            (1, "/p/mid.ts", "left", 11),
            (1, "/p/mid.ts", "right", 20),
            (2, "/p/top.ts", "go", 5),
            (2, "/p/top.ts", "go", 6),
            (3, "/p/main.ts", "boot", 3),
            (3, "/p/top.ts", "go", 7),
        ]
    );
    // a shallower walk is a prefix of the deeper one
    let two = index.callers("Leaf::run", 2).unwrap();
    assert_eq!(shape(&two), shape(&rows)[..5].to_vec());
}

#[test]
fn diamond_with_recursion_keeps_the_parent_walk_order() {
    let graphs = diamond();
    let index = CallerIndex::build(graphs.iter().map(|(path, graph)| (*path, graph)));
    let first = index.callers("Leaf::run", 1).unwrap();
    assert_eq!(first.len(), 3);
    // without --guess: the name-only caller of `go` is only counted
    let (rows, skipped) = index.parents_of_with_skips(&first, 4, false);
    assert_eq!(
        shape(&rows),
        vec![
            (2, "/p/top.ts", "go", 5),
            (2, "/p/top.ts", "go", 6),
            (3, "/p/main.ts", "boot", 3),
        ]
    );
    let targets: Vec<&str> = rows.iter().map(|row| row.target.as_str()).collect();
    assert_eq!(targets, vec!["Mid::left", "Mid::right", "Top::go"]);
    assert_eq!(skipped, vec![0, 1, 0]);
    // with --guess: it becomes a row (sorted by file among its level), marked as guessed
    let (rows, skipped) = index.parents_of_with_skips(&first, 4, true);
    assert_eq!(
        shape(&rows),
        vec![
            (2, "/p/top.ts", "go", 5),
            (2, "/p/top.ts", "go", 6),
            (3, "/p/loose.ts", "poke", 9),
            (3, "/p/main.ts", "boot", 3),
        ]
    );
    let guessed: Vec<bool> = rows.iter().map(|row| row.guessed).collect();
    assert_eq!(guessed, vec![false, false, true, false]);
    assert!(skipped.is_empty());
    // the same rows twice in the front do not change the walk
    let doubled: Vec<_> = first.iter().chain(&first).cloned().collect();
    let (again, _) = index.parents_of_with_skips(&doubled, 4, false);
    assert_eq!(again.len(), 3);
}

/// JS / TS / Vue: a másik fájlból importált függvény hívása a fájlútra kulcsol (`út::függvény`), a hívott
/// függvény saját kulcsa `modul::függvény` — a mély bejárás a fájl-kulcson át is megtalálja a hívót.
#[test]
fn js_import_caller_continues_the_walk() {
    let api = graph(
        "/p/resources/js/api/orders.ts",
        "",
        vec![call(
            "post",
            "axios::post",
            10,
            Some("orders"),
            "cancelOrder",
        )],
    );
    let page = graph(
        "/p/resources/js/Pages/Orders/Show.vue",
        "",
        vec![call(
            "cancelOrder",
            "resources/js/api/orders.ts::cancelOrder",
            17,
            Some("Show"),
            "onCancel",
        )],
    );
    let index = CallerIndex::build([
        ("/p/resources/js/api/orders.ts", &api),
        ("/p/resources/js/Pages/Orders/Show.vue", &page),
    ]);
    let first = index.callers("axios::post", 1).unwrap();
    assert_eq!(first.len(), 1);
    let (rows, _) = index.parents_of_with_skips(&first, 2, false);
    let callers: Vec<&str> = rows.iter().map(|row| row.caller.as_str()).collect();
    assert_eq!(callers, ["onCancel"]);
    assert!(rows.iter().all(|row| !row.guessed));
    // a szintenkénti bejárás (`callers --depth`) ugyanígy
    let deep = index.callers("axios::post", 2).unwrap();
    assert!(
        deep.iter()
            .any(|row| row.level == 2 && row.caller == "onCancel")
    );
}
