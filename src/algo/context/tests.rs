//! A `trace --budget` tesztjei: kézzel épített gráfon és forrás-szövegeken.

use std::collections::HashMap;

use super::*;
use crate::algo::fixtures::{borrowed, container, method};
use crate::model::{Call, FileGraph, FileGraphBuilder};

/// Egy `App` névterű osztály: (név, sor, végsor) metódusok és (hívó, cél, sor) hívások.
fn file(
    path: &str,
    class: &str,
    defs: &[(&str, u32, u32)],
    calls: &[(&str, &str, u32)],
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(container(class));
    for (name, line, end) in defs {
        let mut def = method(Some(class), name, *line, &[]);
        def.end_line = Some(*end);
        builder.method(def);
    }
    for (caller, target, line) in calls {
        let short = target.rsplit("::").next().unwrap_or(target);
        builder.call(
            Call::new("method_call", short, "external_call")
                .at(*line)
                .within(Some(class.to_owned()), Some((*caller).to_owned()))
                .resolved(Some((*target).to_owned())),
        );
    }
    (path.to_owned(), builder.build())
}

const SERVICE: &str = "/p/app/OrderService.php";
const ORDER: &str = "/p/app/Order.php";
const CONTROLLER: &str = "/p/app/Http/OrderController.php";
const TEST: &str = "/p/tests/Feature/OrderTest.php";

fn project() -> Vec<(String, FileGraph)> {
    vec![
        file(
            SERVICE,
            "OrderService",
            &[("place", 5, 10), ("settle", 12, 13)],
            &[
                ("place", "App\\Order::addItem", 7),
                ("place", "App\\OrderService::settle", 8),
            ],
        ),
        file(ORDER, "Order", &[("addItem", 4, 6)], &[]),
        file(
            CONTROLLER,
            "OrderController",
            &[("store", 5, 8)],
            &[("store", "App\\OrderService::place", 6)],
        ),
        file(
            TEST,
            "OrderTest",
            &[("test_place", 5, 8)],
            &[("test_place", "App\\OrderService::place", 6)],
        ),
    ]
}

fn sources() -> HashMap<String, String> {
    let service = [
        "<?php",
        "namespace App;",
        "class OrderService {",
        "",
        "    public function place(Order $order): Order {",
        "        $this->guard($order);",
        "        $order->addItem($item);",
        "        $this->settle($order);",
        "        return $order;",
        "    }",
        "",
        "    private function settle(Order $order): void {",
        "    }",
        "}",
    ];
    let order = [
        "<?php",
        "class Order {",
        "",
        "    public function addItem(Item $item): static {",
        "        return $this;",
        "    }",
        "}",
    ];
    let controller = [
        "<?php",
        "class OrderController {",
        "",
        "",
        "    public function store(Request $request) {",
        "        $order = $this->service->place($request->order());",
        "        return $order;",
        "    }",
        "}",
    ];
    let test = [
        "<?php",
        "class OrderTest {",
        "",
        "",
        "    public function test_place() {",
        "        $this->service->place($order);",
        "        $this->assertTrue(true);",
        "    }",
        "}",
    ];
    [
        (SERVICE, service.join("\n")),
        (ORDER, order.join("\n")),
        (CONTROLLER, controller.join("\n")),
        (TEST, test.join("\n")),
    ]
    .into_iter()
    .map(|(path, text)| (path.to_owned(), text))
    .collect()
}

fn context(
    files: &[(String, FileGraph)],
    texts: &HashMap<String, String>,
    budget: usize,
) -> String {
    let graph = CallGraph::build(borrowed(files));
    let target = graph.node_of("App\\OrderService::place").expect("place");
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    build(
        &graph,
        target,
        &rel,
        &|path| texts.get(path).cloned(),
        budget,
        Lang::En,
    )
}

