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

/// A reláció-property fogadó késleltetett lánc-típusa: a típusos modell property-je (`.név`), a reláció elemén
/// (`foreach`, `*név`) át is; a típus nélküli változóé nincs.
#[test]
fn relation_property_receivers_get_a_deferred_chain() {
    let on = |body: &str, name: &str| -> Vec<String> {
        calls(body)
            .into_iter()
            .filter(|c| c.target == name)
            .map(|c| c.on.unwrap_or_default())
            .collect()
    };
    let looped = "class C { function f(Ord $order) {\n  foreach ($order->orderItems as $item) {\n    $item->product->isInStock(1);\n  }\n} }\n";
    assert_eq!(
        on(looped, "isInStock"),
        ["<expr>ret:App\\Models\\Order::*orderItems>.product"]
    );
    let direct = "class C { function f(Ord $order) {\n  $order->customer->ping();\n} }\n";
    assert_eq!(
        on(direct, "ping"),
        ["<expr>ret:App\\Models\\Order::.customer"]
    );
    // típus nélküli forrás: nincs lánc; a closure paramétere elfedi a reláción át típusos változót
    let untyped = "class C { function f($order) {\n  foreach ($order->orderItems as $item) {\n    $item->product->isInStock(1);\n  }\n} }\n";
    assert_eq!(on(untyped, "isInStock"), ["<expr>"]);
    let shadowed = "class C { function f(Ord $order, $all) {\n  foreach ($order->orderItems as $item) {\n    $all->each(function ($item) { $item->product->isInStock(1); });\n  }\n} }\n";
    assert_eq!(on(shadowed, "isInStock"), ["<expr>"]);
}

