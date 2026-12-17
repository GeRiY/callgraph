//! A preset `[api]` ágának tesztjei: REST-controller + `routes/api.php` + `bootstrap/app.php` + kliens-composable.

use std::cell::Cell;

use super::spec;
use super::tests::{COMPOSER, WEB, env, run};
use crate::generate::generator::Generator;
use crate::generate::php::PhpEmitter;
use crate::generate::testing::{FixedClock, MemFs};

const MODEL: &str = "<?php

namespace App\\Models;

use Illuminate\\Database\\Eloquent\\Model;

class Contact extends Model
{
    protected $fillable = ['name', 'email', 'phone'];
}
";

const BOOTSTRAP: &str = r#"<?php

use Illuminate\Foundation\Application;

return Application::configure(basePath: dirname(__DIR__))
    ->withRouting(
        web: __DIR__.'/../routes/web.php',
        // api: __DIR__.'/../routes/api.php',
        commands: __DIR__.'/../routes/console.php',
        health: '/up',
    )
    ->create();
"#;

const BOOTSTRAP_PLAIN: &str = r#"<?php

use Illuminate\Foundation\Application;

return Application::configure(basePath: dirname(__DIR__))
    ->withRouting(
        web: __DIR__.'/../routes/web.php',
        health: '/up',
    )
    ->create();
"#;

const EXPR: &str =
    "laravel:Contact[api]>index+show+create(name:str,email?:email,phone?:str)+edit+destroy";