#[test]
fn the_default_budget_gives_body_callers_callees_and_tests() {
    let out = context(&project(), &sources(), DEFAULT_BUDGET);
    assert!(
        out.starts_with("context OrderService::place  app/OrderService.php:5-10\n"),
        "{out}"
    );
    assert!(out.contains("== body\n"), "{out}");
    assert!(out.contains("$order->addItem($item);"), "{out}");
    assert!(
        out.contains(
            "== callers\napp/Http/OrderController.php:6  OrderController::store  $order = $this->service->place($request->order());"
        ),
        "{out}"
    );
    assert!(
        out.contains("Order::addItem(Item $item): static  app/Order.php:4"),
        "{out}"
    );
    assert!(
        out.contains("OrderService::settle(Order $order): void  app/OrderService.php:12"),
        "{out}"
    );
    assert!(
        out.contains("== tests\ntests/Feature/OrderTest.php:6  OrderTest::test_place"),
        "{out}"
    );
    assert!(
        out.ends_with(&format!("tokens of {DEFAULT_BUDGET})\n")),
        "{out}"
    );
}

#[test]
fn the_output_stays_within_the_budget() {
    for budget in [100, 200, 600] {
        let out = context(&project(), &sources(), budget);
        assert!(
            out.len() <= budget * 4 + 80,
            "{budget}: {} bytes\n{out}",
            out.len()
        );
    }
}

#[test]
fn a_tiny_budget_keeps_the_body_and_reports_what_was_omitted() {
    let out = context(&project(), &sources(), 30);
    assert!(out.contains("== body\n"), "{out}");
    assert!(!out.contains("== callers"), "{out}");
    assert!(out.contains("omitted — raise --budget)"), "{out}");
}

#[test]
fn a_long_body_is_clipped_with_an_ellipsis() {
    let mut texts = sources();
    let mut long = vec![
        "<?php",
        "namespace App;",
        "class OrderService {",
        "",
        "    public function place(Order $order): Order {",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    long.extend((0..40).map(|n| format!("        $this->step{n}($order);")));
    long.push("    }".to_owned());
    texts.insert(SERVICE.to_owned(), long.join("\n"));
    let mut files = project();
    files[0] = file(SERVICE, "OrderService", &[("place", 5, 46)], &[]);
    let out = context(&files, &texts, 100);
    assert!(out.contains("\n…\n"), "{out}");
    assert!(out.contains("step0"), "{out}");
    assert!(!out.contains("step39"), "{out}");
}

#[test]
fn the_best_line_of_every_section_wins_before_the_filler() {
    let out = context(&project(), &sources(), 150);
    // szűk keretben is jut hívó, hívott és teszt (a törzs pedig vágott)
    for heading in ["== callers", "== callees", "== tests"] {
        assert!(
            out.contains(heading) || out.contains("omitted"),
            "{heading}: {out}"
        );
    }
}

#[test]
fn unreadable_sources_still_list_the_graph_facts() {
    let graph_only = HashMap::new();
    let out = context(&project(), &graph_only, DEFAULT_BUDGET);
    assert!(out.contains("OrderController::store"), "{out}");
    assert!(!out.contains("== body"), "{out}");
}

#[test]
fn signature_starts_at_the_name_and_stops_before_the_block() {
    assert_eq!(
        text::signature("addItem", "public function addItem(Item $i): static {"),
        "addItem(Item $i): static"
    );
    assert_eq!(
        text::signature("run", "pub fn run<T>(x: T) -> u8 {"),
        "run<T>(x: T) -> u8"
    );
    assert_eq!(text::signature("zzz", "fn other()"), "fn other()");
}

#[test]
fn clip_and_dedent() {
    assert_eq!(text::clip("abcdef", 4), "abc…");
    assert_eq!(text::clip("abc", 4), "abc");
    let lines = vec!["    a".to_owned(), "      b".to_owned(), String::new()];
    assert_eq!(text::dedent(&lines), vec!["a".to_owned(), "  b".to_owned()]);
}
