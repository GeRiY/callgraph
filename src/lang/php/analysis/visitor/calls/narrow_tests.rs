//! A típusszűkítés (`instanceof`, `assert`, korai kilépés, `@var`, egyező ágak) és a builder-closure paraméterek
//! tesztjei.

use crate::index::{ReturnTable, TypeHierarchy};
use crate::lang::php::PhpBackend;
use crate::model::FileGraph;

const HEAD: &str =
    "<?php\nnamespace App\\Http;\n\nuse App\\Models\\Book;\nuse App\\Models\\Order as Ord;\n\n";

const COVER: &str = "App\\Models\\Book::coverUrl";
const ORDER_COVER: &str = "App\\Models\\Order::coverUrl";

/// A `coverUrl` hívások feloldott céljai, sorrendben (feloldatlan: `-`).
fn cover(body: &str) -> Vec<String> {
    let src =
        format!("{HEAD}class C {{ function f($x, $c, $a, $items, Book $book) {{\n{body}\n}} }}\n");
    PhpBackend::with_defaults()
        .analyze_source("a.php", src.as_bytes())
        .graph
        .calls
        .into_iter()
        .filter(|c| c.target == "coverUrl")
        .map(|c| c.resolved.unwrap_or_else(|| "-".into()))
        .collect()
}

fn check(body: &str, expected: &[&str]) {
    assert_eq!(cover(body), expected, "{body}");
}

#[test]
fn instanceof_narrows_only_the_guarded_block() {
    check(
        "if ($x instanceof Book) { $x->coverUrl(); }\n$x->coverUrl();",
        &[COVER, "-"],
    );
    check("if ($c && $x instanceof Book) $x->coverUrl();", &[COVER]);
    check(
        "if ($c) {} elseif ($x instanceof Book) { $x->coverUrl(); }",
        &[COVER],
    );
    // a `@var`-os / korábbi típus a blokk után visszajön
    check(
        "$x = new Ord();\nif ($x instanceof Book) { $x->coverUrl(); }\n$x->coverUrl();",
        &[COVER, ORDER_COVER],
    );
}

#[test]
fn an_ambiguous_condition_does_not_narrow() {
    check("if ($c || $x instanceof Book) { $x->coverUrl(); }", &["-"]);
    check("if (!($x instanceof Book)) { $x->coverUrl(); }", &["-"]);
    check(
        "if ($x instanceof Book || $x instanceof Ord) { $x->coverUrl(); }",
        &["-"],
    );
}

#[test]
fn a_this_property_is_narrowed_too() {
    check(
        "if ($this->item instanceof Book) { $this->item->coverUrl(); }\n$this->item->coverUrl();",
        &[COVER, "-"],
    );
}

#[test]
fn an_early_exit_narrows_the_rest_of_the_block() {
    check(
        "if (!$x instanceof Book) { return; }\n$x->coverUrl();",
        &[COVER],
    );
    check(
        "if (!($x instanceof Book)) throw new \\Exception();\n$x->coverUrl();",
        &[COVER],
    );
    check(
        "foreach ($items as $i) { if (!$a instanceof Book) continue; $a->coverUrl(); }\n$a->coverUrl();",
        &[COVER, "-"],
    );
    // nem kilépő törzs vagy `else` ág: nincs szűkítés
    check(
        "if (!$x instanceof Book) { log(1); }\n$x->coverUrl();",
        &["-"],
    );
    check(
        "if (!$x instanceof Book) { return; } else { log(1); }\n$x->coverUrl();",
        &["-"],
    );
}

#[test]
fn assert_and_throw_unless_narrow() {
    check("assert($x instanceof Book);\n$x->coverUrl();", &[COVER]);
    check(
        "throw_unless($x instanceof Book, \\Exception::class);\n$x->coverUrl();",
        &[COVER],
    );
    check(
        "abort_unless($x instanceof Book, 404);\n$x->coverUrl();",
        &[COVER],
    );
    check("throw_if(!$x instanceof Book);\n$x->coverUrl();", &[COVER]);
}

