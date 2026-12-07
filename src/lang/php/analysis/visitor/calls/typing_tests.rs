//! A típus-kikövetkeztetés tesztjei: closure / nyíl-függvény / függvény paraméterek, property `@var`, `static` / `self` /
//! `$this` visszatérés.

use crate::lang::php::PhpBackend;
use crate::model::Call;

const HEAD: &str =
    "<?php\nnamespace App\\Http;\n\nuse App\\Models\\Book;\nuse App\\Models\\Order as Ord;\n\n";

fn calls(body: &str) -> Vec<Call> {
    let src = format!("{HEAD}{body}");
    PhpBackend::with_defaults()
        .analyze_source("a.php", src.as_bytes())
        .graph
        .calls
}

/// Az adott nevű hívások feloldott céljai, sorrendben (feloldatlan: `-`).
fn resolved(body: &str, name: &str) -> Vec<String> {
    calls(body)
        .into_iter()
        .filter(|c| c.target == name)
        .map(|c| c.resolved.unwrap_or_else(|| "-".into()))
        .collect()
}

const COVER: &str = "App\\Models\\Book::coverUrl";

fn cover(body: &str) -> Vec<String> {
    resolved(body, "coverUrl")
}

fn unresolved() -> String {
    "-".to_string()
}

#[test]
fn closure_and_arrow_parameters_are_typed() {
    let arrow =
        "class C { function f($books) {\n  $books->each(fn (Book $o) => $o->coverUrl());\n} }\n";
    assert_eq!(cover(arrow), vec![COVER.to_string()]);
    let closure = "class C { function f($books) {\n  $books->each(function (Book $o) { $o->coverUrl(); });\n} }\n";
    assert_eq!(cover(closure), vec![COVER.to_string()]);
    // típus nélküli paraméter: nincs feloldás
    let untyped = "class C { function f($books) {\n  $books->each(function ($o) { $o->coverUrl(); });\n  $books->each(fn ($o) => $o->coverUrl());\n} }\n";
    assert_eq!(cover(untyped), vec![unresolved(), unresolved()]);
}

#[test]
fn closure_parameters_shadow_and_restore_outer_types() {
    // a külső `$o` (Order) a closure után visszajön, a closure-ban a saját paraméter (Book) érvényes
    let src = "class C { function f(Ord $o) {\n  $g = fn (Book $o) => $o->coverUrl();\n  $o->coverUrl();\n} }\n";
    assert_eq!(
        cover(src),
        vec![
            COVER.to_string(),
            "App\\Models\\Order::coverUrl".to_string()
        ]
    );
    // a típus nélküli closure-paraméter elfedi a külső típust, utána a külső visszajön
    let shadow = "class C { function f(Book $o) {\n  $g = function ($o) { $o->coverUrl(); };\n  $o->coverUrl();\n} }\n";
    assert_eq!(cover(shadow), vec![unresolved(), COVER.to_string()]);
}

#[test]
fn top_level_function_parameters_are_typed() {
    let native = "function show(Book $b) { $b->coverUrl(); }\n";
    assert_eq!(cover(native), vec![COVER.to_string()]);
    let doc = "/** @param Book $b */\nfunction show($b) { $b->coverUrl(); }\n";
    assert_eq!(cover(doc), vec![COVER.to_string()]);
    // a függvény paramétere nem szivárog a felső szintre
    let leak = "function show(Book $b) { return 1; }\n$b->coverUrl();\n";
    assert_eq!(cover(leak), vec![unresolved()]);
}

