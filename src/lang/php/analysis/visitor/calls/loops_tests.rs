//! A ciklus-jelölés (`Call::in_loop`) és a ciklus-tények (`FileGraph::loops`) tesztjei: mi áll a ciklus törzsében,
//! a kollekció-callbackek, az előtöltött forrás, és a ciklusváltozó reláció-jelöltjei.

use crate::lang::php::PhpBackend;
use crate::model::{FileGraph, LazyRead};

/// Egy `App\Reports\Report` osztály egy `run()` metódusa a megadott törzzsel (a törzs a 8. sorban kezdődik).
fn graph(body: &str) -> FileGraph {
    let src = format!(
        "<?php\nnamespace App\\Reports;\nuse App\\Models\\Customer;\nuse App\\Models\\Order;\nclass Report {{\n  function run($items, $orders)\n  {{\n{body}\n  }}\n}}\n"
    );
    PhpBackend::with_defaults()
        .analyze_source("app/Reports/Report.php", src.as_bytes())
        .graph
}

/// A hívások (cél, ciklusban áll-e), a forrás sorrendjében.
fn flags(graph: &FileGraph) -> Vec<(String, bool)> {
    let mut calls: Vec<_> = graph.calls.iter().collect();
    calls.sort_by_key(|call| call.line);
    calls
        .into_iter()
        .map(|call| (call.target.clone(), call.in_loop))
        .collect()
}

fn in_loop(graph: &FileGraph, target: &str) -> bool {
    let found: Vec<bool> = graph
        .calls
        .iter()
        .filter(|call| call.target == target)
        .map(|call| call.in_loop)
        .collect();
    assert_eq!(found.len(), 1, "{target}: {:?}", flags(graph));
    found[0]
}

/// A fájl reláció-jelöltjei: (sor, szöveg, metódus-alak).
fn lazy(graph: &FileGraph) -> Vec<(u32, String, bool)> {
    graph
        .loops
        .iter()
        .flat_map(|fact| fact.lazy.iter())
        .map(|read: &LazyRead| (read.line, read.text.clone(), read.call))
        .collect()
}

#[test]
fn the_foreach_source_runs_once_and_the_body_runs_per_item() {
    let g = graph(
        "    before();\n    foreach (Customer::all() as $customer) {\n      inside($customer);\n    }\n    after();",
    );
    assert!(!in_loop(&g, "before"));
    assert!(!in_loop(&g, "Customer::all"));
    assert!(in_loop(&g, "inside"));
    assert!(!in_loop(&g, "after"));
    assert_eq!(g.loops.len(), 1);
    let fact = &g.loops[0];
    assert_eq!((fact.line, fact.end_line), (9, 11));
    assert_eq!(fact.kind, "foreach");
    assert_eq!(fact.source.as_deref(), Some("Customer::all()"));
    assert_eq!(fact.container.as_deref(), Some("Report"));
    assert_eq!(fact.caller.as_deref(), Some("run"));
}

#[test]
fn for_while_and_do_bodies_are_loops() {
    let g = graph(
        "    for ($i = 0; $i < limit(); $i++) {\n      a();\n    }\n    while (more()) {\n      b();\n    }\n    do {\n      c();\n    } while (again());",
    );
    assert!(in_loop(&g, "a"));
    assert!(in_loop(&g, "b"));
    assert!(in_loop(&g, "c"));
    // a fejléc feltétele nem a törzs
    assert!(!in_loop(&g, "limit"));
    assert!(!in_loop(&g, "more"));
    assert!(!in_loop(&g, "again"));
    let kinds: Vec<&str> = g.loops.iter().map(|fact| fact.kind.as_str()).collect();
    assert_eq!(kinds, ["for", "while", "do"]);
}

#[test]
fn collection_callbacks_are_loops_and_other_closures_are_not() {
    let g = graph(
        "    $items->each(function ($item) {\n      eachBody($item);\n    });\n    $names = $items->map(fn ($item) => mapBody($item));\n    array_map(fn ($x) => arrayBody($x), $items);\n    $items->when(true, function ($q) {\n      whenBody($q);\n    });\n    $later = function () {\n      plainBody();\n    };",
    );
    assert!(in_loop(&g, "eachBody"));
    assert!(in_loop(&g, "mapBody"));
    assert!(in_loop(&g, "arrayBody"));
    assert!(!in_loop(&g, "whenBody"));
    assert!(!in_loop(&g, "plainBody"));
    // a callbacket fogadó hívás maga nem ciklusbeli
    assert!(!in_loop(&g, "each"));
    assert!(!in_loop(&g, "array_map"));
    let kinds: Vec<&str> = g.loops.iter().map(|fact| fact.kind.as_str()).collect();
    assert_eq!(kinds, ["each", "map", "array_map"]);
}