#[test]
fn a_reassignment_ends_the_narrowing() {
    check(
        "if ($x instanceof Book) { $x = make(); $x->coverUrl(); }\n$x->coverUrl();",
        &["-", "-"],
    );
    check(
        "assert($x instanceof Book);\n$x = new Ord();\n$x->coverUrl();",
        &[ORDER_COVER],
    );
    check(
        "if ($x instanceof Book) { $x = new Book(); }\n$x->coverUrl();",
        &["-"],
    );
}

#[test]
fn narrowing_enters_a_closure_only_through_use_or_an_arrow() {
    check(
        "if ($x instanceof Book) {\n$g = function () use ($x) { $x->coverUrl(); };\n$h = function () { $x->coverUrl(); };\n$i = fn () => $x->coverUrl();\n}",
        &[COVER, "-", COVER],
    );
}

#[test]
fn agreeing_arms_give_the_type() {
    check(
        "$y = $c ? new Book() : Book::find(1);\n$y->coverUrl();",
        &[COVER],
    );
    check("$y = $book ?? null;\n$y->coverUrl();", &[COVER]);
    check(
        "$y = match ($c) { 1 => new Book(), 2 => $book, default => throw new \\Exception() };\n$y->coverUrl();",
        &[COVER],
    );
    check("$y = $c ? new Book() : new Ord();\n$y->coverUrl();", &["-"]);
    check("$y = $a ?? new Book();\n$y->coverUrl();", &["-"]);
    check(
        "$y = match ($c) { 1 => new Book(), default => other() };\n$y->coverUrl();",
        &["-"],
    );
}

#[test]
fn an_inline_var_docblock_types_the_variable_until_the_block_ends() {
    check("/** @var Book $x */\n$x->coverUrl();", &[COVER]);
    check(
        "if ($c) {\n/** @var Book $x */\n$x->coverUrl();\n}\n$x->coverUrl();",
        &[COVER, "-"],
    );
}

const USER: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\n\nclass User extends Model {\n  public function posts() { return $this->hasMany(Post::class); }\n  public function scopeWhereRole($query, $role) {}\n  public function scopeFilter($query) {\n    $query->when(1, function ($query, $role) { $query->whereRole($role); });\n  }\n}\n";
const POST: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\n\nclass Post extends Model {\n  public function author() { return $this->belongsTo(User::class); }\n  public function scopePublished($q) {}\n}\n";
const SONG: &str = "<?php\nnamespace App\\Models;\n\nuse Illuminate\\Database\\Eloquent\\Model;\nuse Illuminate\\Database\\Eloquent\\Attributes\\UseEloquentBuilder;\nuse App\\Builders\\SongBuilder;\n\n#[UseEloquentBuilder(SongBuilder::class)]\nclass Song extends Model {}\n";
const BUILDER: &str = "<?php\nnamespace App\\Builders;\n\nuse Illuminate\\Database\\Eloquent\\Builder;\n\nclass SongBuilder extends Builder {\n  public function accessible(): static {}\n}\n";

/// A `caller` fájl `name` hívásainak célja a lánc-feloldás után (`-`: feloldatlan).
fn linked_file(caller: &str, name: &str) -> Vec<String> {
    let graphs: Vec<(&str, FileGraph)> = [
        ("caller.php", caller),
        ("user.php", USER),
        ("post.php", POST),
        ("song.php", SONG),
        ("builder.php", BUILDER),
    ]
    .into_iter()
    .map(|(path, src)| {
        let analyzed = PhpBackend::with_defaults().analyze_source(path, src.as_bytes());
        (path, analyzed.graph)
    })
    .collect();
    let records: Vec<(&str, &FileGraph)> = graphs.iter().map(|(p, g)| (*p, g)).collect();
    let returns = ReturnTable::build(&records);
    let hierarchy = TypeHierarchy::from_graphs(records.iter().map(|(_, g)| *g));
    graphs[0]
        .1
        .calls
        .iter()
        .filter(|c| c.target == name)
        .map(|c| {
            c.resolved
                .clone()
                .or_else(|| returns.chain_target(&hierarchy, c))
                .unwrap_or_else(|| "-".to_string())
        })
        .collect()
}

