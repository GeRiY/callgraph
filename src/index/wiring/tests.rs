use super::*;
use crate::model::{Call, FileGraphBuilder};

fn graph(file: &str, namespace: &str) -> FileGraph {
    let mut graph = FileGraphBuilder::new(file).build();
    graph.namespace = Some(namespace.to_owned());
    graph
}

fn method(container: &str, name: &str, params: &[&str]) -> crate::model::Method {
    crate::model::Method {
        container: Some(container.to_owned()),
        name: name.to_owned(),
        line: 1,
        end_line: None,
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: None,
        params: params.iter().map(|p| (*p).to_owned()).collect(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

fn container(name: &str, line: u32) -> crate::model::Container {
    crate::model::Container {
        kind: "class".to_owned(),
        name: name.to_owned(),
        line,
        end_line: line + 5,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    }
}

#[test]
fn scope_chain_resolves_to_the_scope_method() {
    let mut model = graph("app/Models/Shelf.php", "App\\Models");
    model.containers.push(container("Shelf", 3));
    model.methods.push(method("Shelf", "scopeStocked", &[]));
    let mut ctl = graph("app/Http/ShelfController.php", "App\\Http");
    let at = |call: Call| call.at(15).within(Some("C".into()), Some("index".into()));
    ctl.calls
        .push(at(Call::new("static_call", "Shelf::query", "model_use")
            .resolved(Some("App\\Models\\Shelf::query".to_owned()))));
    let mut chained = Call::new("method_call", "stocked", "external_call");
    chained.on = Some("<expr>".to_owned());
    ctl.calls.push(at(chained.clone()));
    let wiring = PhpWiring::build(&[
        ("app/Models/Shelf.php", &model),
        ("app/Http/ShelfController.php", &ctl),
    ]);
    assert_eq!(
        wiring.scope_target("app/Http/ShelfController.php", &at(chained)),
        Some("App\\Models\\Shelf::scopeStocked".to_owned())
    );
}

#[test]
fn listener_is_paired_by_the_handle_type_hint() {
    let mut listener = graph("app/Listeners/Send.php", "App\\Listeners");
    listener.containers.push(container("Send", 3));
    listener
        .methods
        .push(method("Send", "handle", &["BookLoaned $event"]));
    listener.imports.insert(
        "BookLoaned".to_owned(),
        "App\\Events\\BookLoaned".to_owned(),
    );
    let mut desk = graph("app/Services/Desk.php", "App\\Services");
    desk.calls.push(
        Call::new("static_call", "BookLoaned::dispatch", "static_call")
            .resolved(Some("App\\Events\\BookLoaned::dispatch".to_owned()))
            .at(15)
            .within(Some("Desk".into()), Some("checkout".into())),
    );
    let wiring = PhpWiring::build(&[
        ("app/Listeners/Send.php", &listener),
        ("app/Services/Desk.php", &desk),
    ]);
    assert_eq!(wiring.listeners().len(), 1);
    let link = &wiring.links()[0];
    assert_eq!(link.target, "App\\Listeners\\Send::handle");
    assert_eq!((link.kind, link.line), (LinkKind::Event, 15));
}

/// A route-fájl gráfja: `Route::` hívások a megadott sorokban, a csoport `controller` hívása és `X::class`-a.
fn routes_graph() -> FileGraph {
    let mut routes = FileGraphBuilder::new("/p/routes/web.php").build();
    routes.imports.insert(
        "CardController".to_owned(),
        "App\\Http\\CardController".to_owned(),
    );
    routes.imports.insert(
        "ShelfController".to_owned(),
        "App\\Http\\ShelfController".to_owned(),
    );
    let top = |call: Call, line: u32| call.at(line).within(None, Some("__top__".into()));
    routes.calls.push(top(
        Call::new("static_call", "Route::controller", "framework_use"),
        5,
    ));
    let mut class = Call::new("class_ref", "CardController", "external_call")
        .resolved(Some("App\\Http\\CardController".to_owned()));
    class.handler = Some(true);
    routes.calls.push(top(class, 5));
    for line in [6, 7, 9] {
        routes.calls.push(top(
            Call::new("static_call", "Route::get", "framework_use"),
            line,
        ));
    }
    // a tömb-alakot a gráf már köti: `class_ref` a metódusra
    let mut bound = Call::new("class_ref", "ShelfController::index", "external_call")
        .resolved(Some("App\\Http\\ShelfController::index".to_owned()));
    bound.handler = Some(true);
    routes.calls.push(top(bound, 9));
    routes
}

const ROUTES: &str = "<?php\n\nuse App\\Http\\CardController;\nuse App\\Http\\ShelfController;\nRoute::controller(CardController::class)->group(function () {\n    Route::get('/cards', 'index')->name('cards.index');\n    Route::delete('/cards/{card}', 'destroy');\n});\nRoute::get('/shelves', [ShelfController::class, 'index']);\n";

fn controllers() -> FileGraph {
    let mut ctl = graph("/p/app/Http/Controllers.php", "App\\Http");
    ctl.containers.push(container("CardController", 3));
    ctl.containers.push(container("ShelfController", 20));
    ctl.methods.push(method("CardController", "index", &[]));
    ctl.methods.push(method("CardController", "destroy", &[]));
    ctl.methods.push(method("ShelfController", "index", &[]));
    ctl
}

#[test]
fn controller_group_route_links_to_the_controller_method() {
    let routes = routes_graph();
    let ctl = controllers();
    assert!(needs_route_scan(&routes));
    assert!(!needs_route_scan(&ctl));
    let php = [
        ("/p/routes/web.php", &routes),
        ("/p/app/Http/Controllers.php", &ctl),
    ];
    let classes = class_table(&php);
    let mut wiring = PhpWiring::default();
    wiring.route_links("/p/routes/web.php", &routes, ROUTES, &classes);
    let links: Vec<(u32, &str, &str)> = wiring
        .links()
        .iter()
        .map(|link| (link.line, link.caller.as_str(), link.target.as_str()))
        .collect();
    // a tömb-alakú route (9. sor) nem kap második élt
    assert_eq!(
        links,
        vec![
            (6, "__top__", "App\\Http\\CardController::index"),
            (7, "__top__", "App\\Http\\CardController::destroy"),
        ]
    );
    assert!(
        wiring
            .links()
            .iter()
            .all(|link| link.kind == LinkKind::Route)
    );
}

/// Egy Vue-komponens gráfja a Wayfinder-importokkal és a generált függvények hívásaival.
fn wayfinder_component() -> FileGraph {
    let mut vue = FileGraphBuilder::new("/p/resources/js/components/CardDialog.vue").build();
    let actions = "@/actions/App/Http/CardController";
    for (alias, full) in [
        ("storeCard", format!("{actions}::store")),
        ("CardController", actions.to_owned()),
        ("destroy", "@/routes/cards::destroy".to_owned()),
        ("login", "@/routes/login::store".to_owned()),
        ("useForm", "@inertiajs/vue3::useForm".to_owned()),
    ] {
        vue.imports.insert(alias.to_owned(), full);
    }
    let at = |target: &str, resolved: &str, line: u32| {
        Call::new("func_call", target, "package_use")
            .resolved(Some(resolved.to_owned()))
            .at(line)
            .within(Some("CardDialog".into()), Some("submit".into()))
    };
    let store = format!("{actions}::store");
    vue.calls.push(at("storeCard", &store, 12));
    // ugyanazon a soron a `.url` olvasása: egy link marad
    vue.calls
        .push(at("storeCard.url", &format!("{store}.url"), 12));
    vue.calls.push(at(
        "CardController.index",
        &format!("{actions}::CardController.index"),
        14,
    ));
    vue.calls.push(at("destroy", "@/routes/cards::destroy", 16));
    // csomag-route (nincs a projekt osztályai között) és nem Wayfinder-hívás: kimarad
    vue.calls.push(at("login", "@/routes/login::store", 18));
    vue.calls.push(at("useForm", "@inertiajs/vue3::useForm", 5));
    vue
}

const GENERATED_ROUTES: &str = "/**\n* @see \\App\\Http\\CardController::destroy\n* @route '/cards/{card}'\n*/\nexport const destroy = (args: number): RouteDefinition<'delete'> => ({\n    url: destroy.url(args),\n})\n\ndestroy.definition = {\n    methods: [\"delete\"],\n    url: '/cards/{card}',\n}\n";

const GENERATED_LOGIN: &str = "/**\n* @see \\Laravel\\Fortify\\LoginController::store\n* @route '/login'\n*/\nexport const store = (): RouteDefinition<'post'> => ({\n    url: store.url(),\n})\n";

#[test]
fn wayfinder_calls_link_the_component_to_the_controller_action() {
    let vue = wayfinder_component();
    let mut ctl = controllers();
    ctl.methods.push(method("CardController", "store", &[]));
    let php = [("/p/app/Http/Controllers.php", &ctl)];
    let classes = class_table(&php);
    let read = |file: &str| match file {
        "/p/resources/js/routes/cards/index.ts" => Some(GENERATED_ROUTES.to_owned()),
        "/p/resources/js/routes/login/index.ts" => Some(GENERATED_LOGIN.to_owned()),
        _ => None,
    };
    let mut wiring = PhpWiring::default();
    let mut generated = HashMap::new();
    let path = "/p/resources/js/components/CardDialog.vue";
    wiring.wayfinder_links(path, &vue, &classes, &mut generated, &read);
    let links: Vec<(u32, &str, &str)> = wiring
        .links()
        .iter()
        .map(|link| (link.line, link.caller.as_str(), link.target.as_str()))
        .collect();
    assert_eq!(
        links,
        vec![
            (12, "submit", "App\\Http\\CardController::store"),
            (14, "submit", "App\\Http\\CardController::index"),
            (16, "submit", "App\\Http\\CardController::destroy"),
        ]
    );
    assert!(wiring.links().iter().all(|link| {
        link.kind == LinkKind::Route
            && link.file == path
            && link.container.as_deref() == Some("CardDialog")
    }));
    // a generált fájl maga nem hívó
    let mut inside = PhpWiring::default();
    inside.wayfinder_links(
        "/p/resources/js/actions/App/Http/CardController.ts",
        &vue,
        &classes,
        &mut generated,
        &read,
    );
    assert!(inside.links().is_empty());
}

#[test]
fn wayfinder_links_need_a_known_controller_method() {
    let vue = wayfinder_component();
    let mut ctl = controllers();
    ctl.methods.retain(|m| m.name == "index");
    let php = [("/p/app/Http/Controllers.php", &ctl)];
    let classes = class_table(&php);
    let read = |_: &str| -> Option<String> { None };
    let mut wiring = PhpWiring::default();
    let mut generated = HashMap::new();
    wiring.wayfinder_links(
        "/p/resources/js/components/CardDialog.vue",
        &vue,
        &classes,
        &mut generated,
        &read,
    );
    let targets: Vec<&str> = wiring.links().iter().map(|l| l.target.as_str()).collect();
    assert_eq!(targets, vec!["App\\Http\\CardController::index"]);
}

#[test]
fn controller_group_route_without_the_method_is_not_linked() {
    let routes = routes_graph();
    let mut ctl = controllers();
    ctl.methods.retain(|m| m.name != "destroy");
    let php = [
        ("/p/routes/web.php", &routes),
        ("/p/app/Http/Controllers.php", &ctl),
    ];
    let classes = class_table(&php);
    let mut wiring = PhpWiring::default();
    wiring.route_links("/p/routes/web.php", &routes, ROUTES, &classes);
    assert_eq!(wiring.links().len(), 1);
    assert_eq!(wiring.links()[0].target, "App\\Http\\CardController::index");
}

fn string_lit(value: &str, line: u32, container: &str, caller: &str) -> crate::model::StringLit {
    crate::model::StringLit {
        inline: false,
        container: Some(container.to_owned()),
        caller: Some(caller.to_owned()),
        line,
        end_line: None,
        value: value.to_owned(),
    }
}

#[test]
fn string_named_events_link_the_dispatch_to_the_listener_method() {
    let mut audit = graph("app/Listeners/ArchiveAudit.php", "App\\Listeners");
    audit.containers.push(container("ArchiveAudit", 3));
    audit
        .methods
        .push(method("ArchiveAudit", "onArchived", &[]));
    audit.methods.push(method("ArchiveAudit", "tap", &[]));
    let mut provider = graph("app/Providers/EventServiceProvider.php", "App\\Providers");
    provider.imports.insert(
        "ArchiveAudit".to_owned(),
        "App\\Listeners\\ArchiveAudit".to_owned(),
    );
    let boot = |call: Call| {
        call.at(20)
            .within(Some("Provider".into()), Some("boot".into()))
    };
    provider.calls.push(boot(
        Call::new("static_call", "Event::listen", "static_call").resolved(Some(
            "Illuminate\\Support\\Facades\\Event::listen".to_owned(),
        )),
    ));
    // a PHP-elemző a `[L::class, 'm']` tömbből a `L::m` kezelőt is külön hivatkozásként adja
    provider.calls.push(boot(
        Call::new("class_ref", "ArchiveAudit::onArchived", "external_call")
            .resolved(Some("App\\Listeners\\ArchiveAudit::onArchived".to_owned())),
    ));
    provider.calls.push(boot(
        Call::new("class_ref", "ArchiveAudit", "external_call")
            .resolved(Some("App\\Listeners\\ArchiveAudit".to_owned())),
    ));
    provider
        .strings
        .push(string_lit("order.archived", 20, "Provider", "boot"));
    provider
        .strings
        .push(string_lit("onArchived", 20, "Provider", "boot"));
    // egy helyettesítős minta ugyanarra az osztályra, a `tap` metódussal
    let wild = |call: Call| {
        call.at(21)
            .within(Some("Provider".into()), Some("boot".into()))
    };
    provider.calls.push(wild(
        Call::new("static_call", "Event::listen", "static_call").resolved(Some(
            "Illuminate\\Support\\Facades\\Event::listen".to_owned(),
        )),
    ));
    provider.calls.push(wild(
        Call::new("class_ref", "ArchiveAudit", "external_call")
            .resolved(Some("App\\Listeners\\ArchiveAudit".to_owned())),
    ));
    provider
        .strings
        .push(string_lit("order.*", 21, "Provider", "boot"));
    provider
        .strings
        .push(string_lit("tap", 21, "Provider", "boot"));
    let mut action = graph("app/Actions/ArchiveAction.php", "App\\Actions");
    action.calls.push(
        Call::new("func_call", "event", "static_call")
            .at(9)
            .within(Some("ArchiveAction".into()), Some("handle".into())),
    );
    action
        .strings
        .push(string_lit("order.archived", 9, "ArchiveAction", "handle"));
    let wiring = PhpWiring::build(&[
        ("app/Listeners/ArchiveAudit.php", &audit),
        ("app/Providers/EventServiceProvider.php", &provider),
        ("app/Actions/ArchiveAction.php", &action),
    ]);
    let listeners = wiring.listeners();
    assert_eq!(listeners.len(), 2, "{listeners:?}");
    assert_eq!(
        listeners[0].registered,
        Some(("app/Providers/EventServiceProvider.php".to_owned(), 20))
    );
    let mut links: Vec<_> = wiring.links().iter().collect();
    links.sort_by_key(|l| l.target.clone());
    assert_eq!(links.len(), 2, "{links:?}");
    assert_eq!(links[0].target, "App\\Listeners\\ArchiveAudit::onArchived");
    assert_eq!(links[0].subject, "order.archived");
    assert_eq!(links[0].event_name.as_deref(), Some("order.archived"));
    assert_eq!((links[0].caller.as_str(), links[0].line), ("handle", 9));
    // a minta szerint illesztett: a figyelő mintája a `subject`, a kiváltott név az `event_name`
    assert_eq!(links[1].target, "App\\Listeners\\ArchiveAudit::tap");
    assert_eq!(links[1].subject, "order.*");
    assert_eq!(links[1].event_name.as_deref(), Some("order.archived"));
}

#[test]
fn glob_pattern_matching() {
    assert!(glob_matches("order.*", "order.archived"));
    assert!(glob_matches("*.archived", "order.archived"));
    assert!(glob_matches("a.*.c", "a.b.c"));
    assert!(!glob_matches("a.*.c", "a.c"));
    assert!(!glob_matches("order.*", "user.archived"));
    assert!(glob_matches("order.archived", "order.archived"));
    assert!(is_event_name("order.archived") && is_event_name("order.*"));
    assert!(!is_event_name("onArchived") && !is_event_name("App\\X"));
}

fn refund_route(verb: &str, uri: &str, method: &str, line: u32) -> Route {
    Route {
        name: None,
        verb: verb.to_owned(),
        uri: uri.to_owned(),
        action: Action::Controller {
            class: "App\\Http\\RefundController".to_owned(),
            method: method.to_owned(),
        },
        file: "routes/api.php".to_owned(),
        line,
        middleware: Vec::new(),
        page: None,
    }
}

/// A kliens-modul forrása és gráfja: soronként egy függvény egy axios-hívással.
const CLIENT: &str = "export const a = () => axios.post<Refund>('/api/refunds', {});\nexport const b = (id) => axios.post(`/api/refunds/${id}/cancel`);\nexport const c = () => axios.get('/api/refunds');\nexport const d = () => axios.post('/refunds');\nexport const e = () => axios.post('/api/refunds/5/retry');\n";

fn client_graph(path: &str) -> FileGraph {
    let mut client = FileGraphBuilder::new(path).build();
    for (line, (caller, verb)) in [
        ("a", "post"),
        ("b", "post"),
        ("c", "get"),
        ("d", "post"),
        ("e", "post"),
    ]
    .into_iter()
    .enumerate()
    {
        client.calls.push(
            Call::new("method_call", format!("axios.{verb}"), "http_call")
                .resolved(Some(format!("axios::axios.{verb}")))
                .at(line as u32 + 1)
                .within(Some("refunds".into()), Some(caller.into())),
        );
    }
    client
}

fn refund_classes() -> HashMap<String, ClassInfo> {
    let mut ctl = graph("/p/app/Http/RefundController.php", "App\\Http");
    ctl.containers.push(container("RefundController", 3));
    ctl.methods.push(method("RefundController", "store", &[]));
    ctl.methods.push(method("RefundController", "cancel", &[]));
    class_table(&[("/p/app/Http/RefundController.php", &ctl)])
}

/// (hívó, sor, cél, route-címke, route-sor, bizonytalan-e) a HTTP-linkekből.
fn http_summary(wiring: &PhpWiring) -> Vec<(&str, u32, &str, &str, u32, bool)> {
    wiring
        .http_links()
        .iter()
        .map(|http| {
            (
                http.link.caller.as_str(),
                http.link.line,
                http.link.target.as_str(),
                http.link.subject.as_str(),
                http.route_line,
                http.unsure,
            )
        })
        .collect()
}

#[test]
fn http_requests_link_the_client_function_to_the_route_action() {
    let path = "/p/resources/js/api/refunds.ts";
    let client = client_graph(path);
    let classes = refund_classes();
    let routes = [
        refund_route("POST", "/api/orders", "store", 6),
        refund_route("POST", "/api/refunds", "store", 8),
        refund_route("POST", "/api/refunds/{refund}/cancel", "cancel", 9),
        // a metódus nincs a projekt osztályában: nem link
        refund_route("POST", "/api/refunds/{refund}/retry", "retry", 10),
    ];
    let paths = HashMap::from([("routes/api.php".to_owned(), "/p/routes/api.php".to_owned())]);
    let read = |file: &str| (file == path).then(|| CLIENT.to_owned());
    let mut wiring = PhpWiring::default();
    wiring.http_links_of(&[(path, &client)], &routes, &paths, &classes, &read);
    let store = "App\\Http\\RefundController::store";
    let cancel = "App\\Http\\RefundController::cancel";
    assert_eq!(
        http_summary(&wiring),
        vec![
            // ige + teljes URI: biztos
            ("a", 1, store, "POST /api/refunds", 8, false),
            // sablon-literál a `{refund}` helyén: bizonytalan
            ("b", 2, cancel, "POST /api/refunds/{refund}/cancel", 9, true),
            // az `/api` előtag nélkül csak a vége egyezik: bizonytalan
            ("d", 4, store, "POST /api/refunds", 8, true),
        ]
    );
    // más ige (`GET /api/refunds`) nem link; a hívó-index csak a biztosat látja
    let certain: Vec<(&str, &str)> = wiring
        .links()
        .iter()
        .map(|link| (link.caller.as_str(), link.target.as_str()))
        .collect();
    assert_eq!(certain, vec![("a", store)]);
    assert!(wiring.links().iter().all(|link| {
        link.kind == LinkKind::Http
            && link.file == path
            && link.container.as_deref() == Some("refunds")
    }));
    assert!(
        wiring
            .http_links()
            .iter()
            .all(|http| http.route_file == "/p/routes/api.php")
    );
}

#[test]
fn http_requests_need_the_source_and_a_route_file_in_the_graph() {
    let path = "/p/resources/js/api/refunds.ts";
    let client = client_graph(path);
    let classes = refund_classes();
    let routes = [refund_route("POST", "/api/refunds", "store", 8)];
    let paths = HashMap::from([("routes/api.php".to_owned(), "/p/routes/api.php".to_owned())]);
    // a forrás nem olvasható: nincs miből kiolvasni a célt
    let mut unread = PhpWiring::default();
    unread.http_links_of(&[(path, &client)], &routes, &paths, &classes, &|_| None);
    assert!(unread.http_links().is_empty());
    // a route fájlja nincs a gráfban: nincs hová kötni
    let read = |_: &str| Some(CLIENT.to_owned());
    let mut loose = PhpWiring::default();
    loose.http_links_of(
        &[(path, &client)],
        &routes,
        &HashMap::new(),
        &classes,
        &read,
    );
    assert!(loose.http_links().is_empty() && loose.links().is_empty());
}

#[test]
fn the_routes_root_is_the_parent_of_the_routes_folder() {
    assert_eq!(routes_root("/p/routes/api.php"), Some("/p"));
    assert_eq!(routes_root("routes/web.php"), Some(""));
    assert_eq!(routes_root("C:\\p\\routes\\api\\v1.php"), Some("C:\\p"));
    assert_eq!(routes_root("/p/app/Http/Routes.php"), None);
    assert!(is_under("C:\\p\\resources\\js\\a.ts", "C:\\p"));
    assert!(is_under("/p/resources/js/a.ts", "/p"));
    assert!(!is_under("/project/resources/js/a.ts", "/p"));
    assert!(is_under("resources/js/a.ts", ""));
}
