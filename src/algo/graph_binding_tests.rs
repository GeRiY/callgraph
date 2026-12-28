//! A szolgáltató-bekötés szűkíti az interfész-hívást: a hívás csak a bekötött megvalósítás felé `Via`, a többi
//! megvalósítás `Guess` (a hívói továbbra is listázhatók `?`-lel); bekötés nélkül, dinamikus vagy kétértelmű
//! bekötésnél a viselkedés változatlan.

use super::*;
use crate::model::{Call, ClosureMeta, Container, FileGraphBuilder, Method};

const GATEWAY: &str = "App\\Gateway";
const PAY: &str = "App\\Controller::pay";
const APP_PROVIDER: &str = "app/Providers/AppServiceProvider.php";

fn container(kind: &str, name: &str, extends: &[&str], implements: &[&str]) -> Container {
    let list = |names: &[&str]| {
        (!names.is_empty()).then(|| names.iter().map(|name| (*name).to_owned()).collect())
    };
    Container {
        kind: kind.to_owned(),
        name: name.to_owned(),
        line: 1,
        end_line: 99,
        is_abstract: None,
        is_final: None,
        extends: list(extends),
        implements: list(implements),
        traits: None,
        doc: None,
    }
}

fn method(container: &str, name: &str, line: u32, is_abstract: bool, kind: Option<&str>) -> Method {
    Method {
        container: Some(container.to_owned()),
        name: name.to_owned(),
        line,
        end_line: Some(line + 2),
        visibility: None,
        is_static: false,
        is_abstract,
        kind: kind.map(str::to_owned),
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

/// Egy `App` névterű osztály / interfész a megadott metódusokkal (név, absztrakt-e).
fn class_file(
    path: &str,
    kind: &str,
    name: &str,
    parents: (&[&str], &[&str]),
    methods: &[(&str, bool)],
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(container(kind, name, parents.0, parents.1));
    for (at, (method_name, is_abstract)) in methods.iter().enumerate() {
        builder.method(method(
            name,
            method_name,
            3 + 4 * at as u32,
            *is_abstract,
            None,
        ));
    }
    (path.to_owned(), builder.build())
}

/// A `Controller::pay` az interfészen át hívja a `charge`-ot (a 6. sorban).
fn controller() -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new("app/Controller.php");
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(container("class", "Controller", &[], &[]));
    builder.method(method("Controller", "pay", 5, false, None));
    builder.call(
        Call::new("method_call", "charge", "external_call")
            .at(6)
            .within(Some("Controller".to_owned()), Some("pay".to_owned()))
            .resolved(Some(format!("{GATEWAY}::charge"))),
    );
    ("app/Controller.php".to_owned(), builder.build())
}

fn class_ref(fqn: &str, class: &str, line: u32) -> Call {
    Call::new(
        "class_ref",
        fqn.rsplit('\\').next().unwrap_or(fqn),
        "static_call",
    )
    .resolved(Some(fqn.to_owned()))
    .at(line)
    .within(Some(class.to_owned()), Some("register".to_owned()))
}

/// Egy szolgáltató: `$this->app->bind(Gateway::class, <concrete>::class)` a `line` sorban; `dynamic`: a konkrét
/// osztály helyett `fn ($app) => $app->make(Manager::class)->driver('card')`.
fn provider(
    path: &str,
    class: &str,
    concrete: &str,
    line: u32,
    dynamic: bool,
) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App\\Providers".to_owned()));
    builder.container(container(
        "class",
        class,
        &["Illuminate\\Support\\ServiceProvider"],
        &[],
    ));
    builder.method(method(class, "register", 5, false, None));
    builder.call(
        Call::new("method_call", "bind", "external_call")
            .on(Some("this->app".to_owned()))
            .at(line)
            .within(Some(class.to_owned()), Some("register".to_owned())),
    );
    builder.call(class_ref(GATEWAY, class, line));
    let mut graph = if dynamic {
        let name = format!("register.{{closure@{line}}}");
        builder.method(method(class, &name, line, false, Some("closure")));
        builder.call(
            Call::new("method_call", "driver", "external_call")
                .at(line)
                .within(Some(class.to_owned()), Some(name.clone())),
        );
        let mut graph = builder.build();
        graph.closures.push(ClosureMeta {
            container: Some(class.to_owned()),
            name,
            enclosing: "register".to_owned(),
            column: 1,
            arrow: true,
            uses: Vec::new(),
            label: None,
            role: None,
        });
        graph
    } else {
        builder.call(class_ref(concrete, class, line));
        builder.build()
    };
    graph.namespace = Some("App\\Providers".to_owned());
    (path.to_owned(), graph)
}