#[test]
fn property_var_docblock_types_the_property_and_its_elements() {
    let src = "class Shelf {\n  /** @var Book */\n  private $one;\n  /** @var Book[] */\n  private $items;\n  function f() {\n    $this->one->coverUrl();\n    foreach ($this->items as $i) { $i->coverUrl(); }\n  }\n}\n";
    assert_eq!(cover(src), vec![COVER.to_string(), COVER.to_string()]);
    for ty in [
        "Book[]",
        "array<Book>",
        "list<Book>",
        "Collection<Book>",
        "Collection<int, Book>",
    ] {
        let src = format!(
            "class Shelf {{\n  /** @var {ty} */\n  protected $items;\n  function f() {{ foreach ($this->items as $i) {{ $i->coverUrl(); }} }}\n}}\n"
        );
        assert_eq!(cover(&src), vec![COVER.to_string()], "{ty}");
    }
    // natív hint mellett a `@var` nem írja felül; a skalár `@var` nem ad típust
    let native = "class Shelf {\n  /** @var Ord */\n  private Book $one;\n  /** @var string */\n  private $name;\n  function f() { $this->one->coverUrl(); $this->name->coverUrl(); }\n}\n";
    assert_eq!(cover(native), vec![COVER.to_string(), unresolved()]);
    // natív `array` hint + `@var Book[]`: az elemtípus megvan
    let hinted = "class Shelf {\n  /** @var Book[] */\n  private array $items = [];\n  function f() { foreach ($this->items as $i) { $i->coverUrl(); } }\n}\n";
    assert_eq!(cover(hinted), vec![COVER.to_string()]);
    // a property nem szivárog a következő osztályra
    let leak = "class A {\n  /** @var Book[] */\n  private $items;\n}\nclass B { function f() { foreach ($this->items as $i) { $i->coverUrl(); } } }\n";
    assert_eq!(cover(leak), vec![unresolved()]);
}

#[test]
fn self_static_and_this_returns_map_to_the_class() {
    let src = "class Q {\n  function scoped(): static { return $this; }\n  function m() {}\n  function f() { $q = $this->scoped(); $q->m(); }\n}\n";
    assert_eq!(resolved(src, "m"), vec!["App\\Http\\Q::m".to_string()]);
    // `self`, `?self`, `@return $this`, `@return static`
    for decl in [
        "function scoped(): self { return $this; }",
        "function scoped(): ?self { return $this; }",
        "/** @return $this */\n  function scoped() { return $this; }",
        "/** @return static */\n  function scoped() { return $this; }",
    ] {
        let src = format!(
            "class Q {{\n  {decl}\n  function m() {{}}\n  function f() {{ $this->scoped()->m(); }}\n}}\n"
        );
        assert_eq!(
            resolved(&src, "m"),
            vec!["App\\Http\\Q::m".to_string()],
            "{decl}"
        );
    }
    // fluent lánc
    let chain = "class Q {\n  function a(): static { return $this; }\n  function b() {}\n  function f() { $this->a()->a()->b(); }\n}\n";
    assert_eq!(resolved(chain, "b"), vec!["App\\Http\\Q::b".to_string()]);
}

#[test]
fn untyped_method_returning_only_this_counts_as_self() {
    let only = "class Q {\n  function where() { if (rand()) { return $this; } return $this; }\n  function m() {}\n  function f() { $this->where()->m(); }\n}\n";
    assert_eq!(resolved(only, "m"), vec!["App\\Http\\Q::m".to_string()]);
    // más visszatérési érték, vagy beágyazott closure `return $this`-e: nem önmaga
    let mixed = "class Q {\n  function where() { if (rand()) { return null; } return $this; }\n  function m() {}\n  function f() { $this->where()->m(); }\n}\n";
    assert_eq!(resolved(mixed, "m"), vec![unresolved()]);
    let nested = "class Q {\n  function where() { $f = function () { return $this; }; return 1; }\n  function m() {}\n  function f() { $this->where()->m(); }\n}\n";
    assert_eq!(resolved(nested, "m"), vec![unresolved()]);
    // nincs `return`: nem önmaga
    let none = "class Q {\n  function where() { echo 1; }\n  function m() {}\n  function f() { $this->where()->m(); }\n}\n";
    assert_eq!(resolved(none, "m"), vec![unresolved()]);
}