fn linked(body: &str, name: &str) -> Vec<String> {
    let caller = format!(
        "<?php\nnamespace App\\Http;\n\nuse App\\Models\\User;\nuse App\\Models\\Post;\nuse App\\Models\\Song;\nuse Illuminate\\Database\\Eloquent\\Builder;\n\nclass C {{ function f() {{\n{body}\n}} }}\n"
    );
    linked_file(&caller, name)
}

const ROLE: &str = "App\\Models\\User::scopeWhereRole";
const PUBLISHED: &str = "App\\Models\\Post::scopePublished";

#[test]
fn a_builder_closure_parameter_resolves_scopes_of_the_model() {
    for body in [
        "User::query()->when(1, fn ($q) => $q->whereRole(1));",
        "User::where(function ($q) { $q->whereRole(1); });",
        "User::query()->where('a', 1)->orWhere(fn ($q) => $q->whereRole(1));",
        "$q = User::query(); $q->unless(1, fn ($w) => $w->whereRole(1));",
        "User::query()->when(1, fn (Builder $q) => $q->where('a', 1)->whereRole(1));",
    ] {
        assert_eq!(linked(body, "whereRole"), vec![ROLE], "{body}");
    }
}

#[test]
fn only_the_first_parameter_is_the_builder_and_other_hints_stay() {
    assert_eq!(
        linked(
            "User::query()->when(1, fn ($q, $v) => $v->whereRole(1));",
            "whereRole"
        ),
        vec!["-"]
    );
    assert_eq!(
        linked(
            "User::query()->where(fn (Post $q) => $q->whereRole(1));",
            "whereRole"
        ),
        vec!["App\\Models\\Post::whereRole"]
    );
    assert_eq!(
        linked(
            "User::query()->when(1, fn (Builder $q) => $q->orderBy('a'));",
            "orderBy"
        ),
        vec!["Illuminate\\Database\\Eloquent\\Builder::orderBy"]
    );
}

#[test]
fn a_relation_closure_gets_the_related_models_builder() {
    for body in [
        "User::whereHas('posts', fn ($q) => $q->published());",
        "User::query()->with(['posts' => fn ($q) => $q->published()]);",
        "User::query()->withCount(['posts as recent' => fn ($q) => $q->published()]);",
    ] {
        assert_eq!(linked(body, "published"), vec![PUBLISHED], "{body}");
    }
    assert_eq!(
        linked(
            "User::whereHas('posts.author', fn ($q) => $q->whereRole(1));",
            "whereRole"
        ),
        vec![ROLE]
    );
    assert_eq!(
        linked(
            "User::whereHas('nope', fn ($q) => $q->published());",
            "published"
        ),
        vec!["-"]
    );
    // a reláció-closure-ön belüli hívás nem a gyökér modell scope-ja
    assert_eq!(
        linked(
            "User::whereHas('posts', fn ($q) => $q->where('a', 1)->whereRole(1));",
            "whereRole"
        ),
        vec!["-"]
    );
}

#[test]
fn a_custom_builder_and_a_local_scope_body_resolve() {
    assert_eq!(
        linked(
            "Song::query()->where(fn ($q) => $q->accessible());",
            "accessible"
        ),
        vec!["App\\Builders\\SongBuilder::accessible"]
    );
    assert_eq!(linked_file(USER, "whereRole"), vec![ROLE]);
    // nem modell: a paraméter nem építő
    assert_eq!(
        linked(
            "$list = new \\App\\Support\\Basket(); $list->where(fn ($q) => $q->whereRole(1));",
            "whereRole"
        ),
        vec!["-"]
    );
}

#[test]
fn match_true_narrows_each_arm_result() {
    check(
        "match (true) { $x instanceof Book => $x->coverUrl(), $x instanceof Ord => $x->coverUrl(), default => $x->coverUrl() };",
        &[COVER, ORDER_COVER, "-"],
    );
    // a `,`-vel felsorolt feltételek csak egyező osztálynál szűkítenek
    check(
        "match (true) { $x instanceof Book, $x instanceof Ord => $x->coverUrl(), default => null };",
        &["-"],
    );
    check(
        "match (true) { $x instanceof Book && $c => $x->coverUrl(), default => null };\n$x->coverUrl();",
        &[COVER, "-"],
    );
    check(
        "match ($c) { $x instanceof Book => $x->coverUrl() };",
        &["-"],
    );
}
