//! Az `arch` jelentés tesztjei: Tarjan és tanú-kör kézzel épített gráfon, a teljes jelentés kis PHP-szerű projekten.

use std::path::Path;

use super::*;
use crate::algo::fixtures::{borrowed, child, class, function, method, with_ctor};
use crate::model::FileGraph;

fn adjacency(count: usize, edges: &[(usize, usize)]) -> scc::Adjacency {
    let mut adj = vec![Vec::new(); count];
    for &(from, to) in edges {
        adj[from].push(to);
    }
    adj
}

#[test]
fn tarjan_finds_the_cycle_and_not_the_tail() {
    // 0 → 1 → 2 → 0 kör, a 2 → 3 farok nem része
    let adj = adjacency(4, &[(0, 1), (1, 2), (2, 0), (2, 3)]);
    assert_eq!(scc::components(&adj), vec![vec![0, 1, 2]]);
}

#[test]
fn tarjan_ignores_a_path_that_does_not_close() {
    let adj = adjacency(4, &[(0, 1), (1, 2), (2, 3)]);
    assert!(scc::components(&adj).is_empty());
}

#[test]
fn tarjan_orders_the_components_by_size_and_skips_self_loops() {
    let adj = adjacency(7, &[(0, 1), (1, 0), (2, 3), (3, 4), (4, 2), (5, 5)]);
    let found = scc::components(&adj);
    assert_eq!(found, vec![vec![2, 3, 4], vec![0, 1]]);
}

#[test]
fn tarjan_survives_a_very_long_chain_closed_into_a_ring() {
    let count = 50_000;
    let edges: Vec<(usize, usize)> = (0..count).map(|at| (at, (at + 1) % count)).collect();
    let found = scc::components(&adjacency(count, &edges));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].len(), count);
}

#[test]
fn a_small_group_gets_a_witness_through_every_member() {
    // 0 → 1 → 2 → 3 → 0 és a rövidebb 1 → 2 → 3 → 1 kör
    let adj = adjacency(4, &[(0, 1), (1, 2), (2, 3), (3, 0), (3, 1)]);
    let cycle = scc::witness(&adj, &[0, 1, 2, 3]);
    // kis csoportnál (≤ 6) a minden tagon átmenő kör nyer a rövidebb 1 → 2 → 3 → 1 helyett
    assert_eq!(cycle.len(), 4, "{cycle:?}");
    for pair in 0..cycle.len() {
        let next = cycle[(pair + 1) % cycle.len()];
        assert!(adj[cycle[pair]].contains(&next), "{cycle:?}");
    }
}

fn arch(files: &[(String, FileGraph)]) -> String {
    arch_with(files, false)
}

fn arch_with(files: &[(String, FileGraph)], full: bool) -> String {
    let graph = CallGraph::build(borrowed(files));
    let facts = borrowed(files);
    let project = Project::new(&graph, &facts, Path::new("/p"));
    report(
        &project,
        &Scope::all(),
        &Classifier::default(),
        Lang::En,
        full,
    )
}

fn three_cycle() -> Vec<(String, FileGraph)> {
    vec![
        class("/p/lib/A.php", "A", &[("x", 3, &[("App\\B::y", 4)])]),
        class("/p/lib/B.php", "B", &[("y", 3, &[("App\\C::z", 8)])]),
        class("/p/lib/C.php", "C", &[("z", 3, &[("App\\A::x", 12)])]),
    ]
}