fn project() -> MemFs {
    MemFs::with(&[
        ("composer.json", COMPOSER),
        ("routes/web.php", WEB),
        ("app/Models/Contact.php", MODEL),
        ("package.json", r#"{"dependencies":{"axios":"^1.0"}}"#),
        ("tsconfig.json", "{}"),
    ])
}

fn clock() -> FixedClock {
    FixedClock(Cell::new(super::tests::T0))
}

#[test]
fn typescript_axios_project_gets_both_sides() {
    let fs = project();
    let out = run(&fs, &clock(), EXPR, false).unwrap();
    assert!(out.contains("✓ client ↔ routes (5 calls)"), "{out}");
    assert!(out.contains("✓ payload ↔ rules (3 fields)"), "{out}");
    assert!(out.contains("no bootstrap/app.php"), "{out}");

    let routes = fs.get("routes/api.php").unwrap();
    assert!(routes.starts_with("<?php"), "{routes}");
    assert!(
        routes.contains("use Illuminate\\Support\\Facades\\Route;"),
        "{routes}"
    );
    assert!(
        routes.contains("use App\\Http\\Controllers\\Api\\ContactController;"),
        "{routes}"
    );
    for line in [
        "Route::get('/contacts', [ContactController::class, 'index'])->name('api.contacts.index');",
        "Route::post('/contacts', [ContactController::class, 'store'])->name('api.contacts.store');",
        "Route::get('/contacts/{contact}', [ContactController::class, 'show'])->name('api.contacts.show');",
        "Route::put('/contacts/{contact}', [ContactController::class, 'update'])->name('api.contacts.update');",
        "Route::delete('/contacts/{contact}', [ContactController::class, 'destroy'])->name('api.contacts.destroy');",
    ] {
        assert!(routes.contains(line), "{line}\n{routes}");
    }
    assert!(!routes.contains("apiResource"));
    assert_eq!(fs.get("routes/web.php").unwrap(), WEB);

    let controller = fs
        .get("app/Http/Controllers/Api/ContactController.php")
        .unwrap();
    assert!(
        controller.contains("namespace App\\Http\\Controllers\\Api;"),
        "{controller}"
    );
    assert!(
        controller.contains("use App\\Http\\Controllers\\Controller;"),
        "{controller}"
    );
    assert!(
        controller.contains("use Illuminate\\Http\\JsonResponse;"),
        "{controller}"
    );
    assert!(
        controller.contains("response()->json(Contact::query()->latest()->paginate(15))"),
        "{controller}"
    );
    assert!(
        controller.contains("response()->json($contact, 201)"),
        "{controller}"
    );
    assert!(
        controller.contains("response()->noContent()"),
        "{controller}"
    );
    assert!(!controller.contains("Inertia"), "{controller}");
    assert!(
        fs.get("app/Http/Requests/StoreContactRequest.php")
            .is_some()
    );
    assert!(
        fs.get("app/Http/Requests/UpdateContactRequest.php")
            .is_some()
    );

    let client = fs.get("resources/js/composables/useContacts.ts").unwrap();
    assert!(client.contains("import axios from 'axios'"), "{client}");
    assert!(client.contains("export interface Contact"), "{client}");
    assert!(client.contains("export interface ContactInput"), "{client}");
    assert!(client.contains("phone?: string"), "{client}");
    assert!(client.contains("export function useContacts()"), "{client}");
    assert!(
        client.contains("request('GET', '/api/contacts')"),
        "{client}"
    );
    assert!(
        client.contains("request('PUT', `/api/contacts/${id}`, payload)"),
        "{client}"
    );
    assert!(
        client.contains("request('DELETE', `/api/contacts/${id}`)"),
        "{client}"
    );
    assert!(!client.contains("fetch("), "{client}");
}

#[test]
fn javascript_fetch_project_uses_fetch_and_jsdoc() {
    let fs = MemFs::with(&[
        ("composer.json", COMPOSER),
        ("routes/web.php", WEB),
        ("app/Models/Contact.php", MODEL),
        ("package.json", r#"{"dependencies":{}}"#),
    ]);
    let out = run(&fs, &clock(), EXPR, false).unwrap();
    assert!(out.contains("✓ client ↔ routes (5 calls)"), "{out}");
    let client = fs.get("resources/js/composables/useContacts.js").unwrap();
    assert!(fs.get("resources/js/composables/useContacts.ts").is_none());
    assert!(client.contains("fetch(url"), "{client}");
    assert!(
        client.contains("'X-Requested-With': 'XMLHttpRequest'"),
        "{client}"
    );
    assert!(client.contains("@typedef"), "{client}");
    assert!(!client.contains("axios"), "{client}");
    assert!(!client.contains("interface"), "{client}");
}

#[test]
fn client_none_writes_the_server_side_only() {
    let fs = project();
    let out = run(
        &fs,
        &clock(),
        &EXPR.replace("[api]", "[api,client=none]"),
        false,
    )
    .unwrap();
    assert!(fs.get("routes/api.php").is_some());
    assert!(
        fs.get("app/Http/Controllers/Api/ContactController.php")
            .is_some()
    );
    assert!(!out.contains("client ↔ routes"), "{out}");
    assert!(!out.contains("composables"), "{out}");
}

#[test]
fn client_flag_overrides_the_project_style() {
    let fs = project();
    run(
        &fs,
        &clock(),
        &EXPR.replace("[api]", "[api,client=js]"),
        false,
    )
    .unwrap();
    assert!(fs.get("resources/js/composables/useContacts.js").is_some());
}

#[test]
fn prefix_goes_into_uris_and_names() {
    let fs = project();
    let out = run(
        &fs,
        &clock(),
        &EXPR.replace("[api]", "[api,prefix=v1]"),
        false,
    )
    .unwrap();
    assert!(out.contains("✓ client ↔ routes (5 calls)"), "{out}");
    let routes = fs.get("routes/api.php").unwrap();
    assert!(
        routes.contains("Route::get('/v1/contacts', [ContactController::class, 'index'])->name('api.v1.contacts.index');"),
        "{routes}"
    );
    let client = fs.get("resources/js/composables/useContacts.ts").unwrap();
    assert!(client.contains("'/api/v1/contacts'"), "{client}");
    assert!(client.contains("`/api/v1/contacts/${id}`"), "{client}");
}

#[test]
fn a_conflicting_existing_route_is_skipped_and_reported() {
    let fs = project();
    let api = "<?php\n\nuse Illuminate\\Support\\Facades\\Route;\n\nRoute::get('/contacts', fn () => 1)->name('api.contacts.index');\n";
    fs.put("routes/api.php", api);
    let out = run(&fs, &clock(), EXPR, false).unwrap();
    assert!(
        out.contains("skipped existing route(s): api.contacts.index"),
        "{out}"
    );
    let routes = fs.get("routes/api.php").unwrap();
    assert!(routes.contains("fn () => 1"), "{routes}");
    assert!(
        !routes.contains("[ContactController::class, 'index']"),
        "{routes}"
    );
    assert!(routes.contains("->name('api.contacts.store')"), "{routes}");
    // a meglévő route feloldja a kliens hívását
    assert!(out.contains("✓ client ↔ routes (5 calls)"), "{out}");
}

#[test]
fn a_commented_api_entry_in_bootstrap_is_uncommented() {
    let fs = project();
    fs.put("bootstrap/app.php", BOOTSTRAP);
    let out = run(&fs, &clock(), EXPR, false).unwrap();
    assert!(out.contains("bootstrap/app.php"), "{out}");
    let boot = fs.get("bootstrap/app.php").unwrap();
    assert!(
        boot.contains("\n        api: __DIR__.'/../routes/api.php',\n"),
        "{boot}"
    );
    assert!(!boot.contains("// api:"), "{boot}");
    assert_eq!(boot.matches("api:").count(), 1, "{boot}");
}

#[test]
fn a_missing_api_entry_in_bootstrap_is_added_after_web() {
    let fs = project();
    fs.put("bootstrap/app.php", BOOTSTRAP_PLAIN);
    run(&fs, &clock(), EXPR, false).unwrap();
    let boot = fs.get("bootstrap/app.php").unwrap();
    assert!(
        boot.contains(
            "web: __DIR__.'/../routes/web.php',\n        api: __DIR__.'/../routes/api.php',\n"
        ),
        "{boot}"
    );
}

#[test]
fn one_undo_reverts_the_whole_api_group() {
    let fs = project();
    fs.put("bootstrap/app.php", BOOTSTRAP);
    let clock = clock();
    run(&fs, &clock, EXPR, false).unwrap();
    assert!(fs.get("routes/api.php").is_some());
    let out = Generator::new(env(&fs, &clock), PhpEmitter)
        .undo(None)
        .unwrap();
    let text = out.lines.join("\n");
    assert!(text.contains("restored bootstrap/app.php"), "{text}");
    assert_eq!(fs.get("bootstrap/app.php").unwrap(), BOOTSTRAP);
    for gone in [
        "routes/api.php",
        "app/Http/Controllers/Api/ContactController.php",
        "app/Http/Requests/StoreContactRequest.php",
        "resources/js/composables/useContacts.ts",
    ] {
        assert!(fs.get(gone).is_none(), "{gone}");
    }
}

#[test]
fn dry_prints_every_file_with_a_header() {
    let fs = project();
    let out = run(&fs, &clock(), EXPR, true).unwrap();
    for header in [
        "== app/Http/Controllers/Api/ContactController.php",
        "== routes/api.php",
        "== resources/js/composables/useContacts.ts",
    ] {
        assert!(out.lines().any(|l| l == header), "{header}\n{out}");
    }
    assert!(fs.get("routes/api.php").is_none());
    assert!(fs.get("resources/js/composables/useContacts.ts").is_none());
}

#[test]
fn api_options_are_validated() {
    let s = spec::parse("laravel:Contact[api]>index+create(name:str)+edit+destroy").unwrap();
    assert!(s.options.api);
    assert_eq!(
        s.ops(),
        vec![
            spec::Op::Index,
            spec::Op::Store,
            spec::Op::Update,
            spec::Op::Destroy
        ]
    );
    for expr in [
        "laravel:Contact[api,auth]>index",
        "laravel:Contact[client=ts]>index",
        "laravel:Contact[api,client=rust]>index",
    ] {
        assert!(spec::parse(expr).is_err(), "{expr}");
    }
}
