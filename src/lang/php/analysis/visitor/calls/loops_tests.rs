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

/// A `$var`-on hívott `target` metódus feloldott célja.
fn resolved_on(graph: &FileGraph, var: &str, target: &str) -> Option<String> {
    let found: Vec<_> = graph
        .calls
        .iter()
        .filter(|call| call.target == target && call.on.as_deref() == Some(var))
        .collect();
    assert_eq!(found.len(), 1, "{var}->{target}: {:?}", flags(graph));
    found[0].resolved.clone()
}

const COLLECTION: &str = "Illuminate\\Support\\Collection";

#[test]
fn a_method_on_a_query_result_is_a_collection_call_not_a_model_query() {
    // a lekérdezés a ciklus előtt fut le: a `$rows->get($k)` / `->count()` / `->first(fn …)` memóriában dolgozik
    let g = graph(
        "    $rows = Order::where('paid', true)->get();\n    foreach ($items as $k) {\n      $a = $rows->get($k);\n      $b = $rows->count();\n      $c = $rows->first(fn ($o) => $o->id === $k);\n      $d = $rows->where('id', $k)->first();\n    }",
    );
    for method in ["get", "count", "first", "where"] {
        assert_eq!(
            resolved_on(&g, "$rows", method),
            Some(format!("{COLLECTION}::{method}")),
            "{method}"
        );
    }
    // `all()`, `pluck()` és a `DB::table(..)->get()` eredménye is kollekció
    let all = graph(
        "    $all = Order::all();\n    $ids = Order::where('paid', true)->pluck('id');\n    $raw = DB::table('orders')->get();\n    $all->first();\n    $ids->count();\n    $raw->sum('total');",
    );
    assert_eq!(
        resolved_on(&all, "$all", "first"),
        Some(format!("{COLLECTION}::first"))
    );
    assert_eq!(
        resolved_on(&all, "$ids", "count"),
        Some(format!("{COLLECTION}::count"))
    );
    assert_eq!(
        resolved_on(&all, "$raw", "sum"),
        Some(format!("{COLLECTION}::sum"))
    );
}

#[test]
fn a_method_on_an_unfinished_builder_stays_a_model_query() {
    let g = graph(
        "    $q = Order::where('paid', true);\n    $scoped = Order::query()->filter($items)->latest();\n    foreach ($items as $k) {\n      $a = $q->count();\n      $b = $q->where('id', $k)->first();\n      $c = $scoped->get();\n    }",
    );
    assert_eq!(
        resolved_on(&g, "$q", "count").as_deref(),
        Some("App\\Models\\Order::count")
    );
    assert_eq!(
        resolved_on(&g, "$q", "where").as_deref(),
        Some("App\\Models\\Order::where")
    );
    // a `filter` az építőn scope, nem kollekció-metódus
    assert_eq!(
        resolved_on(&g, "$scoped", "get").as_deref(),
        Some("App\\Models\\Order::get")
    );
    // az újra értékül adott változó alakja az utolsó értékadásé
    let reset =
        graph("    $rows = Order::all();\n    $rows = Order::query();\n    $rows->count();");
    assert_eq!(
        resolved_on(&reset, "$rows", "count").as_deref(),
        Some("App\\Models\\Order::count")
    );
    // a modell-példány (nem építő, nem kollekció) hívása változatlan
    let model = graph("    $order = Order::find(1);\n    $order->save();");
    assert_eq!(
        resolved_on(&model, "$order", "save").as_deref(),
        Some("App\\Models\\Order::save")
    );
}

#[test]
fn a_cached_value_is_not_an_instance_of_the_cache_facade() {
    let g = graph(
        "    $cached = Cache::remember('orders', 60, fn () => Order::all());\n    foreach ($items as $k) {\n      $a = $cached->first(fn ($o) => $o->id === $k);\n    }",
    );
    assert_eq!(resolved_on(&g, "$cached", "first"), None);
}

#[test]
fn the_loading_methods_of_a_result_collection_stay_queries() {
    let g = graph("    $found = Order::latest()->get();\n    $found->load('customer');");
    assert_eq!(
        resolved_on(&g, "$found", "load").as_deref(),
        Some("App\\Models\\Order::load")
    );
}

#[test]
fn a_collection_method_on_the_loop_variable_is_not_a_relation_candidate() {
    // `$group->sortBy(..)->first()`, `->where(..)->count()`: kollekció-elemen, memóriában; a reláció marad jelölt
    let g = graph(
        "    foreach ($items as $group) {\n      $a = $group->sortBy('total')->first();\n      $b = $group->where('paid', true)->count();\n      $c = $group->pluck('id')->first();\n      $d = $group->orders()->count();\n    }",
    );
    assert_eq!(
        lazy(&g),
        [(12, "$group->orders()->count()".to_owned(), true)]
    );
}

#[test]
fn a_row_closure_of_an_unknown_method_is_an_unsure_loop() {
    let g = graph(
        "    $items->column(fn ($row) => rowBody($row->id));\n    $items->defer(fn () => deferBody());\n    $items->when(true, fn ($row) => whenBody($row->id));\n    $items->label(fn ($row) => unusedBody());\n    $items->visible(function ($query) {\n      queryBody($query->id);\n    });\n    $items->each(fn ($item) => eachBody($item->id));",
    );
    assert!(in_loop(&g, "rowBody"));
    assert!(in_loop(&g, "eachBody"));
    // paraméter nélküli, nem soronkénti (`when`), a paramétert nem olvasó és a nem sor nevű closure nem ciklus
    assert!(!in_loop(&g, "deferBody"));
    assert!(!in_loop(&g, "whenBody"));
    assert!(!in_loop(&g, "unusedBody"));
    assert!(!in_loop(&g, "queryBody"));
    let kinds: Vec<(&str, bool)> = g
        .loops
        .iter()
        .map(|fact| (fact.kind.as_str(), fact.unsure))
        .collect();
    assert_eq!(kinds, [("column", true), ("each", false)]);
    assert_eq!(g.loops[0].source.as_deref(), Some("$items"));
    // a bizonytalan ciklus hívása találgatott ciklusbeli; a biztosé nem
    let guess = |target: &str| {
        let call = g.calls.iter().find(|call| call.target == target).unwrap();
        crate::model::loop_guess(&g.loops, call)
    };
    assert!(guess("rowBody"));
    assert!(!guess("eachBody"));
    assert!(!guess("deferBody"));
}

#[test]
fn a_row_closure_inside_a_real_loop_is_a_sure_loop_call() {
    let g = graph(
        "    foreach ($orders as $order) {\n      $items->column(fn ($row) => rowBody($row->id));\n    }",
    );
    let call = g
        .calls
        .iter()
        .find(|call| call.target == "rowBody")
        .unwrap();
    assert!(call.in_loop);
    assert!(!crate::model::loop_guess(&g.loops, call));
}
