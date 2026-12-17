//! PageRank: kézzel épített szomszédsági listán és kis hívásgráfon.

use super::*;
use crate::algo::fixtures::{borrowed, class};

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

/// Hat hívó a `Hub::run`-ra egy osztályban, a megadott metódusnevekkel; mellette egy `One::go → Core::run`.
/// Egy hívó definíciója: név, sor, a hívott (cél, sor) párok.
type Def<'a> = (&'a str, u32, &'a [(&'a str, u32)]);

fn callers_named(names: &[&str]) -> Vec<(String, crate::model::FileGraph)> {
    let defs: Vec<Def<'_>> = names
        .iter()
        .zip(1u32..)
        .map(|(name, n)| (*name, n * 10, &[("App\\Hub::run", 4)][..]))
        .collect();
    vec![
        class("/p/Gen.php", "Gen", &defs),
        class("/p/Hub.php", "Hub", &[("run", 3, &[])]),
        class("/p/One.php", "One", &[("go", 3, &[("App\\Core::run", 4)])]),
        class("/p/Core.php", "Core", &[("run", 3, &[])]),
    ]
}

#[test]
fn a_numbered_sibling_series_counts_as_one_caller() {
    let stats = |names: &[&str], label: &str| {
        let files = callers_named(names);
        let graph = CallGraph::build(borrowed(&files));
        let ranked = rank(&graph);
        let hit = ranked
            .iter()
            .find(|r| def_label(&graph, r.node) == label)
            .copied()
            .expect(label);
        (hit.score, hit.incoming)
    };
    // `build1` … `build6`: generált sorozat, egy hívó — a `Hub::run` rangja az egy hívójú `Core::run`-é
    let series = ["build1", "build2", "build3", "build4", "build5", "build6"];
    assert_eq!(stats(&series, "Hub::run").1, 1);
    assert_eq!(stats(&series, "Hub::run").0, stats(&series, "Core::run").0);
    // hat különböző nevű hívó: hat hívó, és nagyobb rang, mint az egy hívójú metódusé
    let named = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta"];
    assert_eq!(stats(&named, "Hub::run").1, 6);
    assert!(stats(&named, "Hub::run").0 > stats(&named, "Core::run").0);
    // a sorozat tagjai megmaradnak a rangsorban, a saját hívószámukkal
    assert_eq!(stats(&series, "Gen::build3").1, 0);
}

#[test]
fn via_edges_count_in_the_caller_and_callee_numbers() {
    // két leszármazott `$this->helper()`-rel hívja a szülő (pl. trait / bázis) metódusát: a feloldatlan
    // `$this->m()` hívás a hierarchián át közvetett (`Via`) él — a hívószámba ez is beleszámít
    let base = class("/p/Base.php", "Base", &[("helper", 3, &[])]);
    let heir = |path: &str, name: &str| {
        let mut builder = crate::model::FileGraphBuilder::new(path);
        builder.namespace_if_unset(Some("App".to_owned()));
        let mut declared = crate::algo::fixtures::container(name);
        declared.extends = Some(vec!["App\\Base".to_owned()]);
        builder.container(declared);
        builder.method(crate::algo::fixtures::method(Some(name), "go", 3, &[]));
        let mut call = crate::model::Call::new("method_call", "helper", "internal_helper")
            .at(4)
            .within(Some(name.to_owned()), Some("go".to_owned()));
        call.on = Some("this".to_owned());
        builder.call(call);
        (path.to_owned(), builder.build())
    };
    let files = vec![base, heir("/p/A.php", "A"), heir("/p/B.php", "B")];
    let graph = CallGraph::build(borrowed(&files));
    let ranked = rank(&graph);
    let counts = |label: &str| {
        let hit = ranked
            .iter()
            .find(|r| def_label(&graph, r.node) == label)
            .expect(label);
        (hit.incoming, hit.outgoing)
    };
    assert_eq!(
        counts("Base::helper").0,
        2,
        "a Via-élek is hívónak számítanak"
    );
    assert_eq!(counts("A::go").1, 1);
}

#[test]
fn personalized_rank_is_highest_at_the_seed_and_fades_with_distance() {
    let files = project();
    let graph = CallGraph::build(borrowed(&files));
    let node = |key: &str| graph.node_of(key).expect(key);
    let near = personalized(&graph, &[node("App\\Hub::run")]);
    let at = |key: &str| near.get(&node(key)).copied().unwrap_or(0.0);
    // a mag a legközelebbi; a hívott (1.0) közelebb van, mint a hívó (0.7)
    assert!(at("App\\Hub::run") > at("App\\Leaf::x"), "{near:?}");
    assert!(at("App\\Leaf::x") > at("App\\A::go"), "{near:?}");
    assert!(at("App\\A::go") > 0.0, "{near:?}");
    // a kapcsolat nélküli metódust a séta nem éri el
    assert!(!near.contains_key(&node("App\\Orphan::alone")), "{near:?}");
    let total: f64 = near.values().sum();
    assert!(total <= 1.0 + 1e-9, "{total}");
}

#[test]
fn personalized_rank_reaches_two_hops_through_the_callers_too() {
    let files = project();
    let graph = CallGraph::build(borrowed(&files));
    let node = |key: &str| graph.node_of(key).expect(key);
    // Leaf::y → (hívó) Hub::run → (hívó) A::go: két lépés visszafelé, a közvetlen hívó közelebb
    let near = personalized(&graph, &[node("App\\Leaf::y")]);
    let at = |key: &str| near.get(&node(key)).copied().unwrap_or(0.0);
    assert!(at("App\\Hub::run") > at("App\\A::go"), "{near:?}");
    assert!(at("App\\A::go") > 0.0, "{near:?}");
    assert!(personalized(&graph, &[]).is_empty());
}

#[test]
fn the_size_section_lists_at_most_limit_functions_and_a_per_directory_total() {
    let files = project();
    let graph = CallGraph::build(borrowed(&files));
    let facts = borrowed(&files);
    let project = Project::new(&graph, &facts, std::path::Path::new("/p"));
    let text = size::section(&project, &Scope::all(), Lang::En, 2);
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].starts_with("longest functions, top 2 of "),
        "{text}"
    );
    assert_eq!(lines.len(), 4, "{text}");
    assert!(
        lines[3].starts_with("function lines per directory (functions): . "),
        "{text}"
    );
    // a tesztek nem számítanak
    assert!(!text.contains("HubTest"), "{text}");
}
