//! A modul-szintű konstansok olvasása (`const_fetch`): mikor rögzítjük, és mikor nem.

use crate::core::SourceFile;
use crate::lang::{Language, js::JsFrontend};

/// (konténer, hívó, cél, kategória, feloldott, sor) a `const_fetch` hívásokból.
type Read = (String, String, String, String, Option<String>, u32);

fn reads(path: &str, src: &str) -> Vec<Read> {
    let a = JsFrontend::with_defaults()
        .analyze(&SourceFile::new(path, src.as_bytes().to_vec(), None))
        .unwrap();
    a.graph
        .calls
        .into_iter()
        .filter(|c| c.kind == "const_fetch")
        .map(|c| {
            (
                c.container.unwrap_or_default(),
                c.caller.unwrap_or_default(),
                c.target,
                c.category,
                c.resolved,
                c.line,
            )
        })
        .collect()
}

fn has(found: &[Read], container: &str, caller: &str, target: &str, resolved: &str, line: u32) {
    assert!(
        found.iter().any(|r| r.0 == container
            && r.1 == caller
            && r.2 == target
            && r.4.as_deref() == Some(resolved)
            && r.5 == line),
        "{container}::{caller} {target} {resolved} L{line} in {found:?}"
    );
}

#[test]
fn own_constants_are_read_in_functions_methods_and_the_top_level() {
    let found = reads(
        "/p/x.ts",
        concat!(
            "const LIMIT = 10;\n",
            "export const NAME = 'x';\n",
            "function one() { return LIMIT + 1; }\n",
            "const two = () => NAME + LIMIT;\n",
            "class K { m() { return LIMIT; } }\n",
            "const BOTH = LIMIT * 2;\n",
        ),
    );
    has(&found, "x", "one", "LIMIT", "x::LIMIT", 3);
    has(&found, "x", "two", "NAME", "x::NAME", 4);
    has(&found, "x", "two", "LIMIT", "x::LIMIT", 4);
    has(&found, "K", "m", "LIMIT", "x::LIMIT", 5);
    has(&found, "x", "__module__", "LIMIT", "x::LIMIT", 6);
    assert_eq!(found.len(), 5, "{found:?}");
    assert!(found.iter().all(|r| r.3 == "internal_helper"), "{found:?}");
}

#[test]
fn shadowed_property_type_and_export_positions_are_not_reads() {
    let found = reads(
        "/p/x.ts",
        concat!(
            "const LIMIT = 10;\n",
            "function a(LIMIT: number) { return LIMIT; }\n",
            "function b() { const LIMIT = 1; return LIMIT; }\n",
            "function c(o: any) { return o.LIMIT + ({ LIMIT: 1 }).LIMIT; }\n",
            "function e(x: typeof LIMIT): LIMIT_T { return x as typeof LIMIT; }\n",
            "function f() { return LIMIT; }\n",
            "const g = (LIMIT) => LIMIT;\n",
            "export { LIMIT };\n",
        ),
    );
    // a deklaráció, a paraméter, a helyi név, a tulajdonság-kulcs, a típus és az export-lista nem olvasás
    assert_eq!(found.len(), 1, "{found:?}");
    has(&found, "x", "f", "LIMIT", "x::LIMIT", 6);
}

