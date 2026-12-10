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
    assert_eq!(
        text::numbered(&lines, 9),
        vec![" 9 │ a".to_owned(), "10 │   b".to_owned()]
    );
}

#[test]
fn the_body_lines_carry_their_file_line_numbers_within_the_budget() {
    let out = context(&project(), &sources(), DEFAULT_BUDGET);
    // a sorszám a fájlé (az 5. sortól), jobbra igazítva; a behúzás a deklarációhoz viszonyított
    assert!(
        out.contains("== body\n 5 │ public function place(Order $order): Order {\n"),
        "{out}"
    );
    assert!(out.contains("\n 8 │     $this->settle($order);\n"), "{out}");
    assert!(out.contains("\n10 │ }\n"), "{out}");
    // a számozott törzs is a kereten belül marad
    for budget in [60, 100, 200] {
        let out = context(&project(), &sources(), budget);
        assert!(out.contains("== body\n 5 │ "), "{budget}: {out}");
        assert!(
            out.len() <= (budget * 4).max(320) + 80,
            "{budget}: {} bytes\n{out}",
            out.len()
        );
    }
}

#[test]
fn numbered_skips_blank_lines_but_keeps_the_real_numbers() {
    let lines = vec![
        "  fn a() {".to_owned(),
        String::new(),
        "      b();".to_owned(),
        "  }".to_owned(),
    ];
    assert_eq!(
        text::numbered(&lines, 98),
        vec![
            " 98 │ fn a() {".to_owned(),
            "100 │     b();".to_owned(),
            "101 │ }".to_owned()
        ]
    );
}

#[test]
fn the_owner_kind_comes_from_the_declaration_line() {
    let lines = |text: &[&str]| text.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
    let php = lines(&[
        "<?php",
        "use App\\Contracts\\Gateway;",
        "// interface Gateway is elsewhere",
        "abstract class BaseGateway implements Gateway",
        "{",
        "    use HasAudit;",
    ]);
    assert_eq!(text::owner_kind(&php, "BaseGateway"), text::Owner::Abstract);
    assert_eq!(text::owner_kind(&php, "Missing"), text::Owner::Other);
    assert_eq!(
        text::owner_kind(&lines(&["interface Gateway", "{"]), "Gateway"),
        text::Owner::Interface
    );
    assert_eq!(
        text::owner_kind(&lines(&["trait HasAudit", "{"]), "HasAudit"),
        text::Owner::Trait
    );
    assert_eq!(
        text::owner_kind(&lines(&["pub trait Store {"]), "Store"),
        text::Owner::Trait
    );
    assert_eq!(
        text::owner_kind(&lines(&["type Reader interface {"]), "Reader"),
        text::Owner::Interface
    );
    assert_eq!(
        text::owner_kind(&lines(&["final class Card extends BaseGateway"]), "Card"),
        text::Owner::Other
    );
}

#[test]
fn a_trait_callee_is_labelled_as_a_trait_and_a_plain_class_is_not() {
    const AUDIT: &str = "/p/app/HasAudit.php";
    let mut files = project();
    files[0] = file(
        SERVICE,
        "OrderService",
        &[("place", 5, 10), ("settle", 12, 13)],
        &[
            ("place", "App\\Order::addItem", 7),
            ("place", "App\\HasAudit::log", 8),
        ],
    );
    files.push(file(AUDIT, "HasAudit", &[("log", 4, 5)], &[]));
    let mut texts = sources();
    texts.insert(
        AUDIT.to_owned(),
        [
            "<?php",
            "trait HasAudit",
            "{",
            "    protected function log(string $event): void {",
            "    }",
            "}",
        ]
        .join("\n"),
    );
    let out = context(&files, &texts, DEFAULT_BUDGET);
    assert!(
        out.contains("HasAudit::log(string $event): void  app/HasAudit.php:4 (trait)\n"),
        "{out}"
    );
    assert!(
        out.contains("Order::addItem(Item $item): static  app/Order.php:4\n"),
        "{out}"
    );
}

