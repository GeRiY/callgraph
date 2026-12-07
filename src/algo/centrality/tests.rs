//! PageRank: kézzel épített szomszédsági listán és kis hívásgráfon.

use super::*;
use crate::algo::fixtures::{borrowed, child, class};

fn sum(values: &[f64]) -> f64 {
    values.iter().sum()
}

#[test]
fn a_hub_outranks_its_leaves_and_the_ranks_sum_to_one() {
    // 1..=4 hívja a 0-t (hub), a hub hívja az 5, 6, 7 leveleket
    let mut out: Adjacency = vec![Vec::new(); 8];
    for edges in out.iter_mut().take(5).skip(1) {
        edges.push((0, 1.0));
    }
    for leaf in 5..=7 {
        out[0].push((leaf, 1.0));
    }
    let rank = pagerank(&out);
    assert!((sum(&rank) - 1.0).abs() < 1e-6, "{rank:?}");
    assert!(rank[0] > rank[5], "{rank:?}");
    assert!(rank[5] > rank[1], "{rank:?}");
    assert!((rank[5] - rank[6]).abs() < 1e-12);
}

#[test]
fn a_weaker_edge_gives_less_rank() {
    // a 0 egy biztos (1.0) és egy közvetett (0.5) hívást végez
    let out: Adjacency = vec![vec![(1, 1.0), (2, 0.5)], Vec::new(), Vec::new()];
    let rank = pagerank(&out);
    assert!(rank[1] > rank[2], "{rank:?}");
}

#[test]
fn an_empty_graph_has_no_ranks() {
    assert!(pagerank(&[]).is_empty());
}

fn project() -> Vec<(String, crate::model::FileGraph)> {
    // három vezérlő hívja a Hub::run-t, az a három levelet; az Orphan senkivel sem áll kapcsolatban
    vec![
        class("/p/A.php", "A", &[("go", 3, &[("App\\Hub::run", 4)])]),
        class("/p/B.php", "B", &[("go", 3, &[("App\\Hub::run", 4)])]),
        class("/p/C.php", "C", &[("go", 3, &[("App\\Hub::run", 4)])]),
        class(
            "/p/Hub.php",
            "Hub",
            &[(
                "run",
                3,
                &[
                    ("App\\Leaf::x", 4),
                    ("App\\Leaf::y", 5),
                    ("App\\Leaf::z", 6),
                ],
            )],
        ),
        class(
            "/p/Leaf.php",
            "Leaf",
            &[("x", 3, &[]), ("y", 7, &[]), ("z", 11, &[])],
        ),
        class("/p/Orphan.php", "Orphan", &[("alone", 3, &[])]),
        class(
            "/p/tests/HubTest.php",
            "HubTest",
            &[("test_it", 3, &[("App\\Leaf::x", 4)])],
        ),
    ]
}

#[test]
fn the_ranking_puts_the_hub_first_and_skips_tests() {
    let files = project();
    let graph = CallGraph::build(borrowed(&files));
    let ranked = rank(&graph);
    let label = |at: usize| def_label(&graph, ranked[at].node);
    assert_eq!(label(0), "Hub::run");
    assert_eq!(ranked[0].score, 1000);
    assert_eq!((ranked[0].incoming, ranked[0].outgoing), (3, 3));
    // a teszt nincs a rangsorban, az árva a végén, 0 fokkal
    assert!(!ranked.iter().any(|r| graph.node(r.node).has(FLAG_TEST)));
    let last = ranked.last().expect("van csomópont");
    assert_eq!(def_label(&graph, last.node), "Orphan::alone");
    assert_eq!(last.incoming + last.outgoing, 0);
    // a hub rangja a levelekénél nagyobb
    let leaf = ranked
        .iter()
        .find(|r| def_label(&graph, r.node) == "Leaf::x")
        .expect("Leaf::x");
    assert!(leaf.score < ranked[0].score);
}

#[test]
fn via_edges_count_in_the_caller_and_callee_numbers() {
    // két osztály hívja a bázis `save`-et; a leszármazott felülírja: ahhoz közvetett (`Via`) él vezet
    let files = vec![
        class("/p/Repo.php", "Repo", &[("save", 3, &[])]),
        child("/p/Sql.php", "Sql", "Repo", &[("save", 3, &[])]),
        class("/p/A.php", "A", &[("go", 3, &[("App\\Repo::save", 4)])]),
        class("/p/B.php", "B", &[("go", 3, &[("App\\Repo::save", 4)])]),
    ];
    let graph = CallGraph::build(borrowed(&files));
    let ranked = rank(&graph);
    let counts = |label: &str| {
        let hit = ranked
            .iter()
            .find(|r| def_label(&graph, r.node) == label)
            .expect(label);
        (hit.incoming, hit.outgoing)
    };
    assert_eq!(counts("Repo::save").0, 2);
    assert_eq!(counts("Sql::save").0, 2, "a Via-élek is hívónak számítanak");
    assert_eq!(counts("A::go").1, 2);
}