/// A gateway-projekt: interfész, két megvalósítás, a hívó controller és a megadott további fájlok.
fn project(extra: Vec<(String, FileGraph)>) -> CallGraph {
    let mut files = vec![
        class_file(
            "app/Gateway.php",
            "interface",
            "Gateway",
            (&[], &[]),
            &[("charge", true)],
        ),
        class_file(
            "app/Stripe.php",
            "class",
            "Stripe",
            (&[], &["Gateway"]),
            &[("charge", false)],
        ),
        class_file(
            "app/Paypal.php",
            "class",
            "Paypal",
            (&[], &["Gateway"]),
            &[("charge", false)],
        ),
        controller(),
    ];
    files.extend(extra);
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

fn certainty(graph: &CallGraph, from: &str, to: &str) -> Option<Certainty> {
    let from = graph
        .node_of(from)
        .unwrap_or_else(|| panic!("no node {from}"));
    let to = graph.node_of(to).unwrap_or_else(|| panic!("no node {to}"));
    graph
        .callees(from)
        .iter()
        .find(|edge| edge.to == to)
        .map(|edge| edge.certainty)
}

/// A `from` → `to` él bekötés-jelölése (`AppServiceProvider L7`), ha van.
fn note(graph: &CallGraph, from: &str, to: &str) -> Option<String> {
    let from = graph.node_of(from)?;
    let to = graph.node_of(to)?;
    let edge = graph.callees(from).iter().find(|edge| edge.to == to)?;
    graph.binding_text(from, edge)
}

#[test]
fn a_bound_interface_call_is_via_only_to_the_bound_implementation() {
    let graph = project(vec![provider(
        APP_PROVIDER,
        "AppServiceProvider",
        "App\\Stripe",
        7,
        false,
    )]);
    assert_eq!(
        certainty(&graph, PAY, "App\\Gateway::charge"),
        Some(Certainty::Certain)
    );
    assert_eq!(
        certainty(&graph, PAY, "App\\Stripe::charge"),
        Some(Certainty::Via)
    );
    assert_eq!(
        certainty(&graph, PAY, "App\\Paypal::charge"),
        Some(Certainty::Guess)
    );
    assert_eq!(
        note(&graph, PAY, "App\\Stripe::charge").as_deref(),
        Some("AppServiceProvider L7")
    );
    assert_eq!(note(&graph, PAY, "App\\Paypal::charge"), None);
    // a nem kötött megvalósítás hívója nem vész el: `?`-es (Guess) hívóként ott van
    let paypal = graph.node_of("App\\Paypal::charge").unwrap();
    let callers: Vec<Certainty> = graph
        .callers(paypal)
        .map(|(_, edge)| edge.certainty)
        .collect();
    assert_eq!(callers, [Certainty::Guess]);
}

#[test]
fn an_inherited_implementation_is_found_on_the_nearest_ancestor() {
    let base = class_file(
        "app/Base.php",
        "class",
        "Base",
        (&[], &["Gateway"]),
        &[("charge", false)],
    );
    let stripe = class_file(
        "app/Stripe.php",
        "class",
        "Stripe",
        (&["App\\Base"], &[]),
        &[],
    );
    let provider = provider(APP_PROVIDER, "AppServiceProvider", "App\\Stripe", 7, false);
    let mut files = vec![
        class_file(
            "app/Gateway.php",
            "interface",
            "Gateway",
            (&[], &[]),
            &[("charge", true)],
        ),
        class_file(
            "app/Paypal.php",
            "class",
            "Paypal",
            (&[], &["Gateway"]),
            &[("charge", false)],
        ),
        controller(),
    ];
    files.extend([base, stripe, provider]);
    let graph = CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)));
    assert_eq!(
        certainty(&graph, PAY, "App\\Base::charge"),
        Some(Certainty::Via)
    );
    assert_eq!(
        certainty(&graph, PAY, "App\\Paypal::charge"),
        Some(Certainty::Guess)
    );
    assert_eq!(
        note(&graph, PAY, "App\\Base::charge").as_deref(),
        Some("AppServiceProvider L7")
    );
}