/// Másik objektum property-jén át hívott metódus (`$this->effects->mailer->send()`): a fogadó késleltetett lánc-típusa
/// `Effects::.mailer` (az index a property deklarált típusából oldja fel); a paraméteren át és a property-t tartó helyi
/// változón át is. A változó újra-értékadása a láncot eldobja.
#[test]
fn a_property_of_a_typed_object_gets_a_deferred_chain() {
    let on = |body: &str, name: &str| -> Vec<String> {
        calls(body)
            .into_iter()
            .filter(|c| c.target == name)
            .map(|c| c.on.unwrap_or_default())
            .collect()
    };
    let head = "class S {\n  public function __construct(private Ord $effects) {}\n";
    let two = format!("{head}  function f() {{ $this->effects->mailer->send('b'); }}\n}}\n");
    assert_eq!(on(&two, "send"), ["<expr>ret:App\\Models\\Order::.mailer"]);
    let param = "class S { function f(Ord $effects) { $effects->mailer->send('c'); } }\n";
    assert_eq!(on(param, "send"), ["<expr>ret:App\\Models\\Order::.mailer"]);
    let local = format!(
        "{head}  function f() {{\n    $m = $this->effects->mailer;\n    $m->send('d');\n  }}\n}}\n"
    );
    assert_eq!(
        on(&local, "send"),
        ["<expr>ret:App\\Models\\Order::.mailer"]
    );
    let reassigned = format!(
        "{head}  function f($x) {{\n    $m = $this->effects->mailer;\n    $m = $x;\n    $m->send('e');\n  }}\n}}\n"
    );
    assert_eq!(on(&reassigned, "send"), ["$m"]);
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

const PENDING: &str = "Illuminate\\Http\\Client\\PendingRequest";

#[test]
fn http_facade_builder_chains_resolve_to_the_pending_request() {
    let post = format!("{PENDING}::post");
    // egysoros és többsoros lánc, importtal, import nélkül (globális álnév) és `\Http`-vel
    let sources = [
        "use Illuminate\\Support\\Facades\\Http;\nclass C { function f($u) {\n  Http::timeout(10)->post($u);\n} }\n",
        "use Illuminate\\Support\\Facades\\Http;\nclass C { function f($u) {\n  Http::withHeaders(['a' => 'b'])\n    ->timeout(8)\n    ->post($u);\n} }\n",
        "class C { function f($u) {\n  Http::asForm()->timeout(15)->post($u);\n} }\n",
        "class C { function f($u) {\n  \\Http::acceptJson()->withToken('t')->post($u);\n} }\n",
    ];
    for src in sources {
        assert_eq!(resolved(src, "post"), vec![post.clone()], "{src}");
    }
    // a változóba tett építő is `PendingRequest`; a kérés-ige után a válasz metódusa nem az
    let var = "use Illuminate\\Support\\Facades\\Http;\nclass C { function f($u) {\n  $r = Http::timeout(5);\n  $r->get($u);\n  Http::get($u)->json();\n} }\n";
    assert_eq!(resolved(var, "get"), vec![format!("{PENDING}::get")]);
    assert_eq!(resolved(var, "json"), vec![unresolved()]);
}

#[test]
fn an_unresolved_chain_keeps_a_deferred_receiver_type() {
    let src =
        "use App\\Support\\X;\nclass C { function f() {\n  X::make('k')->id(1)->push();\n} }\n";
    let all = calls(src);
    let on = |name: &str| {
        all.iter()
            .find(|c| c.target == name)
            .and_then(|c| c.on.clone())
    };
    assert_eq!(on("id").as_deref(), Some("<expr>ret:App\\Support\\X::make"));
    assert_eq!(
        on("push").as_deref(),
        Some("<expr>ret:App\\Support\\X::make>id")
    );
    assert!(
        all.iter()
            .filter(|c| c.target == "push")
            .all(|c| c.on_expr())
    );
    // a fájlon belül feloldott fogadó nem késleltetett: `$this->a()->b()`
    let known = "class Q {\n  function a(): static { return $this; }\n  function b() {}\n  function f() { $this->a()->b(); }\n}\n";
    let all = calls(known);
    let b = all.iter().find(|c| c.target == "b").unwrap();
    assert_eq!(b.on.as_deref(), Some("<expr>"));
    assert!(b.chain_ref().is_none());
}

/// A bejelentkezett felhasználó (`Auth::user()`, `auth()->user()`, `$request->user()`) lánc-kezdet: `@auth::user`; a
/// jelölőben nincs `>` (a láncszem-elválasztó).
#[test]
fn the_logged_in_user_starts_a_deferred_chain() {
    let src = "use Illuminate\\Support\\Facades\\Auth;\nclass C { function f($request) {\n  Auth::user()->account->contacts()->with('o')->filter([]);\n  auth()->user()->posts()->latest();\n  $request->user()->tags();\n} }\n";
    let all = calls(src);
    let on = |name: &str| {
        all.iter()
            .find(|c| c.target == name)
            .and_then(|c| c.on.clone())
    };
    assert_eq!(
        on("contacts").as_deref(),
        Some("<expr>ret:@auth::user>.account")
    );
    assert_eq!(
        on("filter").as_deref(),
        Some("<expr>ret:@auth::user>.account>contacts>with")
    );
    assert_eq!(on("posts").as_deref(), Some("<expr>ret:@auth::user"));
    assert_eq!(on("latest").as_deref(), Some("<expr>ret:@auth::user>posts"));
    assert_eq!(on("tags").as_deref(), Some("<expr>ret:@auth::user"));
    assert!(!crate::model::AUTH_USER_ROOT.contains(['<', '>', '\\']));
}

/// `(new Book())->coverUrl()`, `(new Book)?->coverUrl()`, `new Book()->coverUrl()`: a fogadó típusa a példányosított osztály.
#[test]
fn a_method_called_on_a_new_expression_resolves_to_the_instantiated_class() {
    let body = "class C {\n  function a() {\n    (new Book())->coverUrl();\n    (new Book)?->coverUrl();\n    new Book()->coverUrl();\n    (new Book())->coverUrl()->next();\n  }\n}\n";
    assert_eq!(cover(body), vec![COVER.to_string(); 4]);
    assert_eq!(resolved(body, "next"), vec![unresolved()]);
}
