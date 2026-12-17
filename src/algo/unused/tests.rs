//! A `unused` jelentés tesztjei kézzel épített, PHP-szerű fájl-gráfokon.

use std::path::Path;

use super::*;
use crate::algo::fixtures::{borrowed, container, method};
use crate::model::{Call, FileGraph, FileGraphBuilder, StringLit};

/// Egy metódus: (név, láthatóság, sor).
type Def<'a> = (&'a str, Option<&'a str>, u32);

/// Egy `App` névterű osztály a metódusokkal.
fn class_builder(path: &str, name: &str, defs: &[Def<'_>]) -> FileGraphBuilder {
    implementing_builder(path, name, &[], defs)
}

/// Mint a `class_builder`, de az osztály megvalósítja a megadott (`App` névterű) interfészeket.
fn implementing_builder(
    path: &str,
    name: &str,
    interfaces: &[&str],
    defs: &[Def<'_>],
) -> FileGraphBuilder {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    let mut declared = container(name);
    if !interfaces.is_empty() {
        declared.implements = Some(interfaces.iter().map(|i| format!("App\\{i}")).collect());
    }
    builder.container(declared);
    for (method_name, visibility, line) in defs {
        let mut def = method(Some(name), method_name, *line, &[]);
        def.visibility = visibility.map(str::to_owned);
        builder.method(def);
    }
    builder
}

fn class(path: &str, name: &str, defs: &[Def<'_>]) -> (String, FileGraph) {
    (path.to_owned(), class_builder(path, name, defs).build())
}

/// Biztos (feloldott) hívás a `caller` metódusból a `target`-re (`App\X::y`).
fn resolved_call(
    builder: &mut FileGraphBuilder,
    class: &str,
    caller: &str,
    target: &str,
    line: u32,
) {
    let short = target.rsplit("::").next().unwrap_or(target);
    builder.call(
        Call::new("method_call", short, "external_call")
            .at(line)
            .within(Some(class.to_owned()), Some(caller.to_owned()))
            .resolved(Some(target.to_owned())),
    );
}

/// Névvel hívott, ismeretlen fogadójú metódushívás (`$x->name()`).
fn name_only_call(
    builder: &mut FileGraphBuilder,
    class: &str,
    caller: &str,
    name: &str,
    line: u32,
) {
    builder.call(
        Call::new("method_call", name, "external_call")
            .at(line)
            .within(Some(class.to_owned()), Some(caller.to_owned()))
            .on(Some("$x".to_owned())),
    );
}

fn string_in(builder: &mut FileGraphBuilder, class: Option<&str>, value: &str, line: u32) {
    builder.string(StringLit {
        container: class.map(str::to_owned),
        caller: None,
        line,
        end_line: None,
        value: value.to_owned(),
        inline: false,
    });
}

fn report_of(files: &[(String, FileGraph)], full: bool) -> String {
    let graph = CallGraph::build(borrowed(files));
    let facts = borrowed(files);
    let project = Project::new(&graph, &facts, Path::new("/p"));
    report(&project, &Scope::all(), Lang::En, full)
}

/// A jelentés sorai a fejsor nélkül (a fejsor név szerint felsorolja a kihagyott belépési pontokat / dinamikusakat).
fn body(out: &str) -> &str {
    out.split_once('\n').map_or("", |(_, rest)| rest)
}

const SERVICE: &str = "/p/app/Services/OrderService.php";

#[test]
fn an_uncalled_public_method_is_high_and_a_called_one_is_not_listed() {
    let mut builder = class_builder(
        SERVICE,
        "OrderService",
        &[
            ("legacyTotal", None, 10),
            ("place", None, 20),
            ("settle", Some("private"), 30),
        ],
    );
    resolved_call(
        &mut builder,
        "OrderService",
        "place",
        "App\\OrderService::settle",
        22,
    );
    let out = report_of(&[(SERVICE.to_owned(), builder.build())], false);
    assert!(
        out.contains("OrderService::legacyTotal  app/Services/OrderService.php:10  (high: public)"),
        "{out}"
    );
    // a `place` → `settle` pár egyetlen belépési pontból sem érhető el: egy halott ág, nem két sor
    assert!(
        out.contains(
            "dead branch (2): OrderService::place → OrderService::settle  app/Services/OrderService.php:20,30\n"
        ),
        "{out}"
    );
    assert!(!out.contains("OrderService::place  "), "{out}");
    let header = out.lines().next().unwrap();
    assert!(
        header.starts_with("unused in .: 1 high · 0 medium · 1 dead branch (tests-only 0)"),
        "{out}"
    );
    assert!(
        header.ends_with(" · 3 unreachable from 0 entry points"),
        "{out}"
    );
}

#[test]
fn a_private_method_nobody_calls_is_high_with_its_visibility() {
    let out = report_of(
        &[class(
            SERVICE,
            "OrderService",
            &[("helper", Some("private"), 10)],
        )],
        false,
    );
    assert!(
        out.contains("OrderService::helper  app/Services/OrderService.php:10  (high: private)"),
        "{out}"
    );
}

#[test]
fn a_method_called_only_from_a_test_is_listed_apart() {
    let test_path = "/p/tests/Feature/OrderServiceTest.php";
    let mut test = class_builder(test_path, "OrderServiceTest", &[("testTotal", None, 5)]);
    resolved_call(
        &mut test,
        "OrderServiceTest",
        "testTotal",
        "App\\OrderService::legacyTotal",
        6,
    );
    let out = report_of(
        &[
            class(SERVICE, "OrderService", &[("legacyTotal", None, 10)]),
            (test_path.to_owned(), test.build()),
        ],
        false,
    );
    assert!(out.contains("(tests-only 1)"), "{out}");
    assert!(
        out.contains("tests only (1): OrderService::legacyTotal"),
        "{out}"
    );
    assert!(!out.contains("(high"), "{out}");
}

#[test]
fn name_only_callers_make_a_public_method_medium() {
    let other = "/p/app/Http/Controllers/ReportController.php";
    let mut caller = class_builder(other, "ReportController", &[("show", None, 5)]);
    name_only_call(&mut caller, "ReportController", "show", "archiveOld", 6);
    let out = report_of(
        &[
            class(SERVICE, "OrderService", &[("archiveOld", None, 10)]),
            (other.to_owned(), caller.build()),
        ],
        false,
    );
    assert!(out.contains("OrderService::archiveOld"), "{out}");
    assert!(
        out.contains("(medium: public, 1 name-only caller)"),
        "{out}"
    );
}

#[test]
fn a_common_name_is_medium() {
    let out = report_of(
        &[class(SERVICE, "OrderService", &[("open", None, 10)])],
        false,
    );
    assert!(out.contains("(medium: public, common name)"), "{out}");
}

#[test]
fn a_string_with_the_method_name_in_the_same_class_is_dynamic() {
    let mut builder = class_builder(
        SERVICE,
        "OrderService",
        &[
            ("run2", None, 5),
            ("applyCoupon", None, 20),
            ("legacyTotal", None, 30),
        ],
    );
    string_in(&mut builder, Some("OrderService"), "applyCoupon", 7);
    // az osztályban callable-t váró hívás van: a névvel azonos string dinamikus hivatkozás
    builder.call(
        Call::new("func_call", "call_user_func", "native_php")
            .at(7)
            .within(Some("OrderService".to_owned()), Some("run2".to_owned())),
    );
    let out = report_of(&[(SERVICE.to_owned(), builder.build())], false);
    assert!(!body(&out).contains("applyCoupon"), "{out}");
    assert!(out.contains("OrderService::legacyTotal"), "{out}");
    // a kihagyott metódus a fejsorban név szerint, a dinamikus hívás helyével
    assert!(
        out.contains("dynamic 1 [OrderService::applyCoupon (call_user_func L7)]"),
        "{out}"
    );
}

#[test]
fn a_literal_prefix_in_a_dynamic_class_skips_methods_of_any_visibility() {
    let mut builder = class_builder(
        SERVICE,
        "OrderService",
        &[
            ("exportCsv", Some("protected"), 10),
            ("exportJson", Some("protected"), 20),
            ("legacyTotal", None, 30),
        ],
    );
    string_in(&mut builder, Some("OrderService"), "export", 5);
    builder.call(
        Call::new("method_call", "$method", "dynamic_call")
            .at(6)
            .within(Some("OrderService".to_owned()), Some("run2".to_owned())),
    );
    let out = report_of(&[(SERVICE.to_owned(), builder.build())], false);
    assert!(!body(&out).contains("exportCsv"), "{out}");
    assert!(!body(&out).contains("exportJson"), "{out}");
    assert!(
        out.contains("dynamic 2 [") && out.contains(" ($method L6)]"),
        "{out}"
    );
    // a literál miatt a dinamikus osztály többi metódusa nem csökken `medium`-ra
    assert!(
        out.contains("OrderService::legacyTotal  app/Services/OrderService.php:30  (high: public)"),
        "{out}"
    );
}

#[test]
fn medium_rows_end_with_a_question_mark_and_a_long_list_is_trimmed() {
    let mut files = Vec::new();
    for n in 0..10 {
        let path = format!("/p/app/C{n}.php");
        files.push(class(&path, &format!("C{n}"), &[("open", None, 5)]));
    }
    let out = report_of(&files, false);
    assert!(out.contains("(medium: public, common name) ?"), "{out}");
    assert!(out.contains("+5 medium (--full)"), "{out}");
    let full = report_of(&files, true);
    assert!(!full.contains("+5 medium"), "{full}");
}

#[test]
fn a_class_at_method_string_in_config_keeps_the_method() {
    let discounts = "/p/app/Billing/Discounts.php";
    let mut config = FileGraphBuilder::new("/p/config/discounts.php");
    string_in(
        &mut config,
        None,
        "App\\Billing\\Discounts@seasonalDiscount",
        4,
    );
    let out = report_of(
        &[
            class(
                discounts,
                "Discounts",
                &[("seasonalDiscount", None, 10), ("staleDiscount", None, 20)],
            ),
            ("/p/config/discounts.php".to_owned(), config.build()),
        ],
        false,
    );
    assert!(!body(&out).contains("seasonalDiscount"), "{out}");
    assert!(out.contains("Discounts::staleDiscount"), "{out}");
}

#[test]
fn a_name_in_a_string_elsewhere_lowers_the_confidence() {
    let mut other = FileGraphBuilder::new("/p/app/Other.php");
    string_in(&mut other, Some("Other"), "vat", 3);
    let out = report_of(
        &[
            class(SERVICE, "PricingService", &[("vat", None, 10)]),
            ("/p/app/Other.php".to_owned(), other.build()),
        ],
        false,
    );
    assert!(out.contains("PricingService::vat"), "{out}");
    assert!(
        out.contains("(medium: public, name in a string at app/Other.php:3)"),
        "{out}"
    );
}

#[test]
fn a_string_that_is_only_a_key_or_a_compared_value_is_no_doubt() {
    use super::rules::{StringRole, string_role};
    for (line, role) in [
        ("    'total' => $this->total,", StringRole::Key),
        (
            "    $ledger->post('revenue', $report['total']);",
            StringRole::Key,
        ),
        ("    return $this->status === 'open';", StringRole::Compared),
        ("    if ('open' == $status) {", StringRole::Compared),
        ("    case 'open':", StringRole::Compared),
        ("    $this->status = 'open';", StringRole::Assigned),
        ("    $method = 'open' . ucfirst($type);", StringRole::Other),
        (
            "    return Ticket::where('status', 'open')->get();",
            StringRole::Other,
        ),
        ("    'handler' => 'open',", StringRole::Other),
        ("    call_user_func([$this, \"open\"]);", StringRole::Other),
        // a legerősebb kétely nyer; a név nélküli sor (többsoros literál) kétely marad
        ("    $a['open'] = f('open');", StringRole::Other),
        ("    return 1;", StringRole::Other),
    ] {
        let name = if line.contains("total") {
            "total"
        } else {
            "open"
        };
        assert_eq!(string_role(line, name), role, "{line}");
    }
}

#[test]
fn a_relation_property_receiver_is_read_from_the_source_line() {
    use super::rules::receiver_property;
    assert_eq!(
        receiver_property(
            "if (!$item->product->isInStock($item->quantity)) {",
            "isInStock"
        )
        .as_deref(),
        Some("product")
    );
    assert_eq!(
        receiver_property("$order->customer?->notify ($x);", "notify").as_deref(),
        Some("customer")
    );
    for line in [
        "$product->isInStock(1);",
        "$this->isInStock(1);",
        "$item->product->isInStockNow(1);",
        "$item->product->isInStock;",
    ] {
        assert_eq!(receiver_property(line, "isInStock"), None, "{line}");
    }
}

/// Egy `App\Models` névterű osztály, amelynek a szülője a projekten kívüli Eloquent `Model`.
fn model_builder(path: &str, name: &str, defs: &[Def<'_>]) -> FileGraphBuilder {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App\\Models".to_owned()));
    let mut declared = container(name);
    declared.extends = Some(vec!["Illuminate\\Database\\Eloquent\\Model".to_owned()]);
    builder.container(declared);
    for (method_name, visibility, line) in defs {
        let mut def = method(Some(name), method_name, *line, &[]);
        def.visibility = visibility.map(str::to_owned);
        builder.method(def);
    }
    builder
}

#[test]
fn an_override_of_a_parent_method_is_an_entry_point() {
    // `parent::persist()` a törzsben: felülírás, a szülő polimorf módon hívja
    let mut item = model_builder(
        "/p/app/Models/OrderItem.php",
        "OrderItem",
        &[
            ("persist", None, 10),
            ("save", None, 20),
            ("oldPrice", None, 30),
        ],
    );
    item.call(
        Call::new("static_call", "parent::persist", "framework_use")
            .at(12)
            .within(Some("OrderItem".to_owned()), Some("persist".to_owned())),
    );
    let out = report_of(
        &[("/p/app/Models/OrderItem.php".to_owned(), item.build())],
        false,
    );
    assert!(!body(&out).contains("OrderItem::persist"), "{out}");
    assert!(!body(&out).contains("OrderItem::save"), "{out}");
    assert!(
        out.contains("OrderItem::persist (overrides parent::persist)"),
        "{out}"
    );
    // projekten kívüli ős + ismert alap-metódus (`Model::save`)
    assert!(
        out.contains("OrderItem::save (overrides Model::save)"),
        "{out}"
    );
    assert!(out.contains("entry points 2 ["), "{out}");
    assert!(
        out.contains("OrderItem::oldPrice  app/Models/OrderItem.php:30  (high: public)"),
        "{out}"
    );
    // projektbeli ős nélkül a `save` nem felülírás
    let plain = report_of(
        &[class(SERVICE, "OrderService", &[("save", None, 10)])],
        false,
    );
    assert!(body(&plain).contains("OrderService::save"), "{plain}");
}

/// Névvel hívott metódus egy keretrendszer-lánc eredményén (`Order::where(…)->get()`).
fn chained_call(builder: &mut FileGraphBuilder, class: &str, caller: &str, name: &str, line: u32) {
    builder.call(
        Call::new("method_call", name, "external_call")
            .at(line)
            .within(Some(class.to_owned()), Some(caller.to_owned()))
            .on(Some(Call::chain_on("App\\Models\\Order::where"))),
    );
}

#[test]
fn a_call_on_another_class_chain_is_not_a_name_only_caller() {
    let mut caller = class_builder("/p/app/Repo.php", "Repo", &[("all", None, 5)]);
    chained_call(&mut caller, "Repo", "all", "get", 6);
    chained_call(&mut caller, "Repo", "all", "extend", 7);
    resolved_call(&mut caller, "Repo", "boot2", "App\\Repo::all", 8);
    let files = [
        class(
            "/p/app/Models/Subscription.php",
            "Subscription",
            &[("get", None, 10), ("extend", None, 20)],
        ),
        // az `Order` saját `get`-je és `extend`-je: a lánc az ő osztályához kötött, a kétely marad
        class(
            "/p/app/Models/Order.php",
            "Order",
            &[("get", None, 10), ("extend", None, 20)],
        ),
        ("/p/app/Repo.php".to_owned(), caller.build()),
    ];
    let out = report_of(&files, true);
    // a más osztályhoz kötött `get`-hívás nem hívója, de a közhelyes név kétely marad (medium)
    assert!(
        out.contains(
            "Subscription::get  app/Models/Subscription.php:10  (medium: public, common name)"
        ),
        "{out}"
    );
    assert!(
        out.contains("Subscription::extend  app/Models/Subscription.php:20  (high: public)"),
        "{out}"
    );
    for own in [
        "Order::extend  app/Models/Order.php:20  (high",
        "Order::get  app/Models/Order.php:10  (high",
    ] {
        assert!(!out.contains(own), "{own}: {out}");
    }
}

#[test]
fn skipped_names_group_equal_reasons_and_stop_at_ten() {
    let list = |pairs: &[(&str, &str)]| -> Skipped {
        pairs
            .iter()
            .map(|(name, reason)| ((*name).to_owned(), (*reason).to_owned()))
            .collect()
    };
    assert_eq!(skipped_names(&[]), "");
    assert_eq!(
        skipped_names(&list(&[
            ("S::exportCsv", "$this->$method L74"),
            ("S::warmCache", "call_user_func L79"),
            ("S::exportJson", "$this->$method L74"),
            ("C::index", ""),
        ])),
        " [S::exportCsv, S::exportJson ($this->$method L74), S::warmCache (call_user_func L79), C::index]"
    );
    let many: Skipped = (0..11)
        .map(|n| (format!("C::m{n}"), String::new()))
        .collect();
    assert_eq!(skipped_names(&many), "");
}

#[test]
fn framework_entry_points_are_skipped() {
    let out = report_of(
        &[class(
            "/p/app/Models/Order.php",
            "Order",
            &[
                ("__invoke", None, 3),
                ("handle", None, 6),
                ("scopeOpen", None, 9),
                ("getStatusLabelAttribute", None, 12),
                ("toMail", None, 15),
                ("oldPrice", None, 18),
            ],
        )],
        false,
    );
    assert!(out.contains("Order::oldPrice"), "{out}");
    for skipped in [
        "__invoke",
        "handle",
        "scopeOpen",
        "getStatusLabelAttribute",
        "toMail",
    ] {
        assert!(!body(&out).contains(skipped), "{skipped}: {out}");
    }
    assert!(out.contains("entry points 5"), "{out}");
}

#[test]
fn an_eloquent_relation_is_not_unused() {
    let mut builder = class_builder(
        "/p/app/Models/Order.php",
        "Order",
        &[("items", None, 5), ("legacy", None, 12)],
    );
    builder.call(
        Call::new("method_call", "hasMany", "orm_relation")
            .at(6)
            .within(Some("Order".to_owned()), Some("items".to_owned())),
    );
    let out = report_of(
        &[("/p/app/Models/Order.php".to_owned(), builder.build())],
        false,
    );
    assert!(!body(&out).contains("Order::items"), "{out}");
    assert!(out.contains("Order::legacy"), "{out}");
}

#[test]
fn a_route_file_string_makes_a_controller_method_an_entry_point() {
    let mut routes = FileGraphBuilder::new("/p/routes/web.php");
    string_in(&mut routes, None, "archive", 3);
    let out = report_of(
        &[
            class(
                "/p/app/Http/Controllers/OrderController.php",
                "OrderController",
                &[("archive", None, 10), ("purge", None, 20)],
            ),
            ("/p/routes/web.php".to_owned(), routes.build()),
        ],
        false,
    );
    assert!(!body(&out).contains("OrderController::archive"), "{out}");
    assert!(out.contains("OrderController::purge"), "{out}");
}

#[test]
fn a_method_called_from_a_blade_template_is_skipped() {
    let mut view = FileGraphBuilder::new("/p/resources/views/orders/show.blade.php");
    name_only_call(&mut view, "__Blade", "__view", "isOverdue", 3);
    let out = report_of(
        &[
            class(
                "/p/app/Models/Order.php",
                "Order",
                &[("isOverdue", None, 10), ("isStale", None, 20)],
            ),
            (
                "/p/resources/views/orders/show.blade.php".to_owned(),
                view.build(),
            ),
        ],
        false,
    );
    assert!(!body(&out).contains("isOverdue"), "{out}");
    assert!(out.contains("Order::isStale"), "{out}");
}

#[test]
fn an_interface_implementation_of_a_called_interface_method_is_not_unused() {
    let mut interface = FileGraphBuilder::new("/p/app/Contracts/Gateway.php");
    interface.namespace_if_unset(Some("App".to_owned()));
    let mut declared = container("Gateway");
    declared.kind = "interface".to_owned();
    interface.container(declared);
    let mut abstract_def = method(Some("Gateway"), "charge", 4, &[]);
    abstract_def.is_abstract = true;
    interface.method(abstract_def);
    let stripe = implementing_builder(
        "/p/app/Stripe.php",
        "Stripe",
        &["Gateway"],
        &[("charge", None, 5), ("refund", None, 15)],
    );
    let mut caller = class_builder("/p/app/Checkout.php", "Checkout", &[("pay", None, 5)]);
    resolved_call(&mut caller, "Checkout", "pay", "App\\Gateway::charge", 7);
    let out = report_of(
        &[
            ("/p/app/Contracts/Gateway.php".to_owned(), interface.build()),
            ("/p/app/Stripe.php".to_owned(), stripe.build()),
            ("/p/app/Checkout.php".to_owned(), caller.build()),
        ],
        false,
    );
    assert!(!body(&out).contains("Stripe::charge"), "{out}");
    assert!(out.contains("Stripe::refund"), "{out}");
}

#[test]
fn a_method_named_in_a_comment_only_is_still_unused() {
    // a kommentek nem hívások és nem string-literálok: csak a név szerepel a docblockban
    let mut builder = class_builder(SERVICE, "OrderService", &[("legacyTotal", None, 10)]);
    builder.comment(crate::model::Comment {
        container: Some("OrderService".to_owned()),
        caller: None,
        line: 2,
        tag: None,
        text: "see legacyTotal() for the old rules".to_owned(),
    });
    let out = report_of(&[(SERVICE.to_owned(), builder.build())], false);
    assert!(out.contains("OrderService::legacyTotal"), "{out}");
}

#[test]
fn rows_beyond_the_cap_are_counted_and_full_lists_all() {
    // 25 külön osztály, osztályonként egy holt metódus (3+ metódusú osztály egy sorba vonódna)
    let files: Vec<(String, FileGraph)> = (0..25)
        .map(|n| {
            class(
                &format!("/p/app/C{n}.php"),
                &format!("C{n}"),
                &[(format!("dead{n}x").as_str(), None, 10)],
            )
        })
        .collect();
    let out = report_of(&files, false);
    assert!(out.contains("+5 more (--full lists all)"), "{out}");
    assert!(out.lines().count() <= 23, "{out}");
    let full = report_of(&files, true);
    assert!(!full.contains("more (--full"), "{full}");
    assert!(full.contains("dead24x"), "{full}");
}

const MEGA: &str = "/p/app/Reporting/MegaReport.php";

fn mega() -> (String, FileGraph) {
    class(
        MEGA,
        "MegaReport",
        &[
            ("buildA", None, 10),
            ("buildB", None, 20),
            ("buildC", None, 30),
        ],
    )
}

#[test]
fn an_unreferenced_class_with_three_dead_methods_is_one_line() {
    let out = report_of(&[mega()], false);
    assert!(
        out.contains("MegaReport  app/Reporting/MegaReport.php  (whole class unused: 3 methods)"),
        "{out}"
    );
    assert!(!out.contains("MegaReport::buildA"), "{out}");
    assert!(out.contains("3 high (1 whole class)"), "{out}");
    // a whole-class sor az első
    assert!(
        out.lines().nth(1).unwrap().starts_with("MegaReport  "),
        "{out}"
    );
    // `--full`-lal is egy sor marad (a 141 metódusú osztály 141 sora nem íródik ki)
    let full = report_of(&[mega()], true);
    assert!(full.contains("(whole class unused: 3 methods)"), "{full}");
    assert!(!full.contains("MegaReport::buildA"), "{full}");
}

#[test]
fn a_referenced_class_keeps_its_method_rows() {
    let mut user = FileGraphBuilder::new("/p/app/Other.php");
    user.namespace_if_unset(Some("App".to_owned()));
    user.import(
        "MegaReport".to_owned(),
        "App\\Reporting\\MegaReport".to_owned(),
    );
    user.container(container("Other"));
    let out = report_of(
        &[mega(), ("/p/app/Other.php".to_owned(), user.build())],
        false,
    );
    assert!(!out.contains("whole class unused"), "{out}");
    assert!(out.contains("MegaReport::buildA"), "{out}");
    assert!(out.contains("MegaReport::buildC"), "{out}");
}

#[test]
fn route_files_are_recognised_with_either_separator() {
    assert!(rules::is_route_file("routes/web.php"));
    assert!(rules::is_route_file("routes\\web.php"));
    assert!(!rules::is_route_file("app/routes_helper.php"));
}

#[test]
fn framework_names_and_dirs_are_entry_points() {
    assert!(rules::framework_entry(
        "viewAny",
        "app\\Policies\\OrderPolicy.php",
        true,
        false
    ));
    assert!(rules::framework_entry(
        "rules",
        "app/Http/Requests/X.php",
        true,
        false
    ));
    assert!(rules::framework_entry(
        "scopeActive",
        "app/Models/X.php",
        true,
        false
    ));
    assert!(rules::framework_entry(
        "getTotalAttribute",
        "app/Models/X.php",
        true,
        false
    ));
    assert!(!rules::framework_entry(
        "legacyTotal",
        "app/Services/X.php",
        true,
        false
    ));
    assert!(rules::relation_type(Some(
        "\\Illuminate\\Database\\Eloquent\\Relations\\HasMany"
    )));
    assert!(!rules::relation_type(Some("int")));
}

/// A `Gateway` interfész a `charge` metódussal, és a hívója (`Checkout::pay` → `Gateway::charge`).
fn gateway_and_caller() -> Vec<(String, FileGraph)> {
    let mut interface = FileGraphBuilder::new("/p/app/Contracts/Gateway.php");
    interface.namespace_if_unset(Some("App".to_owned()));
    let mut declared = container("Gateway");
    declared.kind = "interface".to_owned();
    interface.container(declared);
    let mut abstract_def = method(Some("Gateway"), "charge", 4, &[]);
    abstract_def.is_abstract = true;
    interface.method(abstract_def);
    let mut caller = class_builder("/p/app/Checkout.php", "Checkout", &[("pay", None, 5)]);
    resolved_call(&mut caller, "Checkout", "pay", "App\\Gateway::charge", 7);
    vec![
        ("/p/app/Contracts/Gateway.php".to_owned(), interface.build()),
        ("/p/app/Checkout.php".to_owned(), caller.build()),
    ]
}

#[test]
fn an_implementation_nothing_references_is_never_instantiated() {
    let mut files = gateway_and_caller();
    for name in ["Stripe", "Crypto"] {
        let path = format!("/p/app/{name}.php");
        let built = implementing_builder(&path, name, &["Gateway"], &[("charge", None, 5)]).build();
        files.push((path, built));
    }
    // a konfig a `Stripe`-ot köti be (`X::class`), a `Crypto`-t semmi
    let mut config = FileGraphBuilder::new("/p/config/payment.php");
    config.call(
        Call::new("class_ref", "App\\Stripe", "external_call")
            .at(6)
            .within(None, Some("__top__".to_owned()))
            .resolved(Some("App\\Stripe".to_owned())),
    );
    files.push(("/p/config/payment.php".to_owned(), config.build()));
    let out = report_of(&files, false);
    assert!(
        out.contains("Crypto  app/Crypto.php:1  (never instantiated: "),
        "{out}"
    );
    assert!(out.contains("parents: Gateway)"), "{out}");
    assert!(!out.contains("Stripe  app/Stripe.php"), "{out}");
    // a metódusa interfész-megvalósítás: külön sorban nem szerepel
    assert!(!body(&out).contains("Crypto::charge"), "{out}");
    assert!(out.contains("(1 whole class)"), "{out}");
}

#[test]
fn a_vendor_parent_or_a_type_hint_elsewhere_is_not_never_instantiated() {
    let mut files = gateway_and_caller();
    // vendor-ős: a keretrendszer példányosíthatja
    let mut job = FileGraphBuilder::new("/p/app/SyncJob.php");
    job.namespace_if_unset(Some("App".to_owned()));
    let mut declared = container("SyncJob");
    declared.implements = Some(vec![
        "App\\Gateway".to_owned(),
        "Illuminate\\Contracts\\Queue\\ShouldQueue".to_owned(),
    ]);
    job.container(declared);
    job.method(method(Some("SyncJob"), "charge", 5, &[]));
    files.push(("/p/app/SyncJob.php".to_owned(), job.build()));
    // típusjelzés egy másik fájlban: a konténer példányosítja
    let injected = implementing_builder(
        "/p/app/Injected.php",
        "Injected",
        &["Gateway"],
        &[("charge", None, 5)],
    );
    files.push(("/p/app/Injected.php".to_owned(), injected.build()));
    let mut user = FileGraphBuilder::new("/p/app/User.php");
    user.namespace_if_unset(Some("App".to_owned()));
    user.container(container("User"));
    user.method(method(
        Some("User"),
        "__construct",
        3,
        &["Injected $gateway"],
    ));
    files.push(("/p/app/User.php".to_owned(), user.build()));
    let out = report_of(&files, false);
    assert!(!out.contains("never instantiated"), "{out}");
}

/// Egy TypeScript-fájl egy függvénnyel.
fn ts_file(path: &str) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.method(method(None, "format", 2, &[]));
    (path.to_owned(), builder.build())
}

#[test]
fn a_tree_without_php_says_that_only_php_is_checked() {
    let out = report_of(&[ts_file("/p/services/format.ts")], false);
    assert_eq!(
        out,
        "unused in .: no PHP source here — unused checks PHP only (other-language source files not checked: 1)\n"
    );
}

#[test]
fn a_mixed_tree_counts_the_unchecked_files_in_the_header() {
    let out = report_of(
        &[
            class(SERVICE, "OrderService", &[("legacyTotal", None, 10)]),
            ts_file("/p/resources/js/format.ts"),
        ],
        false,
    );
    let header = out.lines().next().unwrap_or("");
    assert!(
        header.starts_with("unused in .: 1 high · 0 medium"),
        "{out}"
    );
    assert!(
        header.ends_with(" · PHP only (other-language source files not checked: 1)"),
        "{out}"
    );
    // csak PHP-s fában a fejsor változatlan
    let php = report_of(
        &[class(SERVICE, "OrderService", &[("legacyTotal", None, 10)])],
        false,
    );
    assert!(!php.contains("PHP only"), "{php}");
}

/// Egy `__invoke`-os (belépési pont) controller, amelynek a törzse a megadott neveket hívja név szerint.
fn invokable(names: &[&str]) -> (String, FileGraph) {
    let path = "/p/app/Http/Controllers/PingController.php";
    let mut builder = class_builder(path, "PingController", &[("__invoke", None, 5)]);
    for (at, name) in names.iter().enumerate() {
        name_only_call(
            &mut builder,
            "PingController",
            "__invoke",
            name,
            6 + at as u32,
        );
    }
    (path.to_owned(), builder.build())
}

/// A halott ág mintája (`app/Legacy2`): `Importer::importAll` → `parseRows`, `Mapper::mapRow` → `normalize`;
/// mellette egy élő lánc (`PingController::__invoke` → `Live::work` → `Live::help`).
fn legacy2() -> Vec<(String, FileGraph)> {
    let importer = "/p/app/Legacy2/Importer.php";
    let mut import = class_builder(
        importer,
        "Importer",
        &[("importAll", None, 10), ("parseRows", Some("private"), 20)],
    );
    resolved_call(
        &mut import,
        "Importer",
        "importAll",
        "App\\Importer::parseRows",
        11,
    );
    resolved_call(
        &mut import,
        "Importer",
        "importAll",
        "App\\Mapper::mapRow",
        12,
    );
    let mapper = "/p/app/Legacy2/Mapper.php";
    let mut map = class_builder(
        mapper,
        "Mapper",
        &[("mapRow", None, 5), ("normalize", Some("private"), 15)],
    );
    resolved_call(&mut map, "Mapper", "mapRow", "App\\Mapper::normalize", 6);
    let ping = "/p/app/Http/Controllers/PingController.php";
    let mut controller = class_builder(ping, "PingController", &[("__invoke", None, 5)]);
    resolved_call(
        &mut controller,
        "PingController",
        "__invoke",
        "App\\Live::work",
        6,
    );
    let live = "/p/app/Services/Live.php";
    let mut alive = class_builder(
        live,
        "Live",
        &[("work", None, 5), ("help", Some("private"), 9)],
    );
    resolved_call(&mut alive, "Live", "work", "App\\Live::help", 6);
    vec![
        (importer.to_owned(), import.build()),
        (mapper.to_owned(), map.build()),
        (ping.to_owned(), controller.build()),
        (live.to_owned(), alive.build()),
    ]
}

#[test]
fn methods_that_call_each_other_but_no_entry_point_reaches_are_one_dead_branch() {
    let out = report_of(&legacy2(), false);
    assert!(
        out.contains(
            "dead branch (4): Importer::importAll → Importer::parseRows, Mapper::mapRow → Mapper::normalize  app/Legacy2/{Importer.php:10,20, Mapper.php:5,15}\n"
        ),
        "{out}"
    );
    // a tagok külön sorként nem szerepelnek, az élő lánc egyáltalán nem
    assert!(!out.contains("Importer::importAll  "), "{out}");
    assert!(!out.contains("Live::"), "{out}");
    let header = out.lines().next().unwrap();
    assert!(header.contains(" · 0 medium · 1 dead branch ("), "{out}");
    assert!(
        header.ends_with(" · 4 unreachable from 1 entry points"),
        "{out}"
    );
}

#[test]
fn a_branch_reached_only_through_a_guessed_call_is_medium() {
    let rare = "/p/app/Legacy2/Rare.php";
    let mut builder = class_builder(
        rare,
        "Rare",
        &[("rareThing", None, 5), ("deeper", Some("private"), 15)],
    );
    resolved_call(&mut builder, "Rare", "rareThing", "App\\Rare::deeper", 6);
    let out = report_of(
        &[
            (rare.to_owned(), builder.build()),
            invokable(&["rareThing"]),
        ],
        false,
    );
    let line = out
        .lines()
        .find(|line| line.starts_with("dead branch (2): Rare::rareThing → Rare::deeper"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        line.contains("reached only via ? call at app/Http/Controllers/PingController.php:6"),
        "{out}"
    );
    assert!(
        line.contains("  (medium: ") && line.ends_with(") ?"),
        "{out}"
    );
    // a fejsor `unreachable` száma csak a biztosan el nem érteket számolja
    assert!(
        out.lines()
            .next()
            .unwrap()
            .ends_with(" · 0 unreachable from 1 entry points"),
        "{out}"
    );
}

#[test]
fn a_chain_reached_only_from_tests_is_on_the_tests_only_line() {
    let reports = "/p/app/Legacy2/Reports.php";
    let mut builder = class_builder(
        reports,
        "Reports",
        &[("summary", None, 10), ("rows", Some("private"), 20)],
    );
    resolved_call(&mut builder, "Reports", "summary", "App\\Reports::rows", 11);
    let test_path = "/p/tests/Unit/ReportsTest.php";
    let mut test = class_builder(test_path, "ReportsTest", &[("testIt", None, 5)]);
    resolved_call(
        &mut test,
        "ReportsTest",
        "testIt",
        "App\\Reports::summary",
        6,
    );
    let out = report_of(
        &[
            (reports.to_owned(), builder.build()),
            (test_path.to_owned(), test.build()),
        ],
        false,
    );
    assert!(
        out.contains("tests only (2): Reports::rows, Reports::summary"),
        "{out}"
    );
    assert!(!out.contains("dead branch"), "{out}");
}

#[test]
fn dead_branches_beyond_the_cap_are_counted_and_full_lists_all() {
    let files: Vec<(String, FileGraph)> = (0..10)
        .map(|n| {
            let path = format!("/p/app/Legacy2/B{n}.php");
            let class_name = format!("B{n}");
            let mut builder = class_builder(
                &path,
                &class_name,
                &[("first", None, 5), ("second", Some("private"), 9)],
            );
            resolved_call(
                &mut builder,
                &class_name,
                "first",
                &format!("App\\{class_name}::second"),
                6,
            );
            (path, builder.build())
        })
        .collect();
    let out = report_of(&files, false);
    assert_eq!(out.matches("dead branch (2): ").count(), 8, "{out}");
    assert!(out.contains("+2 dead branches (--full)\n"), "{out}");
    assert!(out.contains(" · 10 dead branches ("), "{out}");
    let full = report_of(&files, true);
    assert_eq!(full.matches("dead branch (2): ").count(), 10, "{full}");
    assert!(!full.contains("dead branches (--full)"), "{full}");
}

#[test]
fn branch_places_are_merged_per_file_under_the_common_folder() {
    let sites = |list: &[(&str, u32)]| -> Vec<(String, u32)> {
        list.iter()
            .map(|(rel, line)| ((*rel).to_owned(), *line))
            .collect()
    };
    assert_eq!(
        reach::places(&sites(&[("app/R/A.php", 10), ("app/R/A.php", 28)])),
        "app/R/A.php:10,28"
    );
    assert_eq!(
        reach::places(&sites(&[
            ("app/R/A.php", 10),
            ("app/R/Sub/B.php", 4),
            ("app/R/A.php", 7)
        ])),
        "app/R/{A.php:10,7, Sub/B.php:4}"
    );
    assert_eq!(
        reach::places(&sites(&[("app/A.php", 1), ("lib/B.php", 2)])),
        "app/A.php:1, lib/B.php:2"
    );
}

/// Egy Rust-fájl szabad függvényekkel: (név, láthatóság, sor, kind).
fn rs_file(path: &str, defs: &[(&str, &str, u32, &str)]) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    for (name, visibility, line, kind) in defs {
        let mut def = method(Some("m"), name, *line, &[]);
        def.visibility = Some((*visibility).to_owned());
        def.kind = Some((*kind).to_owned());
        builder.method(def);
    }
    (path.to_owned(), builder.build())
}

#[test]
fn rust_private_and_crate_items_without_callers_are_reported_the_rest_is_skipped() {
    let out = report_of(
        &[rs_file(
            "/p/src/a.rs",
            &[
                ("dead_private", "private", 3, "fn"),
                ("dead_crate", "pub(crate)", 6, "fn"),
                ("api", "pub", 9, "fn"),
                ("main", "private", 12, "fn"),
                ("a_test", "private", 15, "test"),
            ],
        )],
        false,
    );
    assert!(out.starts_with("unused in .: 2 high"), "{out}");
    assert!(
        out.contains("m::dead_private  src/a.rs:3  (high: private)"),
        "{out}"
    );
    assert!(
        out.contains("m::dead_crate  src/a.rs:6  (high: pub(crate))"),
        "{out}"
    );
    let rows = body(&out);
    for skipped in ["api", "main", "a_test"] {
        assert!(!rows.contains(skipped), "{out}");
    }
}

#[test]
fn rust_items_with_attributes_or_value_references_are_not_reported() {
    let dir = std::env::temp_dir().join(format!("cg_unused_rs_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.rs");
    std::fs::write(
        &path,
        "fn handler() {}\n#[no_mangle]\nfn exported() {}\nfn dead() {}\nfn run() { items.for_each(handler); }\n",
    )
    .unwrap();
    let path = path.to_string_lossy().into_owned();
    let out = report_of(
        &[rs_file(
            &path,
            &[
                ("handler", "private", 1, "fn"),
                ("exported", "private", 3, "fn"),
                ("dead", "private", 4, "fn"),
                ("run", "pub", 5, "fn"),
            ],
        )],
        false,
    );
    std::fs::remove_dir_all(&dir).ok();
    assert!(out.starts_with("unused in .: 1 high"), "{out}");
    assert!(body(&out).contains("m::dead  "), "{out}");
    assert!(!body(&out).contains("m::handler"), "{out}");
    assert!(!body(&out).contains("m::exported"), "{out}");
    // a kihagyottak a fejsorban, okkal
    assert!(
        out.lines().next().unwrap().contains("#[no_mangle]"),
        "{out}"
    );
}
