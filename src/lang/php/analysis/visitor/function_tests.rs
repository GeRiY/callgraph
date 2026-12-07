//! A felső szintű PHP-függvények (`function f() {}`) mint definíciók: konténer nélküli `function` metódus, és a
//! bennük álló hívások / sztringek / írások hívója a függvény neve (nem `__top__`).

use crate::lang::php::PhpBackend;
use crate::model::FileGraph;

fn graph(src: &str) -> FileGraph {
    PhpBackend::with_defaults()
        .analyze_source("f.php", src.as_bytes())
        .graph
}

fn functions(g: &FileGraph) -> Vec<(String, u32, u32)> {
    g.methods
        .iter()
        .filter(|m| m.container.is_none() && m.kind.as_deref() == Some("function"))
        .map(|m| (m.name.clone(), m.line, m.end_line.unwrap_or(0)))
        .collect()
}

#[test]
fn top_level_function_is_a_definition() {
    let g = graph(
        "<?php\n/** Greets. */\nfunction greet(string $who, int ...$rest): string\n{\n    return strtoupper($who);\n}\n",
    );
    let m = g
        .methods
        .iter()
        .find(|m| m.name == "greet")
        .expect("function method");
    assert_eq!(m.container, None);
    assert_eq!(m.kind.as_deref(), Some("function"));
    assert_eq!((m.line, m.end_line), (3, Some(6)));
    assert_eq!(m.params, vec!["string $who", "int ...$rest"]);
    assert_eq!(m.return_type.as_deref(), Some("string"));
    assert_eq!(m.doc.as_deref(), Some("Greets."));
    assert!(m.body.as_deref().unwrap_or("").contains("strtoupper"));
    assert!(g.containers.is_empty());
}

#[test]
fn functions_in_namespaces_and_function_exists_guards_are_found() {
    let g = graph(
        "<?php\nnamespace App\\Support;\n\nfunction a() {}\n\nif (!function_exists('b')) {\n    function b() {}\n} elseif (true) {\n    function c() {}\n} else {\n    function d() {}\n}\n\nif (!function_exists('e')):\n    function e() {}\nendif;\n",
    );
    let names: Vec<String> = functions(&g).into_iter().map(|f| f.0).collect();
    assert_eq!(names, vec!["a", "b", "c", "d", "e"]);
    // osztály nélküli fájl, a feltételes osztály-deklarációt nem érinti
    let g = graph("<?php\nif (!class_exists('X')) {\n    class X { function m() {} }\n}\n");
    assert!(functions(&g).is_empty());
    assert!(g.containers.is_empty());
}

#[test]
fn a_class_file_keeps_its_methods_and_gains_its_functions() {
    let g = graph(
        "<?php\nfunction helper() { return 1; }\nclass A { function m() { return helper(); } }\n",
    );
    assert_eq!(functions(&g).len(), 1);
    let m = g.methods.iter().find(|m| m.name == "m").unwrap();
    assert_eq!(m.container.as_deref(), Some("A"));
    assert_eq!(m.kind, None);
}

#[test]
fn calls_inside_a_function_are_attributed_to_it() {
    let g = graph(
        "<?php\nfunction work($x)\n{\n    return strlen($x) + helper();\n}\n\nwork('abc');\n",
    );
    let caller_of = |target: &str| {
        g.calls
            .iter()
            .find(|c| c.target == target)
            .and_then(|c| c.caller.clone())
    };
    assert_eq!(caller_of("strlen").as_deref(), Some("work"));
    assert_eq!(caller_of("helper").as_deref(), Some("work"));
    // a függvényen kívüli hívás marad `__top__`
    let outer: Vec<_> = g.calls.iter().filter(|c| c.target == "work").collect();
    assert_eq!(outer.len(), 1);
    assert_eq!(outer[0].caller.as_deref(), Some("__top__"));
    assert!(g.calls.iter().all(|c| c.container.is_none()));
}

#[test]
fn strings_and_control_flow_inside_a_function_use_its_name() {
    let g = graph(
        "<?php\nfunction pick($x)\n{\n    $k = 'status-key';\n    if ($x) {\n        return 'yes-value';\n    }\n    return 'no-value';\n}\n$t = 'top-level-string';\n",
    );
    let caller_of_string = |value: &str| {
        g.strings
            .iter()
            .find(|s| s.value == value)
            .and_then(|s| s.caller.clone())
    };
    assert_eq!(caller_of_string("status-key").as_deref(), Some("pick"));
    assert_eq!(caller_of_string("yes-value").as_deref(), Some("pick"));
    assert_eq!(
        caller_of_string("top-level-string").as_deref(),
        Some("__top__")
    );
    let flow = g.control_flow.first().expect("if in function");
    assert_eq!(flow.caller.as_deref(), Some("pick"));
}

#[test]
fn types_do_not_leak_in_or_out_of_a_function() {
    // a függvény előtti felső szintű változó típusa a függvény után is megvan
    let g = graph(
        "<?php\nnamespace A;\nuse B\\Book;\n$b = new Book();\nfunction f($b) { $b->inside(); }\n$b->after();\n",
    );
    let resolved = |name: &str| {
        g.calls
            .iter()
            .find(|c| c.target == name)
            .and_then(|c| c.resolved.clone())
    };
    assert_eq!(resolved("inside"), None);
    assert_eq!(resolved("after").as_deref(), Some("B\\Book::after"));
}
