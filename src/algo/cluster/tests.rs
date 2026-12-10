//! A `clusters` nézet tesztjei: a Louvain kézzel épített gráfon, a névadás, a hub-súlyozás, és a teljes jelentés kis
//! PHP-szerű projekten (két funkció egy átkötéssel).

use std::path::Path;

use super::files::{FileNet, Link, UNIT, page_key};
use super::*;
use crate::algo::fixtures::{borrowed, class};
use crate::algo::graph::CallGraph;
use crate::model::FileGraph;

fn symmetric(count: usize, edges: &[(usize, usize, u64)]) -> louvain::Adjacency {
    let mut adj = vec![Vec::new(); count];
    for &(a, b, weight) in edges {
        adj[a].push((b, weight));
        adj[b].push((a, weight));
    }
    for list in &mut adj {
        list.sort_unstable();
    }
    adj
}

#[test]
fn two_triangles_joined_by_one_edge_are_two_communities() {
    let adj = symmetric(
        6,
        &[
            (0, 1, 1),
            (0, 2, 1),
            (1, 2, 1),
            (2, 3, 1),
            (3, 4, 1),
            (3, 5, 1),
            (4, 5, 1),
        ],
    );
    assert_eq!(louvain::communities(&adj), vec![0, 0, 0, 1, 1, 1]);
}

#[test]
fn isolated_nodes_stay_alone_and_an_empty_graph_is_fine() {
    let adj = symmetric(4, &[(1, 2, 5)]);
    assert_eq!(louvain::communities(&adj), vec![0, 1, 1, 2]);
    assert!(louvain::communities(&[]).is_empty());
}

#[test]
fn a_heavy_pair_inside_a_ring_wins_over_the_light_edges() {
    // 0–1 és 2–3 nehéz, a gyűrű többi éle könnyű: két pár
    let adj = symmetric(4, &[(0, 1, 50), (1, 2, 1), (2, 3, 50), (3, 0, 1)]);
    assert_eq!(louvain::communities(&adj), vec![0, 0, 1, 1]);
}

#[test]
fn words_split_camel_case_and_drop_role_words() {
    assert_eq!(naming::words("ProcessRefundJob"), ["process", "refund"]);
    assert_eq!(naming::words("RefundController"), ["refund"]);
    assert_eq!(
        naming::words("2024_02_01_000000_create_refunds_table"),
        ["refund"]
    );
    assert_eq!(naming::words("Repositories"), Vec::<String>::new());
    assert_eq!(naming::words("useCart"), ["cart"]);
    assert_eq!(naming::words("Status"), ["status"]);
}

#[test]
fn the_name_is_the_most_common_word_and_a_taken_name_gets_the_central_file() {
    let refund = vec![
        "app/Refunds/RefundService.php",
        "app/Http/Controllers/RefundController.php",
        "resources/js/Pages/Refunds/Create.vue",
        "app/Refunds/Listeners/NotifyFinance.php",
    ];
    assert_eq!(naming::candidates(&refund)[0], "refund");
    let orders = vec![
        "app/Services/OrderService.php",
        "app/Services/StockService.php",
    ];
    let pages = vec![
        "app/Http/Controllers/OrderController.php",
        "resources/js/Pages/Orders/Show.vue",
    ];
    let names = naming::unique_names(&[refund, orders.clone(), pages, orders]);
    assert_eq!(
        names,
        [
            "refund",
            "order",
            "order/OrderController",
            "order/OrderService"
        ]
    );
}

#[test]
fn page_keys_come_from_the_pages_directory() {
    assert_eq!(
        page_key("resources/js/Pages/Orders/Show.vue"),
        Some("Orders/Show")
    );
    assert_eq!(page_key("src/pages/Home.tsx"), Some("Home"));
    assert_eq!(page_key("app/Services/OrderService.php"), None);
}

#[test]
fn hub_files_are_down_weighted() {
    // a 0. fájl 20 másikhoz kötött (hub), az 1–2 pár sima
    let mut net = FileNet {
        paths: (0..21).map(|at| format!("f{at:02}.php")).collect(),
        ..FileNet::default()
    };
    let link = Link {
        weight: UNIT,
        calls: 1,
    };
    for at in 1..21 {
        net.links.insert((0, at), link);
    }
    net.links.insert((1, 2), link);
    let adj = net.adjacency();
    let to_hub = adj[3].iter().find(|(to, _)| *to == 0).unwrap().1;
    let plain = adj[1].iter().find(|(to, _)| *to == 2).unwrap().1;
    assert!(to_hub < plain, "{to_hub} vs {plain}");
}