/// A `settle` egy sokak által hívott hubot hív: a globális PageRank szerint a hub (2. mélység) a fontosabb, a célból
/// indított személyre szabott rang szerint a közvetlen hívott (`Order::addItem`) előzi — szűk keretben ez fér be.
#[test]
fn a_direct_callee_outranks_a_popular_second_step_callee() {
    let mut files = project();
    files[0] = file(
        SERVICE,
        "OrderService",
        &[("place", 5, 10), ("settle", 12, 13)],
        &[
            ("place", "App\\Order::addItem", 7),
            ("place", "App\\OrderService::settle", 8),
            ("settle", "App\\Hub::run", 13),
        ],
    );
    files.push(file("/p/app/Hub.php", "Hub", &[("run", 3, 4)], &[]));
    for at in 0..6 {
        files.push(file(
            &format!("/p/app/U{at}.php"),
            &format!("U{at}"),
            &[("go", 3, 4)],
            &[("go", "App\\Hub::run", 3)],
        ));
    }
    let graph = CallGraph::build(borrowed(&files));
    let target = graph.node_of("App\\OrderService::place").expect("place");
    let rel = |path: &str| path.trim_start_matches("/p/").to_owned();
    let texts = sources();
    let source = |path: &str| texts.get(path).cloned();
    let lines = text::Lines::new(&source);
    let env = Env::new(&graph, &rel, &lines, target);
    let mut items = collect(&env, target);
    items.sort_by(Item::rank);
    let position = |needle: &str| {
        items
            .iter()
            .position(|item| item.text.contains(needle))
            .unwrap_or_else(|| panic!("{needle}: {items:?}"))
    };
    assert!(
        position("Order::addItem") < position("Hub::run"),
        "{items:?}"
    );
}

/// Egy osztály a megadott névtérben: egy metódus (név, sor, paraméterek) és a belőle induló `X::dispatch` hívások.
fn wired(
    path: &str,
    namespace: &str,
    class: &str,
    def: (&str, u32, &[&str]),
    dispatches: &[(&str, u32)],
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some(namespace.to_owned()));
    builder.container(container(class));
    let (name, line, params) = def;
    builder.method(method(Some(class), name, line, params));
    for (target, at) in dispatches {
        let short = target.rsplit('\\').next().unwrap_or(target);
        builder.call(
            Call::new("static_call", short, "static_call")
                .at(*at)
                .within(Some(class.to_owned()), Some(name.to_owned()))
                .resolved(Some((*target).to_owned())),
        );
    }
    (path.to_owned(), builder.build())
}

/// A csak a `handle(Event $e)` típus-jelzésből felismert (nem regisztrált, nem `app/Listeners` alatti) figyelő is
/// megjelenik a `== wiring` szakaszban, `?`-lel; alatta a figyelő által indított job `handle` sora.
#[test]
fn an_unregistered_listener_and_its_job_are_listed_as_unsure_wiring() {
    let service = wired(
        SERVICE,
        "App",
        "OrderService",
        ("place", 5, &[]),
        &[("App\\Events\\Paid::dispatch", 6)],
    );
    let mut listener = wired(
        "/p/app/Refunds/Listeners/LogPaid.php",
        "App\\Refunds\\Listeners",
        "LogPaid",
        ("handle", 5, &["Paid $event"]),
        &[("App\\Jobs\\PayJob::dispatch", 6)],
    );
    listener
        .1
        .imports
        .insert("Paid".to_owned(), "App\\Events\\Paid".to_owned());
    let job = wired(
        "/p/app/Jobs/PayJob.php",
        "App\\Jobs",
        "PayJob",
        ("handle", 9, &[]),
        &[],
    );
    let out = context(&[service, listener, job], &HashMap::new(), 600);
    assert!(out.contains("== wiring\n"), "{out}");
    let listener_line = out
        .lines()
        .find(|line| line.contains("-> LogPaid::handle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(listener_line.ends_with(" ?"), "{out}");
    assert!(
        out.contains(
            "  app/Refunds/Listeners/LogPaid.php:6  → PayJob::handle  app/Jobs/PayJob.php:9 ?\n"
        ),
        "{out}"
    );
}
