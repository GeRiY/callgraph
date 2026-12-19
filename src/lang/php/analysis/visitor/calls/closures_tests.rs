//! A closure / nyíl-függvény csomópontok tesztjei: a csomópont (név, tartomány, paraméterek, típusok, `use`), a
//! hívásaik a closure nevén, a befoglalótól vezető hivatkozás-él, a címke és a Pest-szerepek.

use crate::lang::php::PhpBackend;
use crate::model::{Call, ClosureMeta, FileGraph, Method};

fn analyze(path: &str, src: &str) -> FileGraph {
    PhpBackend::with_defaults()
        .analyze_source(path, src.as_bytes())
        .graph
}

/// A closure-csomópont (`Method` + többletadat) a teljes neve szerint.
fn node<'a>(g: &'a FileGraph, name: &str) -> (&'a Method, &'a ClosureMeta) {
    let found = g
        .methods
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| {
            panic!(
                "no node {name}: {:?}",
                g.methods.iter().map(|m| &m.name).collect::<Vec<_>>()
            )
        });
    let meta = g
        .closure_of(found.container.as_deref(), &found.name)
        .expect("closure meta");
    (found, meta)
}

fn calls_of<'a>(g: &'a FileGraph, caller: &str) -> Vec<&'a Call> {
    g.calls
        .iter()
        .filter(|c| c.caller.as_deref() == Some(caller) && c.kind != "closure")
        .collect()
}

const FACTORY: &str = "<?php\nnamespace App\\Booking;\nclass BookingResources\n{\n    public function register(Resources $resources): void\n    {\n        $resources->factory(AppointmentService::class,\n            fn (AppointmentRepository $repository, ClockInterface $clock): AppointmentService => new AppointmentService($repository, $clock));\n    }\n}\n";

#[test]
fn an_arrow_function_argument_is_a_node_with_range_params_and_return_type() {
    let g = analyze("app/Booking/BookingResources.php", FACTORY);
    let (m, meta) = node(&g, "register.{closure@8}");
    assert_eq!(m.container.as_deref(), Some("BookingResources"));
    assert_eq!((m.line, m.end_line), (8, Some(8)));
    assert_eq!(
        m.params,
        ["AppointmentRepository $repository", "ClockInterface $clock"]
    );
    assert_eq!(m.return_type.as_deref(), Some("AppointmentService"));
    assert_eq!(m.kind.as_deref(), Some("closure"));
    assert!(!m.is_static);
    assert!(meta.arrow);
    assert_eq!(meta.enclosing, "register");
    assert_eq!(meta.short(), "{closure@8}");
    assert_eq!(
        meta.label.as_deref(),
        Some("factory(AppointmentService::class)")
    );
    // `new AppointmentService` a closure hívása, nem a metódusé
    let new = |caller: &str| {
        calls_of(&g, caller)
            .into_iter()
            .filter(|c| c.kind == "new")
            .count()
    };
    assert_eq!(new("register.{closure@8}"), 1);
    assert_eq!(new("register"), 0);
}

#[test]
fn the_enclosing_method_has_one_reference_edge_to_the_closure() {
    let g = analyze("app/Booking/BookingResources.php", FACTORY);
    let edges: Vec<&Call> = g.calls.iter().filter(|c| c.kind == "closure").collect();
    assert_eq!(edges.len(), 1, "{edges:?}");
    let edge = edges[0];
    assert_eq!(edge.caller.as_deref(), Some("register"));
    assert_eq!(edge.container.as_deref(), Some("BookingResources"));
    assert_eq!(edge.target, "register.{closure@8}");
    assert_eq!(
        edge.resolved.as_deref(),
        Some("App\\Booking\\BookingResources::register.{closure@8}")
    );
    assert!(edge.is_reference());
    assert_eq!(edge.category, "internal_helper");
    assert_eq!(edge.line, 8);
}