#[test]
fn a_three_class_method_cycle_is_reported_with_its_call_sites() {
    let out = arch(&three_cycle());
    assert!(out.contains("cycles (1):"), "{out}");
    let line = out
        .lines()
        .find(|l| l.contains("method cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("A::x → B::y → C::z → A::x"), "{line}");
    assert!(
        line.contains("(calls: lib/{A.php:4, B.php:8, C.php:12})"),
        "{line}"
    );
}

#[test]
fn a_small_component_gets_a_witness_through_every_member() {
    // 0 ↔ 1 rövid kör, de a 0 → 1 → 2 → 0 mindhármat érinti
    let adj = adjacency(3, &[(0, 1), (1, 0), (1, 2), (2, 0)]);
    assert_eq!(scc::witness(&adj, &[0, 1, 2]), vec![0, 1, 2]);
}

#[test]
fn a_ctor_group_with_a_direct_pair_shows_the_full_cycle_without_a_group_label() {
    let files = vec![
        with_ctor(
            "/p/lib/OrderService.php",
            "OrderService",
            &["PaymentService $payments", "StockService $stock"],
            &[],
        ),
        with_ctor(
            "/p/lib/PaymentService.php",
            "PaymentService",
            &["StockService $stock"],
            &[],
        ),
        with_ctor(
            "/p/lib/StockService.php",
            "StockService",
            &["OrderService $orders"],
            &[],
        ),
    ];
    let out = arch(&files);
    let line = out
        .lines()
        .find(|l| l.contains("ctor cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        line.contains("OrderService → PaymentService → StockService → OrderService"),
        "{line}"
    );
    assert!(!line.contains("group of"), "{line}");
}

#[test]
fn a_method_cycle_covers_its_class_cycle_and_has_no_group_label() {
    let out = arch(&three_cycle());
    assert!(!out.contains("class cycle"), "{out}");
    assert!(!out.contains("group of"), "{out}");
}

#[test]
fn an_inheritance_only_loop_is_no_class_cycle() {
    // Child::charge → Base::charge (parent::) → Child::send ($this->send(), felülírva)
    let files = vec![
        child(
            "/p/lib/Child.php",
            "Child",
            "Base",
            &[("charge", 3, &[("App\\Base::charge", 4)]), ("send", 8, &[])],
        ),
        class(
            "/p/lib/Base.php",
            "Base",
            &[("charge", 3, &[("App\\Child::send", 5)])],
        ),
    ];
    let out = arch(&files);
    assert!(!out.contains("class cycle"), "{out}");
}

#[test]
fn the_group_size_is_shown_only_when_larger_than_the_witness() {
    // A ↔ B és B ↔ C osztály-szinten (a metódusok nem záródnak): a csoport 3, a tanú-kör 2
    let files = vec![
        class(
            "/p/lib/A.php",
            "A",
            &[("x", 3, &[("App\\B::y", 4)]), ("w", 8, &[])],
        ),
        class(
            "/p/lib/B.php",
            "B",
            &[
                ("y", 3, &[]),
                ("z", 8, &[("App\\A::w", 9)]),
                ("p", 12, &[("App\\C::q", 13)]),
                ("s", 16, &[]),
            ],
        ),
        class(
            "/p/lib/C.php",
            "C",
            &[("q", 3, &[]), ("r", 8, &[("App\\B::s", 9)])],
        ),
    ];
    let out = arch(&files);
    let line = out
        .lines()
        .find(|l| l.contains("class cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("A → B → A"), "{line}");
    // a csoport tagjai név szerint
    assert!(line.contains("; group of 3: A, B, C)"), "{line}");
}

#[test]
fn a_near_cycle_that_does_not_close_is_not_reported() {
    let files = vec![
        class("/p/lib/A.php", "A", &[("x", 3, &[("App\\B::y", 4)])]),
        class("/p/lib/B.php", "B", &[("y", 3, &[("App\\C::z", 8)])]),
        class("/p/lib/C.php", "C", &[("z", 3, &[])]),
    ];
    let out = arch(&files);
    assert!(out.contains("cycles: none"), "{out}");
}

#[test]
fn a_class_cycle_without_a_method_cycle_is_reported_at_class_level() {
    // A::x → B::y, B::z → A::w: a metódusok nem záródnak, az osztályok igen
    let files = vec![
        class(
            "/p/lib/A.php",
            "A",
            &[("x", 3, &[("App\\B::y", 4)]), ("w", 8, &[])],
        ),
        class(
            "/p/lib/B.php",
            "B",
            &[("y", 3, &[]), ("z", 8, &[("App\\A::w", 9)])],
        ),
    ];
    let out = arch(&files);
    assert!(out.contains("class cycle A → B → A"), "{out}");
    assert!(out.contains("(calls: lib/{A.php:4, B.php:9})"), "{out}");
}

#[test]
fn a_class_cycle_and_a_ctor_cycle_over_the_same_classes_are_one_line() {
    // A::x → B::y, B::z → A::w (a metódusok nem záródnak), és a két osztály egymást injektálja
    let mut files = vec![
        class(
            "/p/lib/A.php",
            "A",
            &[("x", 13, &[("App\\B::y", 14)]), ("w", 18, &[])],
        ),
        class(
            "/p/lib/B.php",
            "B",
            &[("y", 13, &[]), ("z", 18, &[("App\\A::w", 19)])],
        ),
    ];
    files[0]
        .1
        .methods
        .push(method(Some("A"), "__construct", 5, &["B $b"]));
    files[1]
        .1
        .methods
        .push(method(Some("B"), "__construct", 5, &["A $a"]));
    let out = arch(&files);
    assert!(out.contains("cycles (1):"), "{out}");
    // az osztály-kör hívási helyei nem ismétlődnek: egy sor, az injektálás helyeivel
    assert!(!out.contains("class cycle"), "{out}");
    assert!(
        out.contains(
            "ctor cycle A → B → A  (ctor: lib/{A.php:5, B.php:5}; calls both ways, no method loop)"
        ),
        "{out}"
    );
}

#[test]
fn places_without_a_common_folder_stay_a_plain_list() {
    let files = vec![
        class("/p/lib/A.php", "A", &[("x", 3, &[("App\\B::y", 4)])]),
        class("/p/src/B.php", "B", &[("y", 3, &[("App\\A::x", 8)])]),
    ];
    let out = arch(&files);
    assert!(out.contains("(calls: lib/A.php:4, src/B.php:8)"), "{out}");
}

#[test]
fn constructor_injection_cycles_are_reported_with_the_parameter_line() {
    let files = vec![
        with_ctor("/p/lib/A.php", "A", &["B $b"], &[]),
        with_ctor("/p/lib/B.php", "B", &["?C $c = null"], &[]),
        with_ctor("/p/lib/C.php", "C", &["int $n", "A $a"], &["App\\A"]),
    ];
    let out = arch(&files);
    let line = out
        .lines()
        .find(|l| l.contains("ctor cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("A → B → C → A"), "{line}");
    assert!(line.contains("(ctor: lib/{A.php:5, "), "{line}");
}

#[test]
fn a_method_cycle_whose_classes_inject_each_other_is_one_ctor_and_method_line() {
    // A::x → B::y → C::z → A::x, és A injektálja B-t, B a C-t, C az A-t
    let mut files = three_cycle();
    for (at, (owner, dep)) in [("A", "B $b"), ("B", "C $c"), ("C", "A $a")]
        .into_iter()
        .enumerate()
    {
        files[at]
            .1
            .methods
            .push(method(Some(owner), "__construct", 2, &[dep]));
    }
    let out = arch(&files);
    assert!(out.contains("cycles (1):"), "{out}");
    assert!(
        out.contains(
            "ctor + method cycle A::x → B::y → C::z → A::x  (calls: lib/{A.php:4, B.php:8, C.php:12}; ctor: lib/{A.php:2, B.php:2, C.php:2})"
        ),
        "{out}"
    );
    // injektálás nélkül (vagy nem záródó injektálással) sima metódus-kör marad
    let mut open = three_cycle();
    open[0]
        .1
        .methods
        .push(method(Some("A"), "__construct", 2, &["B $b"]));
    let out = arch(&open);
    assert!(out.contains("  method cycle A::x"), "{out}");
    assert!(
        !out.contains("ctor + method") && !out.contains("; ctor:"),
        "{out}"
    );
}

#[test]
fn method_cycles_come_first_and_ctor_only_cycles_last() {
    // egy négy osztályos ctor-gyűrű (metódus-kör nélkül) és egy két osztályos metódus-kör: a metódus-kör áll elöl
    let files = vec![
        with_ctor("/p/lib/P.php", "P", &["Q $q"], &[]),
        with_ctor("/p/lib/Q.php", "Q", &["R $r"], &[]),
        with_ctor("/p/lib/R.php", "R", &["S $s"], &[]),
        with_ctor("/p/lib/S.php", "S", &["P $p"], &[]),
        class("/p/lib/A.php", "A", &[("x", 3, &[("App\\B::y", 4)])]),
        class("/p/lib/B.php", "B", &[("y", 3, &[("App\\A::x", 8)])]),
    ];
    let out = arch(&files);
    assert!(out.contains("cycles (2):"), "{out}");
    let first = out
        .find("  method cycle A::x")
        .unwrap_or_else(|| panic!("{out}"));
    let last = out
        .find("  ctor cycle P")
        .unwrap_or_else(|| panic!("{out}"));
    assert!(first < last, "{out}");
}

#[test]
fn a_larger_ctor_group_names_its_members() {
    // A → B → C → D → A gyűrű és C ↔ E: öt tagú csoport, nincs minden tagon átmenő kör
    let files = vec![
        with_ctor("/p/lib/A.php", "A", &["B $b"], &[]),
        with_ctor("/p/lib/B.php", "B", &["C $c"], &[]),
        with_ctor("/p/lib/C.php", "C", &["D $d", "E $e"], &[]),
        with_ctor("/p/lib/D.php", "D", &["A $a"], &[]),
        with_ctor("/p/lib/E.php", "E", &["C $c"], &[]),
    ];
    let out = arch(&files);
    let line = out
        .lines()
        .find(|l| l.contains("ctor cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("(ctor: lib/{"), "{line}");
    assert!(line.contains("; group of 5: A, B, C, D, E)"), "{line}");
}

#[test]
fn a_ctor_parameter_is_parsed_and_unions_are_no_edge() {
    assert_eq!(ctor::param_type("B $b"), Some(("B".into(), "b".into())));
    assert_eq!(
        ctor::param_type("?B readonly $b = null"),
        Some(("B".into(), "b".into()))
    );
    assert_eq!(ctor::param_type("A|B $x"), None);
    assert_eq!(ctor::param_type("$untyped"), None);
}

fn layered() -> Vec<(String, FileGraph)> {
    let services = ["Billing", "Orders", "Stock"].map(|name| {
        class(
            &format!("/p/app/Services/{name}Service.php"),
            &format!("{name}Service"),
            &[("run", 3, &[("App\\OrderRepository::find", 5)])],
        )
    });
    let mut files = vec![
        class(
            "/p/app/Http/Controllers/OrderController.php",
            "OrderController",
            &[
                ("direct", 10, &[("App\\OrderRepository::find", 12)]),
                ("viaService", 20, &[("App\\BillingService::run", 21)]),
                ("viaHelper", 30, &[("fetch_order", 31)]),
            ],
        ),
        class(
            "/p/app/Repositories/OrderRepository.php",
            "OrderRepository",
            &[("find", 3, &[])],
        ),
        function(
            "/p/app/helpers.php",
            "fetch_order",
            5,
            &[("App\\OrderRepository::find", 7)],
        ),
    ];
    files.extend(services);
    files
}

#[test]
fn a_controller_calling_a_repository_directly_is_a_skip_violation() {
    let out = arch(&layered());
    let line = out
        .lines()
        .find(|l| l.contains("OrderController::direct"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("skip"), "{line}");
    assert!(line.contains("controller→repository"), "{line}");
    assert!(
        line.contains("OrderRepository::find")
            && line.contains("app/Http/Controllers/OrderController.php:12"),
        "{line}"
    );
    // a service-en át hívó metódus nem sértés
    assert!(!out.contains("viaService"), "{out}");
}

#[test]
fn a_violation_through_a_global_helper_shows_the_whole_chain() {
    let out = arch(&layered());
    let line = out
        .lines()
        .find(|l| l.contains("OrderController::viaHelper"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        line.contains(
            "OrderController::viaHelper → fetch_order() (app/helpers.php:5) → OrderRepository::find"
        ),
        "{line}"
    );
    assert!(
        line.contains("app/Http/Controllers/OrderController.php:31, app/helpers.php:7"),
        "{line}"
    );
}

#[test]
fn few_services_means_no_skip_violation() {
    let mut files = layered();
    files.retain(|(path, _)| !path.contains("Services/Stock") && !path.contains("Services/Orders"));
    let out = arch(&files);
    assert!(!out.contains("skip"), "{out}");
}

#[test]
fn the_layers_section_lists_the_folders_and_the_certain_call_counts() {
    let out = arch(&layered());
    assert!(out.starts_with("layers ("), "{out}");
    assert!(out.contains("Controllers"), "{out}");
    assert!(out.contains("calls: "), "{out}");
    assert!(out.lines().count() <= 25, "{out}");
}

#[test]
fn full_lists_every_violation_without_a_more_line() {
    let mut files = layered();
    for at in 0..12 {
        files.push(class(
            &format!("/p/app/Http/Controllers/Extra{at}Controller.php"),
            &format!("Extra{at}Controller"),
            &[("direct", 10, &[("App\\OrderRepository::find", 12)])],
        ));
    }
    let capped = arch(&files);
    assert!(
        capped.contains("more") || capped.contains("további"),
        "{capped}"
    );
    assert!(!capped.contains("Extra11Controller::direct"), "{capped}");
    let full = arch_with(&files, true);
    assert!(!full.contains("  +"), "{full}");
    for at in 0..12 {
        assert!(
            full.contains(&format!("Extra{at}Controller::direct")),
            "{full}"
        );
    }
}

#[test]
fn a_php_url_helper_class_is_no_route_layer_and_calling_it_is_no_violation() {
    let mut files = layered();
    files.push(class(
        "/p/app/Support/Routes/UrlHelper.php",
        "UrlHelper",
        &[("to", 3, &[])],
    ));
    files.push(class(
        "/p/app/Models/Order.php",
        "Order",
        &[("link", 5, &[("App\\UrlHelper::to", 6)])],
    ));
    let out = arch(&files);
    assert!(!out.contains("route"), "{out}");
    assert!(!out.contains("Order::link"), "{out}");
    // a valódi útvonal-fájl és a nevek: a szabály csak a PHP-osztályokat érinti
    assert!(super::is_route_definition("routes/web.php"));
    assert!(super::is_route_definition("resources/js/routes/index.ts"));
    assert!(!super::is_route_definition(
        "app/Support/Routes/UrlHelper.php"
    ));
    assert!(!super::is_route_definition("app\\Helpers\\Route\\Url.php"));
}

#[test]
fn without_named_layers_the_levels_come_from_the_calls_between_directories() {
    let out = arch(&[
        class("/p/alpha/A.php", "A", &[("x", 3, &[("App\\B::y", 4)])]),
        class("/p/beta/B.php", "B", &[("y", 3, &[("App\\C::z", 4)])]),
        class("/p/gamma/C.php", "C", &[("z", 3, &[])]),
    ]);
    assert!(out.contains("layers by dependency (3; "), "{out}");
    assert!(out.contains("  L0  alpha  1 method"), "{out}");
    assert!(out.contains("  L1  beta  1 method"), "{out}");
    assert!(out.contains("  L2  gamma  1 method"), "{out}");
}

#[test]
fn a_directory_cycle_is_one_level_in_the_dependency_layers() {
    let out = arch(&[
        class("/p/alpha/A.php", "A", &[("x", 3, &[("App\\B::y", 4)])]),
        class(
            "/p/beta/B.php",
            "B",
            &[("y", 3, &[("App\\A::x", 4), ("App\\C::z", 5)])],
        ),
        class("/p/gamma/C.php", "C", &[("z", 3, &[])]),
    ]);
    assert!(out.contains("layers by dependency (2; "), "{out}");
    assert!(
        out.contains("  L0  alpha ↔ beta (cycle)  2 methods"),
        "{out}"
    );
    assert!(out.contains("  L1  gamma  1 method"), "{out}");
}