/// Két funkció: visszatérítés (4 fájl) és rendelés (4 fájl), egy átkötéssel; egy magában álló fájl.
fn two_features() -> Vec<(String, FileGraph)> {
    vec![
        class(
            "/p/app/Http/Controllers/RefundController.php",
            "RefundController",
            &[("store", 5, &[("App\\RefundService::request", 6)])],
        ),
        class(
            "/p/app/Refunds/RefundService.php",
            "RefundService",
            &[(
                "request",
                5,
                &[
                    ("App\\RefundRepository::create", 6),
                    ("App\\RefundNotifier::send", 7),
                    ("App\\OrderRepository::find", 8),
                ],
            )],
        ),
        class(
            "/p/app/Refunds/RefundRepository.php",
            "RefundRepository",
            &[("create", 5, &[])],
        ),
        class(
            "/p/app/Refunds/RefundNotifier.php",
            "RefundNotifier",
            &[("send", 5, &[])],
        ),
        class(
            "/p/app/Http/Controllers/OrderController.php",
            "OrderController",
            &[("cancel", 5, &[("App\\OrderService::cancel", 6)])],
        ),
        class(
            "/p/app/Orders/OrderService.php",
            "OrderService",
            &[(
                "cancel",
                5,
                &[
                    ("App\\OrderRepository::save", 6),
                    ("App\\StockService::release", 7),
                ],
            )],
        ),
        class(
            "/p/app/Orders/OrderRepository.php",
            "OrderRepository",
            &[("save", 5, &[]), ("find", 9, &[])],
        ),
        class(
            "/p/app/Orders/StockService.php",
            "StockService",
            &[("release", 5, &[("App\\OrderRepository::find", 6)])],
        ),
        class("/p/app/Support/Clock.php", "Clock", &[("now", 5, &[])]),
    ]
}

fn clusters_of(files: &[(String, FileGraph)], scope: &Scope, full: bool) -> String {
    let graph = CallGraph::build(borrowed(files));
    let facts = borrowed(files);
    let project = Project::new(&graph, &facts, Path::new("/p"));
    report(&project, scope, Lang::En, full)
}

#[test]
fn two_features_become_two_named_clusters_with_their_link() {
    let out = clusters_of(&two_features(), &Scope::all(), false);
    let expected = "\
feature: order (4 files) · cohesion 0.80
  app/Orders/{OrderService.php, OrderRepository.php, StockService.php} · app/Http/Controllers/OrderController.php
  links → refund (1 call)
feature: refund (4 files) · cohesion 0.75
  app/Refunds/{RefundService.php, RefundNotifier.php, RefundRepository.php} · app/Http/Controllers/RefundController.php
  links → order (1 call)
unclustered: 1 file (no calls to other files in scope)
";
    assert_eq!(out, expected);
}

#[test]
fn the_report_does_not_depend_on_the_input_order() {
    let files = two_features();
    let mut reversed = files.clone();
    reversed.reverse();
    assert_eq!(
        clusters_of(&files, &Scope::all(), true),
        clusters_of(&reversed, &Scope::all(), true)
    );
}

#[test]
fn the_scope_limits_the_files_and_the_cap_cuts_the_file_list() {
    let scope = Scope::from_paths(Path::new("/p"), &[std::path::PathBuf::from("app/Orders")]);
    let out = clusters_of(&two_features(), &scope, false);
    assert!(out.starts_with("feature: order (3 files)"), "{out}");
    assert!(!out.contains("Refund"), "{out}");
    let mut many = two_features();
    for at in 0..4 {
        many.push(class(
            &format!("/p/app/Orders/Step{at}.php"),
            &format!("Step{at}"),
            &[("run", 5, &[("App\\OrderService::cancel", 6)])],
        ));
    }
    let out = clusters_of(&many, &Scope::all(), false);
    // a 4 legközpontibb fájl után a többi száma
    assert!(out.contains(" · +"), "{out}");
    assert!(!out.contains("Step3.php"), "{out}");
    let full = clusters_of(&many, &Scope::all(), true);
    assert!(full.contains("Step3.php"), "{full}");
}

#[test]
fn no_links_in_scope_says_so() {
    let files = vec![class("/p/app/A.php", "A", &[("x", 3, &[])])];
    assert_eq!(
        clusters_of(&files, &Scope::all(), false),
        "clusters: no files in scope call each other\n"
    );
}