#[test]
fn a_pest_file_has_a_runnable_node_per_test_and_helper_nodes() {
    let src = "<?php\nuse App\\AppointmentService;\n\ntest('cancellation', function (AppointmentService $service): void {\n    ensure($service->cancel(42));\n});\n\nit('books a slot', function () {\n    ensure(book());\n});\nbeforeEach(function () {\n    seed();\n});\ndescribe('group', function () {\n    it('nested', fn () => check());\n});\n";
    let g = analyze("tests/Feature/CancelTest.php", src);
    let (m, meta) = node(&g, "{closure@4}");
    assert_eq!(m.container, None);
    assert_eq!((m.line, m.end_line), (4, Some(6)));
    assert_eq!(m.kind.as_deref(), Some("test"));
    assert_eq!(meta.role.as_deref(), Some("test"));
    assert_eq!(meta.enclosing, "__top__");
    assert_eq!(meta.display(), "test('cancellation')");
    assert_eq!(m.params, ["AppointmentService $service"]);
    assert_eq!(m.return_type.as_deref(), Some("void"));
    // a hívása a closure-é, nem a fájl felső szintjéé
    let cancel: Vec<_> = calls_of(&g, "{closure@4}")
        .into_iter()
        .filter(|c| c.target == "cancel")
        .collect();
    assert_eq!(cancel.len(), 1);
    assert!(calls_of(&g, "__top__").iter().all(|c| c.target != "cancel"));
    let (_, second) = node(&g, "{closure@8}");
    assert_eq!(second.display(), "it('books a slot')");
    assert_eq!(second.role.as_deref(), Some("test"));
    assert_eq!(node(&g, "{closure@11}").1.role.as_deref(), Some("helper"));
    // a `describe` tároló, nem teszt; a benne álló `it` teszt
    let (container, group) = node(&g, "{closure@14}");
    assert_eq!(group.role.as_deref(), Some("container"));
    assert_eq!(container.kind.as_deref(), Some("closure"));
    let (_, nested) = node(&g, "{closure@14}.{closure@15}");
    assert_eq!(nested.role.as_deref(), Some("test"));
    assert_eq!(nested.enclosing, "{closure@14}");
}

#[test]
fn a_closure_inside_a_closure_is_nested_and_owns_its_calls() {
    let src = "<?php\nclass A {\n  function run() {\n    $f = function () {\n      return array_map(fn ($x) => $x->id, []);\n    };\n  }\n}\n";
    let g = analyze("a.php", src);
    let (outer, outer_meta) = node(&g, "run.{closure@4}");
    assert_eq!((outer.line, outer.end_line), (4, Some(6)));
    assert!(!outer_meta.arrow);
    let (inner, inner_meta) = node(&g, "run.{closure@4}.{closure@5}");
    assert_eq!(inner_meta.enclosing, "run.{closure@4}");
    assert!(inner_meta.arrow);
    assert_eq!(inner.line, 5);
    // az `array_map` a külső closure hívása
    assert!(
        calls_of(&g, "run.{closure@4}")
            .iter()
            .any(|c| c.target == "array_map")
    );
    assert!(calls_of(&g, "run").iter().all(|c| c.target != "array_map"));
    // két hivatkozás-él: metódus → külső, külső → belső
    let mut edges: Vec<(String, String)> = g
        .calls
        .iter()
        .filter(|c| c.kind == "closure")
        .map(|c| (c.caller.clone().unwrap(), c.target.clone()))
        .collect();
    edges.sort();
    assert_eq!(
        edges,
        [
            ("run".to_owned(), "run.{closure@4}".to_owned()),
            (
                "run.{closure@4}".to_owned(),
                "run.{closure@4}.{closure@5}".to_owned()
            ),
        ]
    );
}

#[test]
fn two_closures_on_one_line_get_a_column_ordered_suffix() {
    let src =
        "<?php\nclass A {\n  function run() {\n    return [fn () => 1, fn () => 2];\n  }\n}\n";
    let g = analyze("a.php", src);
    let (_, first) = node(&g, "run.{closure@4}");
    let (_, second) = node(&g, "run.{closure@4:2}");
    assert!(first.column < second.column);
    assert_eq!(second.short(), "{closure@4:2}");
}

#[test]
fn a_static_closure_keeps_its_use_variables_and_types() {
    let src = "<?php\nfunction build($a, $b) {\n    return static function (int $n) use ($a, &$b): int {\n        return $n + $a;\n    };\n}\n";
    let g = analyze("a.php", src);
    let (m, meta) = node(&g, "build.{closure@3}");
    assert!(m.is_static);
    assert_eq!(m.container, None);
    assert_eq!(m.params, ["int $n"]);
    assert_eq!(m.return_type.as_deref(), Some("int"));
    assert_eq!(meta.uses, ["$a", "&$b"]);
    assert_eq!((m.line, m.end_line), (3, Some(5)));
    assert_eq!(meta.enclosing, "build");
}

#[test]
fn code_without_closures_gets_no_closure_nodes_or_edges() {
    let g = analyze(
        "a.php",
        "<?php\nclass A {\n  function run($x) {\n    return strlen($x);\n  }\n}\n",
    );
    assert!(g.closures.is_empty());
    assert_eq!(g.methods.len(), 1);
    assert!(g.calls.iter().all(|c| c.kind != "closure"));
}
