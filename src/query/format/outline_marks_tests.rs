//! Az outline jelölései: `(ref)` hivatkozás-hívásnál, `[test]` / `[tests]`, `wire` / `inject` / `nav` kategória-oszlop.

use super::Formatter;
use super::outline::{Outline, grep_outline};
use crate::i18n::Lang;
use crate::model::{Call, Container, FileGraphBuilder, Method};
use crate::query::QueryResult;
use crate::query::snippet::SourceLines;

fn method(container: &str, name: &str, line: u32, kind: Option<&str>) -> Method {
    Method {
        container: Some(container.to_owned()),
        name: name.to_owned(),
        line,
        end_line: Some(line + 2),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: kind.map(str::to_owned),
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

fn call(kind: &str, target: &str, category: &str, line: u32, handler: Option<bool>) -> Call {
    Call {
        in_loop: false,
        container: Some("View".to_owned()),
        caller: Some("body".to_owned()),
        line,
        end_line: None,
        kind: kind.to_owned(),
        target: target.to_owned(),
        resolved: None,
        on: None,
        category: category.to_owned(),
        args: None,
        handler,
        from: None,
    }
}

fn container(kind: &str, name: &str, line: u32, end_line: u32) -> Container {
    Container {
        kind: kind.to_owned(),
        name: name.to_owned(),
        line,
        end_line,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    }
}

fn view(calls: Vec<Call>) -> QueryResult {
    let mut b = FileGraphBuilder::new("src/View.swift");
    b.container(container("class", "View", 1, 30));
    b.method(method("View", "body", 3, None));
    for c in calls {
        b.call(c);
    }
    QueryResult::new(b.build(), None)
}

fn plain(rows: &[QueryResult]) -> String {
    Outline.format(rows, Lang::En)
}

fn grep(rows: &[QueryResult]) -> String {
    grep_outline(rows, Lang::En, &SourceLines::default(), None)
}

#[test]
fn reference_calls_are_marked_in_outline_and_grep() {
    let rows = [view(vec![
        call("method_call", "vm.send", "internal_helper", 5, Some(true)),
        call("reference", "viewModel.refresh", "internal_helper", 6, None),
        call("method_call", "vm.load", "internal_helper", 7, None),
    ])];
    let text = plain(&rows);
    assert!(text.contains("vm.send (ref)"), "{text}");
    assert!(text.contains("viewModel.refresh (ref)"), "{text}");
    assert!(text.contains("vm.load,"), "{text}");
    let found = grep(&rows);
    assert!(found.contains("L5 (ref)"), "{found}");
    assert!(found.contains("L6 (ref)"), "{found}");
    assert!(found.contains("L7\n"), "{found}");
}

#[test]
fn wire_inject_nav_show_the_kind_as_the_column() {
    let rows = [view(vec![
        call(
            "wire",
            "RealtimeSocket::onFrame",
            "internal_helper",
            5,
            None,
        ),
        call("inject", "Store", "swiftui_api", 6, None),
        call("nav", "DetailView", "swiftui_view", 7, None),
    ])];
    let text = plain(&rows);
    assert!(
        text.contains("    wire RealtimeSocket::onFrame\n"),
        "{text}"
    );
    assert!(text.contains("    inject Store\n"), "{text}");
    assert!(text.contains("    nav DetailView\n"), "{text}");
}

#[test]
fn test_functions_and_test_modules_are_marked() {
    let mut b = FileGraphBuilder::new("src/lib.rs");
    b.container(container("module", "tests", 1, 40));
    for (i, name) in ["a", "b", "c"].iter().enumerate() {
        b.method(method("tests", name, 3 + 5 * i as u32, Some("test")));
    }
    let text = plain(&[QueryResult::new(b.build(), None)]);
    assert!(text.contains("module tests [tests]  L1-40\n"), "{text}");
    assert!(text.contains("  3 tests  L3-15\n"), "{text}");
    assert!(!text.contains("a()"), "{text}");

    // kevés teszt: a tagok maradnak, a `[test]` a sor végén
    let mut b = FileGraphBuilder::new("src/lib.rs");
    b.container(container("module", "tests", 1, 10));
    b.method(method("tests", "only", 3, Some("test")));
    b.method(method("tests", "helper", 6, None));
    let text = plain(&[QueryResult::new(b.build(), None)]);
    assert!(text.contains("  only()  L3-5 [test]\n"), "{text}");
    assert!(text.contains("  helper()  L6-8\n"), "{text}");
    assert!(text.contains("module tests  L1-10\n"), "{text}");
}

#[test]
fn go_resolved_targets_are_shown_short_in_the_outline() {
    let go_call = |target: &str, resolved: &str, category: &str, container: &str| {
        let mut c = call("method_call", target, category, 5, None);
        c.container = Some(container.to_owned());
        c.resolved = Some(resolved.to_owned());
        c
    };
    let mut b = FileGraphBuilder::new("src/command.go");
    b.namespace_if_unset(Some("cobra".to_owned()));
    b.container(container("class", "Command", 1, 30));
    b.method(method("Command", "body", 3, None));
    // the own receiver: just the method name; a typed local / param of another type: `Type::method`
    b.call(go_call(
        "c.Flags",
        "cobra\\Command::Flags",
        "internal_helper",
        "Command",
    ));
    b.call(go_call(
        "d.Name",
        "cobra\\Other::Name",
        "external_call",
        "Command",
    ));
    let text = plain(&[QueryResult::new(b.build(), None)]);
    assert!(text.contains("internal_helper Flags\n"), "{text}");
    assert!(text.contains("external_call Other::Name\n"), "{text}");
    assert!(!text.contains("cobra\\"), "{text}");
}

#[test]
fn std_calls_are_hidden_by_default_and_restored_on_request() {
    let mut rows = [view(vec![
        call("method_call", "store.load", "internal_helper", 5, None),
        call("method_call", "items.map", "native_swift", 6, None),
        call("method_call", "items.filter", "native_swift", 7, None),
        call("method_call", "items.map", "native_swift", 8, None),
    ])];
    // alapból: a projekt hívásai megmaradnak, a beépítettek helyett egy záró sor (az egyedi célok számával)
    let text = plain(&rows);
    assert!(text.contains("    internal_helper store.load\n"), "{text}");
    assert!(!text.contains("native_swift"), "{text}");
    assert!(text.ends_with("(+2 std: filter, map)\n"), "{text}");
    let hu = Outline.format(&rows, Lang::Hu);
    assert!(hu.ends_with("(+2 std: filter, map)\n"), "{hu}");
    assert_eq!(text.lines().count(), hu.lines().count(), "{text}\n{hu}");
    // a `--grep` nézetben (a találat maga is lehet beépített hívás) semmi sem marad el
    let found = grep(&rows);
    assert!(
        found.contains("    native_swift items.filter, items.map\n"),
        "{found}"
    );
    assert!(!found.contains("std calls"), "{found}");
    // `--full` (a sor `std_calls` jelzője): a régi kimenet, záró sor nélkül
    rows[0].std_calls = true;
    let full = plain(&rows);
    assert!(
        full.contains("    native_swift items.filter, items.map\n"),
        "{full}"
    );
    assert!(full.contains("    internal_helper store.load\n"), "{full}");
    assert!(!full.contains("std calls"), "{full}");
    assert_eq!(full.lines().count(), text.lines().count(), "{full}\n{text}");
}

#[test]
fn more_than_three_hidden_std_names_keep_the_count() {
    let rows = [view(vec![
        call("method_call", "items.map", "native_swift", 6, None),
        call("method_call", "items.filter", "native_swift", 7, None),
        call("method_call", "items.sorted", "native_swift", 8, None),
        call("method_call", "items.reduce", "native_swift", 9, None),
    ])];
    let text = plain(&rows);
    assert!(text.ends_with("(+4 std calls, --full)\n"), "{text}");
    let hu = Outline.format(&rows, Lang::Hu);
    assert!(hu.ends_with("(+4 std hívás, --full)\n"), "{hu}");
}

#[test]
fn an_outline_without_std_calls_has_no_summary_line() {
    let rows = [view(vec![call(
        "method_call",
        "store.load",
        "internal_helper",
        5,
        None,
    )])];
    let text = plain(&rows);
    assert!(text.ends_with("    internal_helper store.load\n"), "{text}");
}

#[test]
fn repeated_import_modules_are_grouped() {
    let rows = [view(vec![
        call(
            "method_call",
            "@/components/ui/dialog::DialogContent",
            "component_use",
            5,
            None,
        ),
        call(
            "method_call",
            "@/components/ui/dialog::Dialog",
            "component_use",
            5,
            None,
        ),
        call(
            "method_call",
            "@/components/ui/button::Button",
            "component_use",
            6,
            None,
        ),
        call(
            "method_call",
            "lucide-vue-next::Trash2",
            "component_use",
            7,
            None,
        ),
        call(
            "method_call",
            "@inertiajs/vue3::useForm",
            "inertia",
            8,
            None,
        ),
        call("method_call", "vue::ref", "vue_api", 9, None),
        call("method_call", "vue::computed", "vue_api", 9, None),
        // hivatkozás-jelöléssel nem csoportosítható
        call("reference", "./api::load", "package_use", 10, None),
        call("method_call", "./api::save", "package_use", 11, None),
    ])];
    let text = plain(&rows);
    assert!(
        text.contains(
            "    component_use @/components/ui/button::Button, @/components/ui/dialog::{Dialog, DialogContent}, lucide-vue-next::Trash2\n"
        ),
        "{text}"
    );
    // egyetlen tag, nem import-specifikáció (`vue`), vagy jelölt elem: változatlan
    assert!(
        text.contains("    inertia @inertiajs/vue3::useForm\n"),
        "{text}"
    );
    assert!(
        text.contains("    vue_api vue::computed, vue::ref\n"),
        "{text}"
    );
    assert!(
        text.contains("    package_use ./api::load (ref), ./api::save\n"),
        "{text}"
    );
}

#[test]
fn the_compact_cap_keeps_a_grouped_module_whole() {
    let mut calls = vec![
        call("method_call", "@/m::A", "package_use", 5, None),
        call("method_call", "@/m::B", "package_use", 5, None),
    ];
    for n in 1..=11 {
        calls.push(call(
            "method_call",
            &format!("pkg{n:02}"),
            "package_use",
            6,
            None,
        ));
    }
    let text = super::outline::compact_outline(&[view(calls)], Lang::En);
    assert!(
        text.contains(
            "    package_use @/m::{A, B}, pkg01, pkg02, pkg03, pkg04, pkg05, pkg06, pkg07, … +4\n"
        ),
        "{text}"
    );
}
fn php(source: &str) -> QueryResult {
    let graph = crate::lang::php::PhpBackend::with_defaults()
        .analyze_source("tests/AppointmentTest.php", source.as_bytes())
        .graph;
    QueryResult::new(graph, None)
}

#[test]
fn php_attributes_prefix_class_and_method_lines_only() {
    let text = plain(&[php(
        "<?php\nnamespace App\\Tests;\nuse Kaly\\Attributes\\Test;\nuse Kaly\\Attributes\\Dataset;\n#[Group('booking'), Covers(AppointmentService::class)]\nfinal class AppointmentTest {\n    #[Inject] private AppointmentService $service;\n    #[Test]\n    #[Dataset('appointments', limit: 3)]\n    public function cancellation(#[FromContainer] AppointmentService $service, #[Env('TZ')] string $tz = 'UTC'): void {}\n}\n",
    )]);
    assert!(
        text.contains(
            "#[Group('booking')] #[Covers(AppointmentService::class)] class AppointmentTest"
        ),
        "{text}"
    );
    assert!(
        text.contains("  #[Test] #[Dataset('appointments', limit: 3)] cancellation"),
        "{text}"
    );
    // parameters and properties only in the JSON
    assert!(
        !text.contains("FromContainer") && !text.contains("Inject"),
        "{text}"
    );
    let json = super::json::Json.format(&[php(
        "<?php\nclass A {\n    #[Inject] private $s;\n    public function f(#[Env('TZ')] $tz) {}\n}\n",
    )], Lang::En);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let graph = if value.is_array() { &value[0] } else { &value };
    assert_eq!(graph["properties"][0]["attributes"][0]["name"], "Inject");
    assert_eq!(graph["methods"][0]["paramAttributes"][0]["param"], "$tz");
    assert_eq!(
        graph["methods"][0]["paramAttributes"][0]["attributes"][0]["args"][0]["value"],
        "'TZ'"
    );
    assert!(graph["methods"][0].get("attributes").is_none());
}

#[test]
fn a_php_file_without_attributes_has_no_attribute_text_or_keys() {
    let source = "<?php\nclass A {\n    private $s;\n    public function f($tz) {}\n}\n";
    let text = plain(&[php(source)]);
    assert!(!text.contains("#["), "{text}");
    let json = super::json::Json.format(&[php(source)], Lang::En);
    assert!(
        !json.contains("attributes") && !json.contains("paramAttributes"),
        "{json}"
    );
}

/// Nagy Rust modulnál a záró sor az `api` nézetet is említi; kicsinél és más nyelvnél nem.
#[test]
fn a_large_rust_module_mentions_the_api_view() {
    let rust = |file: &str, methods: u32, std_call: bool| {
        let mut b = FileGraphBuilder::new(file);
        b.container(container("struct", "Big", 1, 400));
        for n in 0..methods {
            b.method(method("Big", &format!("m{n}"), 3 + n * 4, None));
        }
        if std_call {
            let mut c = call("method_call", "items.map", "native_rust", 5, None);
            c.container = Some("Big".to_owned());
            c.caller = Some("m0".to_owned());
            b.call(c);
        }
        QueryResult::new(b.build(), None)
    };
    let text = plain(&[rust("src/big.rs", 30, false)]);
    assert!(
        text.ends_with("(--format api = public surface only)\n"),
        "{text}"
    );
    let hu = Outline.format(&[rust("src/big.rs", 30, false)], Lang::Hu);
    assert!(
        hu.ends_with("(--format api = csak a publikus felület)\n"),
        "{hu}"
    );
    // elmaradt std-hívásnál ugyanabban a sorban
    let text = plain(&[rust("src/big.rs", 30, true)]);
    assert!(text.contains("; --format api = public surface)"), "{text}");
    // kis modul / más nyelv: nincs említés
    assert!(!plain(&[rust("src/small.rs", 3, false)]).contains("--format api"));
    assert!(!plain(&[rust("src/big.php", 30, false)]).contains("--format api"));
}