#[test]
fn a_loop_without_calls_in_its_body_leaves_no_fact() {
    let g = graph("    foreach ($items as $item) {\n      $sum = $item;\n    }");
    assert!(g.loops.is_empty(), "{:?}", g.loops);
    assert!(g.calls.iter().all(|call| !call.in_loop));
}

#[test]
fn a_relation_read_on_the_loop_variable_of_a_query_is_a_candidate() {
    let g = graph(
        "    foreach (Order::latest()->get() as $order) {\n      $rows[] = $order->customer->name;\n    }",
    );
    assert_eq!(lazy(&g), [(9, "$order->customer".to_owned(), false)]);
    let read = &g.loops[0].lazy[0];
    assert_eq!(read.name, "customer");
    assert_eq!(read.class.as_deref(), Some("App\\Models\\Order"));
}

#[test]
fn an_eager_loaded_relation_is_not_a_candidate() {
    let eager = graph(
        "    foreach (Customer::with('orders')->get() as $customer) {\n      $rows[] = $customer->orders->count();\n    }",
    );
    assert!(lazy(&eager).is_empty(), "{:?}", lazy(&eager));
    // a változóban tartott, később `load`-dal előtöltött eredmény is az
    let loaded = graph(
        "    $found = Order::latest()->get();\n    $found->load('customer.address');\n    foreach ($found as $order) {\n      $rows[] = $order->customer->name;\n    }",
    );
    assert!(lazy(&loaded).is_empty(), "{:?}", lazy(&loaded));
    // más reláció előtöltése nem fedi
    let other = graph(
        "    foreach (Order::with('items')->get() as $order) {\n      $rows[] = $order->customer->name;\n    }",
    );
    assert_eq!(lazy(&other).len(), 1);
    // nem literál `with(..)`: nem tudni, mi van előtöltve — nincs jelölt
    let unknown = graph(
        "    foreach (Order::with($relations)->get() as $order) {\n      $rows[] = $order->customer->name;\n    }",
    );
    assert!(lazy(&unknown).is_empty(), "{:?}", lazy(&unknown));
}

#[test]
fn plain_attributes_and_unknown_sources_are_not_candidates() {
    // paraméterből jövő kollekció: az előtöltés nem látszik
    let param =
        graph("    foreach ($orders as $order) {\n      $rows[] = $order->customer->name;\n    }");
    assert!(lazy(&param).is_empty(), "{:?}", lazy(&param));
    // dátum / enum / kulcs alakú attribútum, és a nem továbbolvasott tulajdonság
    let attributes = graph(
        "    foreach (Order::all() as $order) {\n      $a = $order->created_at->format('Y');\n      $b = $order->status->value;\n      $c = $order->total;\n      $d = $order->paid->format('Y');\n    }",
    );
    assert!(lazy(&attributes).is_empty(), "{:?}", lazy(&attributes));
}

#[test]
fn a_relation_query_on_the_loop_variable_is_a_candidate_in_any_loop() {
    let g = graph(
        "    foreach ($items as $customer) {\n      $n = $customer->orders()->count();\n      $m = $customer->getItems()->count();\n    }",
    );
    assert_eq!(
        lazy(&g),
        [(9, "$customer->orders()->count()".to_owned(), true)]
    );
}

#[test]
fn the_loop_variable_of_a_model_query_is_typed() {
    let g =
        graph("    foreach (Customer::all() as $customer) {\n      $customer->orders();\n    }");
    let call = g
        .calls
        .iter()
        .find(|call| call.target == "orders")
        .expect("orders call");
    assert_eq!(
        call.resolved.as_deref(),
        Some("App\\Models\\Customer::orders")
    );
    assert!(call.in_loop);
}

#[test]
fn a_query_result_in_a_variable_keeps_its_source() {
    let g = graph(
        "    $found = Order::where('paid', true)->get();\n    foreach ($found as $order) {\n      $rows[] = $order->customer->name;\n    }",
    );
    assert_eq!(lazy(&g), [(10, "$order->customer".to_owned(), false)]);
    // az újra értékül adott változó már nem lekérdezés
    let reset = graph(
        "    $found = Order::all();\n    $found = $items;\n    foreach ($found as $order) {\n      $rows[] = $order->customer->name;\n    }",
    );
    assert!(lazy(&reset).is_empty(), "{:?}", lazy(&reset));
}