#[test]
fn without_a_binding_every_implementation_stays_via() {
    let graph = project(Vec::new());
    assert_eq!(
        certainty(&graph, PAY, "App\\Stripe::charge"),
        Some(Certainty::Via)
    );
    assert_eq!(
        certainty(&graph, PAY, "App\\Paypal::charge"),
        Some(Certainty::Via)
    );
    assert_eq!(note(&graph, PAY, "App\\Stripe::charge"), None);
}

#[test]
fn a_dynamic_binding_does_not_narrow() {
    let graph = project(vec![provider(
        APP_PROVIDER,
        "AppServiceProvider",
        "",
        7,
        true,
    )]);
    // a closure futásidőben választ: minden megvalósítás `?`, a bekötés helyével
    assert_eq!(
        certainty(&graph, PAY, "App\\Stripe::charge"),
        Some(Certainty::Guess)
    );
    assert_eq!(
        certainty(&graph, PAY, "App\\Paypal::charge"),
        Some(Certainty::Guess)
    );
    assert_eq!(
        note(&graph, PAY, "App\\Stripe::charge").as_deref(),
        Some("AppServiceProvider L7")
    );
    let pay = graph.node_of(PAY).unwrap();
    let stripe = graph.node_of("App\\Stripe::charge").unwrap();
    let edge = graph.callees(pay).iter().find(|e| e.to == stripe).unwrap();
    assert_eq!(graph.binding_runtime(pay, edge), 1);
}

#[test]
fn a_closure_naming_its_classes_keeps_only_those_as_guesses() {
    let (path, mut file) = provider(APP_PROVIDER, "AppServiceProvider", "", 7, true);
    file.calls.retain(|c| c.target != "driver");
    // két megnevezett osztály: egyetlen megnevezettnél a closure konkrét kötés lenne (`Via`), ezért kell a második
    for fqn in ["App\\Stripe", "App\\Square"] {
        let mut call = class_ref(fqn, "AppServiceProvider", 7);
        call.caller = Some("register.{closure@7}".to_owned());
        file.calls.push(call);
    }
    let square = class_file(
        "app/Square.php",
        "class",
        "Square",
        (&[], &["Gateway"]),
        &[("charge", false)],
    );
    let graph = project(vec![(path, file), square]);
    for (class, expected) in [
        ("App\\Stripe::charge", Some(Certainty::Guess)),
        ("App\\Square::charge", Some(Certainty::Guess)),
        // a teljes lista: a meg nem nevezett megvalósítás kiesik
        ("App\\Paypal::charge", None),
    ] {
        assert_eq!(certainty(&graph, PAY, class), expected, "{class}");
    }
}

#[test]
fn two_providers_with_different_concretes_do_not_narrow() {
    let graph = project(vec![
        provider(APP_PROVIDER, "AppServiceProvider", "App\\Stripe", 7, false),
        provider(
            "app/Providers/PaymentServiceProvider.php",
            "PaymentServiceProvider",
            "App\\Paypal",
            9,
            false,
        ),
    ]);
    assert_eq!(
        certainty(&graph, PAY, "App\\Stripe::charge"),
        Some(Certainty::Guess)
    );
    assert_eq!(
        certainty(&graph, PAY, "App\\Paypal::charge"),
        Some(Certainty::Guess)
    );
    assert_eq!(
        note(&graph, PAY, "App\\Paypal::charge").as_deref(),
        Some("AppServiceProvider L7")
    );
}