#[test]
fn a_jsx_attribute_name_is_not_a_read_but_its_value_is() {
    let found = reads(
        "/p/x.tsx",
        "const LIMIT = 3;\nfunction P() { return <div LIMIT=\"1\" data={LIMIT} />; }\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    has(&found, "x", "P", "LIMIT", "x::LIMIT", 2);
}

#[test]
fn a_called_name_and_a_repeat_on_one_line_are_one_edge_at_most() {
    let found = reads(
        "/p/x.js",
        concat!(
            "const LIMIT = 1;\n",
            "function f() { LIMIT(); new LIMIT(); return LIMIT + LIMIT; }\n",
            "function g() {\n  return LIMIT;\n}\n",
        ),
    );
    // `f`: csak a `LIMIT + LIMIT` (egyszer, soronként); `g`: egy
    assert_eq!(found.len(), 2, "{found:?}");
    has(&found, "x", "f", "LIMIT", "x::LIMIT", 2);
    has(&found, "x", "g", "LIMIT", "x::LIMIT", 4);
}

#[test]
fn functions_and_method_objects_are_not_constants() {
    let found = reads(
        "/p/x.js",
        concat!(
            "const RUN = () => 1;\n",
            "const API = { get() { return 1; } };\n",
            "function f() { return RUN() + API.get(); }\n",
            "function g() { return [RUN, API]; }\n",
        ),
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn imported_constants_resolve_like_imported_calls() {
    let found = reads(
        "/p/x.js",
        concat!(
            "import { LIMIT, MAX_ITEMS as maxItems, helper } from './a';\n",
            "import DEFAULT_ONE from './b';\n",
            "import * as NS from './c';\n",
            "import { PKG_CONST } from 'lodash';\n",
            "function f() { return LIMIT + maxItems + helper() + DEFAULT_ONE + NS.x + PKG_CONST; }\n",
        ),
    );
    assert_eq!(found.len(), 2, "{found:?}");
    for (target, name) in [("LIMIT", "::LIMIT"), ("maxItems", "::MAX_ITEMS")] {
        let r = found.iter().find(|r| r.2 == target).unwrap();
        assert_eq!(
            (r.0.as_str(), r.1.as_str(), r.3.as_str()),
            ("x", "f", "module_use")
        );
        assert!(
            r.4.as_deref().is_some_and(|v| v.ends_with(name)),
            "{found:?}"
        );
    }
}

#[test]
fn a_vue_script_setup_constant_is_read_in_the_setup_functions() {
    let found = reads(
        "/p/Card.vue",
        "<script setup>\nconst MAX = 3\nfunction go() { return MAX }\nconst twice = () => MAX * 2\n</script>\n<template><div /></template>\n",
    );
    has(&found, "Card", "go", "MAX", "Card::MAX", 3);
    has(&found, "Card", "twice", "MAX", "Card::MAX", 4);
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn any_named_literal_initializer_const_is_read_but_not_calls_or_functions() {
    let found = reads(
        "/p/x.ts",
        concat!(
            "const config = { timeout: 5 };\n",
            "const routes = [{ path: '/', component: () => 1 }];\n",
            "const frozen = Object.freeze({ a: 1 });\n",
            "const sized = 5 as const;\n",
            "const neg = -1;\n",
            "const state = ref(0);\n",
            "const fmt = (x) => x;\n",
            "const svc = new Svc();\n",
            "const alias = make();\n",
            "const bag = { run() {}, f: () => 1 };\n",
            "let counter = 0;\n",
            "function f() { return [config, routes, frozen, sized, neg, state, fmt, svc, alias, bag, counter]; }\n",
        ),
    );
    let mut names: Vec<&str> = found.iter().map(|r| r.2.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["config", "frozen", "neg", "routes", "sized"],
        "{found:?}"
    );
    has(&found, "x", "f", "config", "x::config", 12);
}

#[test]
fn an_imported_name_is_a_read_unless_the_file_calls_it() {
    let found = reads(
        "/p/x.js",
        concat!(
            "import { config, useThing, lower, helper, Panel } from './a';\n",
            "function f() { useThing(); return config.timeout; }\n",
            "function g() { lower(); return lower; }\n",
            "function h() { return [helper]; }\n",
            "function i() { return <Panel />; }\n",
        ),
    );
    assert_eq!(found.len(), 1, "{found:?}");
    let r = &found[0];
    assert_eq!(
        (r.1.as_str(), r.2.as_str(), r.3.as_str()),
        ("f", "config", "module_use")
    );
    assert!(
        r.4.as_deref().is_some_and(|v| v.ends_with("::config")),
        "{found:?}"
    );
}
