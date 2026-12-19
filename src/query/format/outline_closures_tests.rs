//! A closure-csomópontok az outline-ban és a JSON-ban: a metódus alatt, fájl-szinten, összevonva és kapcsolva.

use super::FormatterRegistry;
use crate::core::SourceFile;
use crate::i18n::Lang;
use crate::lang::LanguageRegistry;
use crate::query::QueryResult;

const FACTORY: &str = "<?php\nnamespace App\\Booking;\nclass BookingResources\n{\n    public function register(Resources $resources): void\n    {\n        $resources->factory(AppointmentService::class,\n            fn (AppointmentRepository $repository, ClockInterface $clock): AppointmentService => new AppointmentService($repository, $clock));\n    }\n}\n";

fn row(path: &str, text: &str) -> QueryResult {
    let language = LanguageRegistry::with_defaults();
    let php = language.for_path(std::path::Path::new(path)).unwrap();
    let graph = php
        .analyze(&SourceFile::new(path, text.as_bytes().to_vec(), None))
        .unwrap()
        .graph;
    QueryResult::new(graph, None)
}

fn render(name: &str, rows: &[QueryResult]) -> String {
    FormatterRegistry::with_defaults()
        .in_lang(Lang::En)
        .render_with(name, rows, None, Some("no-such-needle"))
        .unwrap()
}

#[test]
fn a_closure_is_listed_under_its_method_with_the_call_it_is_passed_to() {
    let out = render(
        "outline",
        &[row("app/Booking/BookingResources.php", FACTORY)],
    );
    let line = "    {closure@8} factory(AppointmentService::class) (AppointmentRepository $repository, ClockInterface $clock): AppointmentService  L8\n";
    assert!(out.contains(line), "{out}");
    // a hivatkozás-él nem külön hívás-sor, és a closure hívása (`new`) nem a metódus alatt áll
    assert!(!out.contains("register.{closure@8}"), "{out}");
}

#[test]
fn a_pest_file_lists_its_tests_at_file_level() {
    let src = "<?php\ntest('cancellation', function (AppointmentService $service): void {\n    ensure($service->cancel(42));\n});\nit('books', function () {\n    ensure(book());\n});\n";
    let out = render("outline", &[row("tests/Feature/CancelTest.php", src)]);
    assert!(
        out.contains(
            "\n  {closure@2} test('cancellation') (AppointmentService $service): void [test]  L2-4\n"
        ),
        "{out}"
    );
    assert!(
        out.contains("\n  {closure@5} it('books') () [test]  L5-7\n"),
        "{out}"
    );
}

#[test]
fn one_line_arrow_functions_collapse_to_a_count_and_the_list_is_capped() {
    let src = "<?php\nclass A {\n  function run($a) {\n    $x = array_map(fn ($i) => $i->id, $a);\n    $y = array_filter($a, fn ($i) => $i->ok);\n    $z = array_map(fn ($i) => $i * 2, $a);\n  }\n}\n";
    let out = render("outline", &[row("a.php", src)]);
    assert!(out.contains("\n    3 short closures\n"), "{out}");
    assert!(!out.contains("{closure@"), "{out}");
    let mut many = String::from("<?php\nclass B {\n  function run($a) {\n");
    for _ in 0..12 {
        many.push_str("    $f = function () {\n      return 1;\n    };\n");
    }
    many.push_str("  }\n}\n");
    let out = render("outline", &[row("b.php", &many)]);
    assert_eq!(out.matches("    {closure@").count(), 10, "{out}");
    assert!(out.contains("\n    +2 more\n"), "{out}");
}

#[test]
fn a_file_without_closures_prints_no_closure_lines() {
    let src = "<?php\nclass A {\n  function run($x) {\n    return strlen($x);\n  }\n}\n";
    let out = render("outline", &[row("a.php", src)]);
    assert!(!out.contains("closure"), "{out}");
}

#[test]
fn json_has_a_closures_array_and_keeps_them_out_of_methods() {
    let out = render("json", &[row("app/Booking/BookingResources.php", FACTORY)]);
    let value: serde_json::Value = serde_json::from_str(&out).unwrap();
    let graph = value.as_array().map_or(&value, |all| &all[0]);
    assert_eq!(graph["methods"].as_array().unwrap().len(), 1, "{out}");
    let closure = &graph["closures"][0];
    assert_eq!(closure["name"], "{closure@8}");
    assert_eq!(closure["enclosing"], "register");
    assert_eq!(closure["container"], "BookingResources");
    assert_eq!(closure["line"], 8);
    assert_eq!(closure["endLine"], 8);
    assert_eq!(closure["static"], false);
    assert_eq!(closure["arrow"], true);
    assert_eq!(closure["returnType"], "AppointmentService");
    assert_eq!(
        closure["params"],
        serde_json::json!(["AppointmentRepository $repository", "ClockInterface $clock"])
    );
    assert_eq!(
        closure["id"],
        "app/Booking/BookingResources.php#App\\Booking\\BookingResources::register.{closure@8}"
    );
    assert_eq!(closure["label"], "factory(AppointmentService::class)");
}
