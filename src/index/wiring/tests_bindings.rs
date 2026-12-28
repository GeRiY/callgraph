//! A szolgáltató-bekötések tesztjei: a `$bindings` / `$singletons` tömb, a `bind` / `singleton` / `scoped` /
//! `instance` hívás, a closure-forma, a felülírás, a regisztrált szolgáltató szűrése és a kétértelmű bekötés.

use super::*;
use crate::model::{Call, ClosureMeta, Container, ControlFlow, FileGraphBuilder, Method, Property};

const GATEWAY: &str = "App\\Contracts\\Gateway";
const STRIPE: &str = "App\\Gateways\\StripeGateway";
const PAYPAL: &str = "App\\Gateways\\PaypalGateway";
const CACHE: &str = "App\\Contracts\\Cache";
const REDIS: &str = "App\\Cache\\RedisCache";
const APP: &str = "app/Providers/AppServiceProvider.php";
const PAY: &str = "app/Providers/PaymentServiceProvider.php";
/// A 13. sor bind-hívása: a gráf-tények adják az osztályokat, a szöveg a hívás sor-tartományát.
const BIND_LINE: &str = "        $this->app->bind(Gateway::class, StripeGateway::class);";

fn method(container: &str, name: &str, line: u32, kind: Option<&str>) -> Method {
    Method {
        container: Some(container.to_owned()),
        name: name.to_owned(),
        line,
        end_line: None,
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

/// Egy szolgáltató-fájl: a `class` a `ServiceProvider`-ből származik, `register` metódussal a 12. sorban.
fn provider(class: &str) -> FileGraph {
    let mut graph = FileGraphBuilder::new(&format!("app/Providers/{class}.php")).build();
    graph.namespace = Some("App\\Providers".to_owned());
    graph.containers.push(Container {
        kind: "class".to_owned(),
        name: class.to_owned(),
        line: 3,
        end_line: 40,
        is_abstract: None,
        is_final: None,
        extends: Some(vec!["Illuminate\\Support\\ServiceProvider".to_owned()]),
        implements: None,
        traits: None,
        doc: None,
    });
    graph.methods.push(method(class, "register", 12, None));
    graph
}

fn property(class: &str, name: &str, line: u32) -> Property {
    Property {
        container: Some(class.to_owned()),
        name: name.to_owned(),
        line,
        type_hint: None,
        visibility: "public".to_owned(),
        is_static: false,
        readonly: false,
        doc: None,
        default: None,
        js: false,
    }
}

fn class_ref(fqn: &str, class: &str, caller: &str, line: u32) -> Call {
    Call::new(
        "class_ref",
        fqn.rsplit('\\').next().unwrap_or(fqn),
        "static_call",
    )
    .resolved(Some(fqn.to_owned()))
    .at(line)
    .within(Some(class.to_owned()), Some(caller.to_owned()))
}

/// `$this->app->NAME(…)` a `register` metódusban.
fn binder(name: &str, class: &str, line: u32) -> Call {
    Call::new("method_call", name, "external_call")
        .on(Some("this->app".to_owned()))
        .at(line)
        .within(Some(class.to_owned()), Some("register".to_owned()))
}

/// Egy `bind(A, B)` a `class` szolgáltatóban a `line` sorban (két osztály-hivatkozás).
fn bind_pair(graph: &mut FileGraph, class: &str, line: u32, pair: (&str, &str)) {
    graph.calls.push(binder("bind", class, line));
    graph.calls.push(class_ref(pair.0, class, "register", line));
    graph.calls.push(class_ref(pair.1, class, "register", line));
}

/// Egy closure-csomópont a `register` metódusban (`register.{closure@LINE}`), és a neve.
fn closure(graph: &mut FileGraph, class: &str, line: u32) -> String {
    let name = format!("register.{{closure@{line}}}");
    graph
        .methods
        .push(method(class, &name, line, Some("closure")));
    graph.closures.push(ClosureMeta {
        container: Some(class.to_owned()),
        name: name.clone(),
        enclosing: "register".to_owned(),
        column: 1,
        arrow: true,
        uses: Vec::new(),
        label: None,
        role: None,
    });
    name
}

fn closure_call(
    kind: &str,
    target: &str,
    resolved: Option<&str>,
    class: &str,
    caller: &str,
) -> Call {
    let call = Call::new(kind, target, "external_call")
        .at(13)
        .within(Some(class.to_owned()), Some(caller.to_owned()));
    match resolved {
        Some(resolved) => call.resolved(Some(resolved.to_owned())),
        None => call,
    }
}

fn wiring(files: &[(&str, &FileGraph)], text: &str) -> PhpWiring {
    PhpWiring::of_bindings(files, &|_| Some(text.to_owned()))
}

/// Az absztrakció szűkítő bekötésének konkrét osztálya.
fn concrete(wiring: &PhpWiring, abstract_key: &str) -> Option<String> {
    wiring
        .bound(&normalize(abstract_key))
        .and_then(|(_, binding)| binding.concrete_key.clone())
}

/// A fájl forrása: a megadott sorok, a többi üres.
fn source(lines: &[(u32, &str)]) -> String {
    let last = lines.iter().map(|(line, _)| *line).max().unwrap_or(0);
    (1..=last)
        .map(|n| {
            lines
                .iter()
                .find(|(line, _)| *line == n)
                .map_or("", |(_, text)| *text)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_bindings_and_singletons_arrays_pair_the_class_refs() {
    let mut app = provider("AppServiceProvider");
    app.properties
        .push(property("AppServiceProvider", "bindings", 5));
    app.properties
        .push(property("AppServiceProvider", "singletons", 9));
    for (line, fqn) in [(6, GATEWAY), (6, STRIPE), (10, CACHE), (10, REDIS)] {
        app.calls
            .push(class_ref(fqn, "AppServiceProvider", "__top__", line));
    }
    let wiring = wiring(&[(APP, &app)], "");
    let list = wiring.bindings();
    assert_eq!(list.len(), 2);
    assert_eq!(
        (
            list[0].abstract_key.as_str(),
            list[0].concrete_key.as_deref()
        ),
        (GATEWAY, Some(STRIPE))
    );
    assert_eq!(
        (list[0].kind, list[0].site.1, list[0].dynamic),
        (BindKind::Bind, 6, false)
    );
    assert_eq!((list[1].kind, list[1].site.1), (BindKind::Singleton, 10));
    assert_eq!(list[0].context, None);
    assert_eq!(concrete(&wiring, CACHE).as_deref(), Some(REDIS));
}

#[test]
fn bind_singleton_and_scoped_take_two_class_literals() {
    let mut app = provider("AppServiceProvider");
    app.calls.push(binder("bind", "AppServiceProvider", 13));
    app.calls
        .push(binder("singleton", "AppServiceProvider", 14));
    app.calls.push(binder("scopedIf", "AppServiceProvider", 15));
    // a sztring-kulcsú bekötés nem osztály-absztrakció
    app.calls.push(binder("bind", "AppServiceProvider", 16));
    for (line, fqn) in [
        (13, GATEWAY),
        (13, STRIPE),
        (14, CACHE),
        (14, REDIS),
        (15, "App\\Contracts\\Mailer"),
        (15, "App\\Mail\\Smtp"),
        (16, "App\\Mail\\Smtp"),
    ] {
        app.calls
            .push(class_ref(fqn, "AppServiceProvider", "register", line));
    }
    let text = source(&[
        (
            13,
            "$this->app->bind(Gateway::class, StripeGateway::class);",
        ),
        (
            14,
            "$this->app->singleton(Cache::class, RedisCache::class);",
        ),
        (15, "$this->app->scopedIf(Mailer::class, Smtp::class);"),
        (16, "$this->app->bind('mailer', Smtp::class);"),
    ]);
    let wiring = wiring(&[(APP, &app)], &text);
    let kinds: Vec<(BindKind, u32)> = wiring
        .bindings()
        .iter()
        .map(|b| (b.kind, b.site.1))
        .collect();
    assert_eq!(
        kinds,
        [
            (BindKind::Bind, 13),
            (BindKind::Singleton, 14),
            (BindKind::Scoped, 15)
        ]
    );
    assert_eq!(
        concrete(&wiring, "App\\Contracts\\Mailer").as_deref(),
        Some("App\\Mail\\Smtp")
    );
}

#[test]
fn a_multi_line_call_spans_to_its_closing_parenthesis() {
    let mut app = provider("AppServiceProvider");
    app.calls.push(binder("bind", "AppServiceProvider", 13));
    app.calls
        .push(class_ref(GATEWAY, "AppServiceProvider", "register", 14));
    app.calls
        .push(class_ref(STRIPE, "AppServiceProvider", "register", 15));
    let text = source(&[
        (13, "        $this->app->bind("),
        (14, "            Gateway::class,"),
        (15, "            StripeGateway::class,"),
        (16, "        );"),
    ]);
    let wiring = wiring(&[(APP, &app)], &text);
    assert_eq!(wiring.bindings().len(), 1);
    assert_eq!(wiring.bindings()[0].site.1, 13);
    assert_eq!(concrete(&wiring, GATEWAY).as_deref(), Some(STRIPE));
}

#[test]
fn a_closure_with_one_new_binds_that_class() {
    let mut app = provider("AppServiceProvider");
    app.calls.push(binder("bind", "AppServiceProvider", 13));
    app.calls
        .push(class_ref(GATEWAY, "AppServiceProvider", "register", 13));
    let node = closure(&mut app, "AppServiceProvider", 13);
    app.calls.push(closure_call(
        "new",
        "StripeGateway",
        Some(STRIPE),
        "AppServiceProvider",
        &node,
    ));
    // a konténer-feloldás a konstruktor argumentumában nem módosítja az eredményt
    app.calls.push(closure_call(
        "method_call",
        "make",
        None,
        "AppServiceProvider",
        &node,
    ));
    app.calls.push(class_ref(
        "App\\Http\\Client",
        "AppServiceProvider",
        &node,
        13,
    ));
    let wiring = wiring(&[(APP, &app)], BIND_LINE);
    let binding = &wiring.bindings()[0];
    assert_eq!(binding.concrete_key.as_deref(), Some(STRIPE));
    assert!(!binding.dynamic);
    assert_eq!(concrete(&wiring, GATEWAY).as_deref(), Some(STRIPE));
}

#[test]
fn a_closure_that_makes_the_class_binds_it_but_a_driver_call_is_dynamic() {
    let mut app = provider("AppServiceProvider");
    app.calls.push(binder("bind", "AppServiceProvider", 13));
    app.calls
        .push(class_ref(GATEWAY, "AppServiceProvider", "register", 13));
    let node = closure(&mut app, "AppServiceProvider", 13);
    // `fn ($app) => $app->make(StripeGateway::class)`
    app.calls.push(closure_call(
        "method_call",
        "make",
        None,
        "AppServiceProvider",
        &node,
    ));
    app.calls
        .push(class_ref(STRIPE, "AppServiceProvider", &node, 13));
    let made = wiring(&[(APP, &app)], BIND_LINE);
    assert_eq!(concrete(&made, GATEWAY).as_deref(), Some(STRIPE));

    // `fn ($app) => $app->make(Manager::class)->driver('card')`
    app.calls.push(closure_call(
        "method_call",
        "driver",
        None,
        "AppServiceProvider",
        &node,
    ));
    let driven = wiring(&[(APP, &app)], BIND_LINE);
    let binding = &driven.bindings()[0];
    assert!(binding.dynamic);
    assert_eq!(binding.concrete_key, None);
    assert_eq!(concrete(&driven, GATEWAY), None);
}

#[test]
fn a_conditional_closure_and_instance_are_dynamic() {
    let mut app = provider("AppServiceProvider");
    app.calls.push(binder("bind", "AppServiceProvider", 13));
    app.calls
        .push(class_ref(GATEWAY, "AppServiceProvider", "register", 13));
    let node = closure(&mut app, "AppServiceProvider", 13);
    app.calls.push(closure_call(
        "new",
        "StripeGateway",
        Some(STRIPE),
        "AppServiceProvider",
        &node,
    ));
    app.control_flow.push(ControlFlow {
        container: Some("AppServiceProvider".to_owned()),
        caller: Some(node),
        kind: "if".to_owned(),
        line: 13,
        cond: None,
        branches: Vec::new(),
    });
    // `$this->app->instance(Cache::class, $cache)`
    app.calls.push(binder("instance", "AppServiceProvider", 14));
    app.calls
        .push(class_ref(CACHE, "AppServiceProvider", "register", 14));
    let wiring = wiring(&[(APP, &app)], BIND_LINE);
    let dynamic: Vec<(&str, BindKind)> = wiring
        .bindings()
        .iter()
        .filter(|b| b.dynamic)
        .map(|b| (b.abstract_key.as_str(), b.kind))
        .collect();
    assert_eq!(
        dynamic,
        [(GATEWAY, BindKind::Bind), (CACHE, BindKind::Instance)]
    );
    assert_eq!(concrete(&wiring, GATEWAY), None);
    assert_eq!(concrete(&wiring, CACHE), None);
}

#[test]
fn a_later_binding_overrides_an_earlier_one() {
    let mut app = provider("AppServiceProvider");
    bind_pair(&mut app, "AppServiceProvider", 13, (GATEWAY, STRIPE));
    bind_pair(&mut app, "AppServiceProvider", 14, (GATEWAY, PAYPAL));
    let text = source(&[
        (
            13,
            "$this->app->bind(Gateway::class, StripeGateway::class);",
        ),
        (
            14,
            "$this->app->bind(Gateway::class, PaypalGateway::class);",
        ),
    ]);
    let wiring = wiring(&[(APP, &app)], &text);
    assert_eq!(wiring.bindings().len(), 2);
    assert_eq!(concrete(&wiring, GATEWAY).as_deref(), Some(PAYPAL));
    // a bekötés helye a felülíró sor
    assert_eq!(
        wiring.bound(&normalize(GATEWAY)).map(|(_, b)| b.site.1),
        Some(14)
    );
}

#[test]
fn only_registered_providers_count_when_the_list_is_visible() {
    let mut app = provider("AppServiceProvider");
    bind_pair(&mut app, "AppServiceProvider", 13, (GATEWAY, STRIPE));
    let mut pay = provider("PaymentServiceProvider");
    bind_pair(&mut pay, "PaymentServiceProvider", 13, (CACHE, REDIS));
    let mut config = FileGraphBuilder::new("config/app.php").build();
    config.calls.push(
        Call::new("class_ref", "AppServiceProvider", "static_call")
            .resolved(Some("App\\Providers\\AppServiceProvider".to_owned()))
            .at(5)
            .within(None, Some("__top__".to_owned())),
    );
    let files = [(APP, &app), (PAY, &pay), ("config/app.php", &config)];
    let listed = wiring(&files, BIND_LINE);
    assert_eq!(listed.bindings().len(), 1);
    assert_eq!(concrete(&listed, GATEWAY).as_deref(), Some(STRIPE));
    assert_eq!(concrete(&listed, CACHE), None);
    // lista nélkül (nincs `config/app.php` / `bootstrap/providers.php`) minden szolgáltató számít
    let open = wiring(&[(APP, &app), (PAY, &pay)], BIND_LINE);
    assert_eq!(open.bindings().len(), 2);
    assert_eq!(concrete(&open, CACHE).as_deref(), Some(REDIS));
}

#[test]
fn two_providers_with_different_concretes_are_ambiguous() {
    let mut app = provider("AppServiceProvider");
    bind_pair(&mut app, "AppServiceProvider", 13, (GATEWAY, STRIPE));
    let mut pay = provider("PaymentServiceProvider");
    bind_pair(&mut pay, "PaymentServiceProvider", 13, (GATEWAY, PAYPAL));
    let ambiguous = wiring(&[(APP, &app), (PAY, &pay)], BIND_LINE);
    assert_eq!(ambiguous.bindings().len(), 2);
    assert_eq!(concrete(&ambiguous, GATEWAY), None);
    // ugyanarra a konkrét osztályra kötve egyértelmű
    let mut same = provider("PaymentServiceProvider");
    bind_pair(&mut same, "PaymentServiceProvider", 13, (GATEWAY, STRIPE));
    let agreed = wiring(&[(APP, &app), (PAY, &same)], BIND_LINE);
    assert_eq!(concrete(&agreed, GATEWAY).as_deref(), Some(STRIPE));
}

#[test]
fn a_class_that_is_not_a_provider_binds_nothing() {
    let mut other = FileGraphBuilder::new("app/Services/Registry.php").build();
    other.namespace = Some("App\\Services".to_owned());
    other.containers.push(Container {
        kind: "class".to_owned(),
        name: "Registry".to_owned(),
        line: 3,
        end_line: 30,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    });
    bind_pair(&mut other, "Registry", 13, (GATEWAY, STRIPE));
    let wiring = wiring(&[("app/Services/Registry.php", &other)], BIND_LINE);
    assert!(wiring.bindings().is_empty());
}
