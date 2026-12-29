//! A kockázat-nézet tesztjei: kézzel épített PHP-gráfok.

use super::authz::{self, AuthzReport, authz_call};
use super::mass_assign::{self, MassFinding, Why};
use crate::algo::CallGraph;
use crate::model::{
    Branch, Call, Container, ControlFlow, FileGraph, FileGraphBuilder, Method, Property,
};
use crate::packages::frameworks::laravel::{Action, Column, Model, ModelData, Route};

/// Egy PHP-fájl a névterével; a `done` adja a (út, gráf) párt.
struct Php(FileGraphBuilder, String);

impl Php {
    fn new(path: &str, namespace: &str) -> Self {
        let mut builder = FileGraphBuilder::new(path);
        builder.namespace_if_unset(Some(namespace.to_owned()));
        Self(builder, path.to_owned())
    }

    fn class(mut self, name: &str, extends: Option<&str>) -> Self {
        self.0.container(Container {
            kind: "class".to_owned(),
            name: name.to_owned(),
            line: 1,
            end_line: 99,
            is_abstract: None,
            is_final: None,
            extends: extends.map(|e| vec![e.to_owned()]),
            implements: None,
            traits: None,
            doc: None,
        });
        self
    }

    fn import(mut self, alias: &str, full: &str) -> Self {
        self.0.import(alias.to_owned(), full.to_owned());
        self
    }

    fn method(mut self, container: &str, name: &str, line: u32, params: &[&str]) -> Self {
        self.0.method(Method {
            container: Some(container.to_owned()),
            name: name.to_owned(),
            line,
            end_line: Some(line + 8),
            visibility: None,
            is_static: false,
            is_abstract: false,
            kind: None,
            params: params.iter().map(|p| (*p).to_owned()).collect(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        });
        self
    }

    fn property(
        mut self,
        container: &str,
        name: &str,
        ty: Option<&str>,
        default: Option<&str>,
    ) -> Self {
        self.0.property(Property {
            container: Some(container.to_owned()),
            name: name.to_owned(),
            line: 2,
            type_hint: ty.map(str::to_owned),
            visibility: "protected".to_owned(),
            is_static: false,
            readonly: false,
            doc: None,
            default: default.map(str::to_owned),
            js: false,
        });
        self
    }

    fn call(mut self, call: Call) -> Self {
        self.0.call(call);
        self
    }

    fn flow(mut self, container: &str, caller: &str, from: u32, to: u32) -> Self {
        self.0.control_flow(ControlFlow {
            container: Some(container.to_owned()),
            caller: Some(caller.to_owned()),
            kind: "if".to_owned(),
            line: from,
            cond: Some("$x".to_owned()),
            branches: vec![Branch {
                label: "then".to_owned(),
                start_line: from,
                end_line: to,
                fall_through: None,
            }],
        });
        self
    }

    fn done(self) -> (String, FileGraph) {
        (self.1, self.0.build())
    }
}

/// `Order::create($arg)` és társai statikus hívásként a `container::caller` metódusban.
fn stat(
    container: &str,
    caller: &str,
    line: u32,
    target: &str,
    resolved: &str,
    arg: Option<&str>,
) -> Call {
    Call::new("static_call", target, "model_use")
        .at(line)
        .within(Some(container.to_owned()), Some(caller.to_owned()))
        .resolved(Some(resolved.to_owned()))
        .with_args(arg.map(|a| vec![a.to_owned()]))
}

/// `$on->name($arg)` metódushívás.
fn inst(
    container: &str,
    caller: &str,
    line: u32,
    name: &str,
    on: &str,
    resolved: Option<&str>,
    arg: Option<&str>,
) -> Call {
    Call::new("method_call", name, "method_call")
        .at(line)
        .within(Some(container.to_owned()), Some(caller.to_owned()))
        .on(Some(on.to_owned()))
        .resolved(resolved.map(str::to_owned))
        .with_args(arg.map(|a| vec![a.to_owned()]))
}

fn model(class: &str, fillable: &[&str], guarded: &[&str]) -> Model {
    Model {
        class: class.to_owned(),
        file: "app/Models/X.php".to_owned(),
        table: "orders".to_owned(),
        fillable: fillable.iter().map(|s| (*s).to_owned()).collect(),
        guarded: guarded.iter().map(|s| (*s).to_owned()).collect(),
        hidden: Vec::new(),
        casts: Vec::new(),
        relations: Vec::new(),
    }
}

fn data(models: Vec<Model>) -> ModelData {
    ModelData {
        models,
        schema: Default::default(),
        duplicates: Vec::new(),
    }
}

fn column(name: &str) -> Column {
    Column {
        name: name.to_owned(),
        ty: "string".to_owned(),
        nullable: false,
        unique: false,
        fk: None,
        default: false,
    }
}

const ORDER: &str = "App\\Models\\Order";
const ORDER_CREATE: &str = "App\\Models\\Order::create";

fn mass(files: &[(String, FileGraph)], models: &ModelData, source: &str) -> Vec<MassFinding> {
    let facts: Vec<(&str, &FileGraph)> = files.iter().map(|(p, g)| (p.as_str(), g)).collect();
    mass_assign::scan(&facts, models, &|p| p.to_owned(), &|_| {
        Some(source.to_owned())
    })
}

/// Egy controller `store` metódusa a megadott hívásokkal.
fn controller(calls: Vec<Call>) -> (String, FileGraph) {
    let mut php = Php::new(
        "app/Http/Controllers/OrderController.php",
        "App\\Http\\Controllers",
    )
    .class("OrderController", None)
    .method("OrderController", "store", 10, &[]);
    for call in calls {
        php = php.call(call);
    }
    php.done()
}

fn store(line: u32, arg: &str) -> Call {
    stat(
        "OrderController",
        "store",
        line,
        "Order::create",
        ORDER_CREATE,
        Some(arg),
    )
}

#[test]
fn unfiltered_request_data_on_a_model_without_fillable_is_flagged() {
    let files = [controller(vec![store(12, "$request->all()")])];
    let found = mass(&files, &data(vec![model(ORDER, &[], &[])]), "");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].holder, "OrderController@store");
    assert_eq!(found[0].call, "Order::create($request->all())");
    assert_eq!(found[0].line, 12);
    assert_eq!(found[0].why, Why::NoFillable);
    assert!(!found[0].guess);
}

#[test]
fn every_unfiltered_request_form_counts_and_the_filtered_ones_do_not() {
    for bad in [
        "$request->all()",
        "request()->all()",
        "$request->input()",
        "$request->except(['id'])",
        "Request::all()",
        "$this->request->all()",
        "array_merge($request->all(), ['a' => 1])",
    ] {
        let files = [controller(vec![store(12, bad)])];
        let found = mass(&files, &data(vec![model(ORDER, &[], &[])]), "");
        assert_eq!(found.len(), 1, "{bad}");
    }
    for good in [
        "$request->validated()",
        "$request->safe()->only(['a'])",
        "$request->only(['a', 'b'])",
        "$request->input('name')",
        "['name' => $request->name]",
        "$collection->all()",
        "$data",
    ] {
        let files = [controller(vec![store(12, good)])];
        let found = mass(&files, &data(vec![model(ORDER, &[], &[])]), "");
        assert!(found.is_empty(), "{good}: {found:?}");
    }
}

#[test]
fn a_fillable_or_guarded_list_makes_the_model_safe_and_an_empty_guarded_does_not() {
    let files = [controller(vec![store(12, "$request->all()")])];
    for safe in [
        model(ORDER, &["name"], &[]),
        model(ORDER, &[], &["*"]),
        model(ORDER, &[], &["id"]),
    ] {
        assert!(mass(&files, &data(vec![safe]), "").is_empty());
    }
    // `$guarded = []` és a hiányzó `$fillable` ugyanaz
    assert_eq!(
        mass(&files, &data(vec![model(ORDER, &[], &[])]), "").len(),
        1
    );
}

#[test]
fn properties_attributes_and_ancestors_protect_the_model() {
    // a `$fillable` deklarálva van, de a szöveg-elemző nem olvasta ki (a Model-ben üres)
    let declared = Php::new("app/Models/Order.php", "App\\Models")
        .class("Order", Some("Model"))
        .property("Order", "fillable", None, Some("self::FIELDS"))
        .done();
    let files = [controller(vec![store(12, "$request->all()")]), declared];
    assert!(mass(&files, &data(vec![model(ORDER, &[], &[])]), "").is_empty());
    // `$guarded = []` deklarálva: védelem nélkül
    let open = Php::new("app/Models/Order.php", "App\\Models")
        .class("Order", Some("Model"))
        .property("Order", "guarded", None, Some("[]"))
        .done();
    let files = [controller(vec![store(12, "$request->all()")]), open];
    assert_eq!(
        mass(&files, &data(vec![model(ORDER, &[], &[])]), "").len(),
        1
    );
    // az ős modell `$fillable`-je
    let base = Php::new("app/Models/Base.php", "App\\Models")
        .class("Base", Some("Model"))
        .done();
    let order = Php::new("app/Models/Order.php", "App\\Models")
        .class("Order", Some("Base"))
        .done();
    let files = [controller(vec![store(12, "$request->all()")]), base, order];
    let models = data(vec![
        model("App\\Models\\Base", &["name"], &[]),
        model(ORDER, &[], &[]),
    ]);
    assert!(mass(&files, &models, "").is_empty());
}

#[test]
fn the_receiver_must_resolve_to_an_eloquent_model() {
    let files = [controller(vec![
        stat(
            "OrderController",
            "store",
            11,
            "Http::create",
            "Illuminate\\Support\\Facades\\Http::create",
            Some("$request->all()"),
        ),
        inst(
            "OrderController",
            "store",
            12,
            "create",
            "$collection",
            None,
            Some("$request->all()"),
        ),
        inst(
            "OrderController",
            "store",
            13,
            "create",
            "<expr>",
            None,
            Some("$request->all()"),
        ),
    ])];
    assert!(mass(&files, &data(vec![model(ORDER, &[], &[])]), "").is_empty());
}

#[test]
fn typed_variables_and_constructor_properties_resolve_to_the_model() {
    let files = [controller(vec![inst(
        "OrderController",
        "store",
        12,
        "fill",
        "$order",
        Some("App\\Models\\Order::fill"),
        Some("$request->all()"),
    )])];
    let found = mass(&files, &data(vec![model(ORDER, &[], &[])]), "");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].call, "$order->fill($request->all())");
    // `$this->orders->create(..)`: a property típusa (importált rövid név)
    let repo = Php::new("app/Repos/OrderRepo.php", "App\\Repos")
        .class("OrderRepo", None)
        .import("Order", ORDER)
        .property("OrderRepo", "orders", Some("Order"), None)
        .method("OrderRepo", "save", 10, &[])
        .call(inst(
            "OrderRepo",
            "save",
            12,
            "create",
            "this->orders",
            None,
            Some("$request->all()"),
        ))
        .done();
    let found = mass(&[repo], &data(vec![model(ORDER, &[], &[])]), "");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].call, "$this->orders->create($request->all())");
}

#[test]
fn a_local_variable_assigned_from_request_data_is_followed() {
    let source = "<?php\nclass C {\n function store(Request $request) {\n  $data = $request->all();\n  Order::create($data);\n }\n}\n";
    let files = [Php::new("app/Http/Controllers/C.php", "App")
        .class("OrderController", None)
        .method("OrderController", "store", 3, &[])
        .call(stat(
            "OrderController",
            "store",
            5,
            "Order::create",
            ORDER_CREATE,
            Some("$data"),
        ))
        .done()];
    let found = mass(&files, &data(vec![model(ORDER, &[], &[])]), source);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].call, "Order::create($data←$request->all())");
    // az utolsó értékadás dönt: szűrt érték, vagy szűrés önmagán
    for safe in [
        "$data = $request->all();\n  $data = $request->validated();",
        "$data = $request->all();\n  $data = Arr::only($data, ['a']);",
        "$data = $request->validated();",
        "$other = $request->all();",
    ] {
        let source = format!(
            "<?php\nclass C {{\n function store(Request $request) {{\n  {safe}\n  Order::create($data);\n }}\n}}\n"
        );
        assert!(
            mass(&files, &data(vec![model(ORDER, &[], &[])]), &source).is_empty(),
            "{safe}"
        );
    }
    // a változó marad szűretlen, ha csak kiegészítik
    let source = "<?php\nclass C {\n function store(Request $request) {\n  $data = $request->all();\n  $data = array_merge($data, ['x' => 1]);\n  Order::create($data);\n }\n}\n";
    let found = mass(&files, &data(vec![model(ORDER, &[], &[])]), source);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn force_calls_bypass_the_fillable_list_and_unguard_makes_it_a_guess() {
    let files = [controller(vec![stat(
        "OrderController",
        "store",
        12,
        "Order::forceCreate",
        "App\\Models\\Order::forceCreate",
        Some("$request->all()"),
    )])];
    let found = mass(&files, &data(vec![model(ORDER, &["name"], &[])]), "");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].why, Why::Forced);
    // `Model::unguard()` a projektben: a fillable-es modell is bizonytalan találat
    let boot = Php::new("app/Providers/AppServiceProvider.php", "App\\Providers")
        .class("AppServiceProvider", None)
        .method("AppServiceProvider", "boot", 5, &[])
        .call(
            Call::new("static_call", "Model::unguard", "static_call")
                .at(6)
                .within(
                    Some("AppServiceProvider".to_owned()),
                    Some("boot".to_owned()),
                )
                .resolved(Some(
                    "Illuminate\\Database\\Eloquent\\Model::unguard".to_owned(),
                )),
        )
        .done();
    let files = [controller(vec![store(12, "$request->all()")]), boot];
    let found = mass(&files, &data(vec![model(ORDER, &["name"], &[])]), "");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].guess);
    assert_eq!(found[0].why, Why::Unguarded);
}

#[test]
fn tests_factories_and_seeders_are_skipped() {
    for path in [
        "tests/Feature/OrderTest.php",
        "database/seeders/OrderSeeder.php",
        "database/factories/OrderFactory.php",
    ] {
        let files = [Php::new(path, "App")
            .class("OrderController", None)
            .method("OrderController", "store", 10, &[])
            .call(store(12, "$request->all()"))
            .done()];
        assert!(
            mass(&files, &data(vec![model(ORDER, &[], &[])]), "").is_empty(),
            "{path}"
        );
    }
}

#[test]
fn sensitive_columns_of_the_table_are_listed_up_to_three() {
    let files = [controller(vec![store(12, "$request->all()")])];
    let mut models = data(vec![model(ORDER, &[], &[])]);
    models.schema.insert(
        "orders".to_owned(),
        ["name", "is_admin", "role", "super_admin", "password"]
            .iter()
            .map(|n| column(n))
            .collect(),
    );
    let found = mass(&files, &models, "");
    assert_eq!(found[0].sensitive, ["is_admin", "role", "super_admin"]);
}

// ---------------------------------------------------------------- jogosultság

const CONTROLLER: &str = "App\\Http\\Controllers\\OrderController";

fn route(verb: &str, middleware: &[&str], method: &str) -> Route {
    Route {
        name: Some("orders.store".to_owned()),
        verb: verb.to_owned(),
        uri: "/orders".to_owned(),
        action: Action::Controller {
            class: CONTROLLER.to_owned(),
            method: method.to_owned(),
        },
        file: "routes/web.php".to_owned(),
        line: 3,
        middleware: middleware.iter().map(|m| (*m).to_owned()).collect(),
        page: None,
    }
}

fn authorize(line: u32) -> Call {
    inst(
        "OrderController",
        "store",
        line,
        "authorize",
        "this",
        None,
        Some("'create'"),
    )
}

fn create(line: u32) -> Call {
    stat(
        "OrderController",
        "store",
        line,
        "Order::create",
        ORDER_CREATE,
        Some("[]"),
    )
}

fn place(line: u32) -> Call {
    stat(
        "OrderController",
        "store",
        line,
        "OrderService::place",
        "App\\Services\\OrderService::place",
        None,
    )
}

/// Az `OrderService::place`: a megadott hívásokkal.
fn service(calls: Vec<Call>) -> (String, FileGraph) {
    let mut php = Php::new("app/Services/OrderService.php", "App\\Services")
        .class("OrderService", None)
        .method("OrderService", "place", 5, &[]);
    for call in calls {
        php = php.call(call);
    }
    php.done()
}

fn guard(call: Call) -> Call {
    let mut call = call;
    call.container = Some("OrderService".to_owned());
    call.caller = Some("place".to_owned());
    call
}

fn scan(files: &[(String, FileGraph)], routes: &[Route], texts: &[(&str, &str)]) -> AuthzReport {
    let graph = CallGraph::build(files.iter().map(|(p, g)| (p.as_str(), g)));
    let facts: Vec<(&str, &FileGraph)> = files.iter().map(|(p, g)| (p.as_str(), g)).collect();
    let read = |path: &str| {
        texts
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, t)| (*t).to_owned())
    };
    authz::scan(&graph, &facts, routes, &read)
}

#[test]
fn a_writing_route_without_any_authorization_is_a_finding() {
    let files = [controller(vec![create(12)])];
    let report = scan(
        &files,
        &[route("POST", &["auth", "verified"], "store")],
        &[],
    );
    assert_eq!(report.findings.len(), 1, "{report:?}");
    let finding = &report.findings[0];
    assert_eq!(
        (finding.verb.as_str(), finding.uri.as_str()),
        ("POST", "/orders")
    );
    assert_eq!(finding.action, "OrderController@store");
    assert_eq!(finding.write, "Order::create");
    // az auth / verified csak azonosítás: a találat biztos
    assert!(!finding.partial && !finding.guess);
    assert_eq!(report.checked, 1);
}

#[test]
fn a_relation_create_without_authorization_is_a_finding() {
    // `Auth::user()->account->contacts()->create([...])`: a lánc `HasMany::create`-re oldódik (db write)
    let relation_create = inst(
        "OrderController",
        "store",
        12,
        "create",
        "Auth::user()->account->contacts()",
        Some("Illuminate\\Database\\Eloquent\\Relations\\HasMany::create"),
        Some("[]"),
    );
    let files = [controller(vec![relation_create])];
    let report = scan(&files, &[route("POST", &["auth"], "store")], &[]);
    assert_eq!(report.findings.len(), 1, "{report:?}");
    assert_eq!(report.findings[0].action, "OrderController@store");
    assert_eq!(report.checked, 1);
}

#[test]
fn get_routes_and_routes_without_a_db_write_are_ignored() {
    let files = [controller(vec![create(12)])];
    assert!(
        scan(&files, &[route("GET", &[], "store")], &[])
            .findings
            .is_empty()
    );
    let silent = [controller(vec![inst(
        "OrderController",
        "store",
        12,
        "touch",
        "$x",
        None,
        None,
    )])];
    assert!(
        scan(&silent, &[route("POST", &[], "store")], &[])
            .findings
            .is_empty()
    );
}

#[test]
fn route_middleware_with_a_guard_authorizes() {
    let files = [controller(vec![create(12)])];
    for guard in [
        "can:create,App\\Models\\Order",
        "permission:orders.create",
        "role:admin",
        "ability:orders",
        "abilities:a,b",
    ] {
        let report = scan(&files, &[route("POST", &["auth", guard], "store")], &[]);
        assert!(report.findings.is_empty(), "{guard}");
    }
    // ismeretlen, egyedi middleware: a találat bizonytalan
    let report = scan(&files, &[route("DELETE", &["auth", "admin"], "store")], &[]);
    assert_eq!(report.findings.len(), 1);
    assert!(report.findings[0].guess);
}

#[test]
fn an_authorize_call_in_the_action_authorizes() {
    let files = [controller(vec![authorize(11), create(12)])];
    assert!(
        scan(&files, &[route("PUT|PATCH", &["auth"], "store")], &[])
            .findings
            .is_empty()
    );
}

#[test]
fn an_authorize_call_in_a_service_every_path_crosses_authorizes() {
    let files = [
        controller(vec![place(11)]),
        service(vec![
            guard(stat(
                "OrderController",
                "store",
                6,
                "Gate::authorize",
                "Illuminate\\Support\\Facades\\Gate::authorize",
                Some("'create'"),
            )),
            guard(create(7)),
        ]),
    ];
    let report = scan(&files, &[route("POST", &["auth"], "store")], &[]);
    assert!(report.findings.is_empty(), "{report:?}");
    // ugyanez ellenőrzés nélkül: a találat a service-ben lévő írást nevezi meg
    let files = [controller(vec![place(11)]), service(vec![guard(create(7))])];
    let report = scan(&files, &[route("POST", &["auth"], "store")], &[]);
    assert_eq!(report.findings.len(), 1, "{report:?}");
    assert_eq!(
        report.findings[0].write,
        "Order::create (OrderService::place)"
    );
}

#[test]
fn authorization_on_one_branch_only_is_partial() {
    // az `if` ágban van az ellenőrzés, az írás az ág után
    let branch = Php::new(
        "app/Http/Controllers/OrderController.php",
        "App\\Http\\Controllers",
    )
    .class("OrderController", None)
    .method("OrderController", "store", 10, &[])
    .call(authorize(12))
    .call(create(15))
    .flow("OrderController", "store", 11, 13)
    .done();
    let report = scan(&[branch], &[route("POST", &["auth"], "store")], &[]);
    assert_eq!(report.findings.len(), 1, "{report:?}");
    assert!(report.findings[0].partial);
    // egy ágban hívott, ellenőrző service: az írás a kötelező pontokon kívül védett
    let files = [
        Php::new(
            "app/Http/Controllers/OrderController.php",
            "App\\Http\\Controllers",
        )
        .class("OrderController", None)
        .method("OrderController", "store", 10, &[])
        .call(place(12))
        .call(create(15))
        .flow("OrderController", "store", 11, 13)
        .done(),
        service(vec![guard(authorize(6))]),
    ];
    let report = scan(&files, &[route("POST", &["auth"], "store")], &[]);
    assert_eq!(report.findings.len(), 1, "{report:?}");
    assert!(report.findings[0].partial);
}

#[test]
fn a_form_request_authorize_that_is_not_just_true_authorizes() {
    let request_path = "app/Http/Requests/StoreOrderRequest.php";
    let request = Php::new(request_path, "App\\Http\\Requests")
        .class("StoreOrderRequest", Some("FormRequest"))
        .method("StoreOrderRequest", "authorize", 3, &[])
        .done();
    let controller_file = Php::new(
        "app/Http/Controllers/OrderController.php",
        "App\\Http\\Controllers",
    )
    .class("OrderController", None)
    .import(
        "StoreOrderRequest",
        "App\\Http\\Requests\\StoreOrderRequest",
    )
    .method(
        "OrderController",
        "store",
        10,
        &["StoreOrderRequest $request"],
    )
    .call(create(12))
    .done();
    let files = [controller_file, request];
    let trivial = "<?php\nclass StoreOrderRequest {\n public function authorize(): bool\n {\n  // everyone\n  return true;\n }\n}\n";
    let routes = [route("POST", &["auth"], "store")];
    assert_eq!(
        scan(&files, &routes, &[(request_path, trivial)])
            .findings
            .len(),
        1
    );
    let real = "<?php\nclass StoreOrderRequest {\n public function authorize(): bool\n {\n  return $this->user()->can('create', Order::class);\n }\n}\n";
    assert!(
        scan(&files, &routes, &[(request_path, real)])
            .findings
            .is_empty()
    );
}

#[test]
fn a_constructor_authorize_resource_or_can_middleware_covers_the_controller() {
    for call in [
        inst(
            "OrderController",
            "__construct",
            6,
            "authorizeResource",
            "this",
            None,
            Some("Order::class"),
        ),
        inst(
            "OrderController",
            "__construct",
            6,
            "middleware",
            "this",
            None,
            Some("'can:create,order'"),
        ),
    ] {
        let files = [Php::new(
            "app/Http/Controllers/OrderController.php",
            "App\\Http\\Controllers",
        )
        .class("OrderController", None)
        .method("OrderController", "__construct", 5, &[])
        .method("OrderController", "store", 10, &[])
        .call(call)
        .call(create(12))
        .done()];
        assert!(
            scan(&files, &[route("POST", &["auth"], "store")], &[])
                .findings
                .is_empty()
        );
    }
}

#[test]
fn the_classifier_knows_the_authorization_calls() {
    let yes = [
        inst("C", "m", 1, "authorize", "this", None, None),
        inst("C", "m", 1, "authorizeForUser", "this", None, None),
        stat(
            "C",
            "m",
            1,
            "Gate::allows",
            "Illuminate\\Support\\Facades\\Gate::allows",
            None,
        ),
        stat(
            "C",
            "m",
            1,
            "Gate::check",
            "Illuminate\\Support\\Facades\\Gate::check",
            None,
        ),
        inst("C", "m", 1, "can", "$user", None, None),
        inst("C", "m", 1, "cannot", "<expr>ret:@auth::user", None, None),
        inst("C", "m", 1, "cant", "this->user", None, None),
        Call::new("func_call", "abort_unless", "func_call")
            .with_args(Some(vec!["$user->can('x')".to_owned()])),
        Call::new("func_call", "abort_if", "func_call")
            .with_args(Some(vec!["Gate::denies('x')".to_owned()])),
    ];
    for call in &yes {
        assert!(authz_call(call), "{call:?}");
    }
    let no = [
        inst("C", "m", 1, "can", "$cache", None, None),
        inst("C", "m", 1, "authorize", "$other", None, None),
        stat(
            "C",
            "m",
            1,
            "Gate::define",
            "Illuminate\\Support\\Facades\\Gate::define",
            None,
        ),
        Call::new("func_call", "abort_if", "func_call")
            .with_args(Some(vec!["$x === 1".to_owned()])),
    ];
    for call in &no {
        assert!(!authz_call(call), "{call:?}");
    }
}

#[test]
fn an_authorize_call_in_an_arrow_function_belongs_to_the_action() {
    // `$items->each(fn ($item) => $this->authorize('own', $item))`
    let mut inner = authorize(11);
    inner.caller = Some("store.{closure@11}".to_owned());
    let files = [controller(vec![inner, create(12)])];
    let report = scan(&files, &[route("POST", &["auth"], "store")], &[]);
    assert!(report.findings.is_empty(), "{report:?}");
    assert_eq!(report.checked, 1);
}

// ---------------------------------------------------------------- saját hatókör és nyilvános route

const PROFILE: &str = "app/Http/Controllers/OrderController.php";
const SERVICE: &str = "app/Services/OrderService.php";

/// A controller `store($param)` + a `$on->verb()` írás a forrásszöveggel együtt (a 12. sorban).
fn write_in_action(param: &str, on: &str, verb: &str, middleware: &[&str]) -> AuthzReport {
    let files = [Php::new(PROFILE, "App\\Http\\Controllers")
        .class("OrderController", None)
        .method("OrderController", "store", 10, &[param])
        .call(inst(
            "OrderController",
            "store",
            12,
            verb,
            on,
            Some("App\\Models\\Order::save"),
            None,
        ))
        .done()];
    let text = format!(
        "{}public function store({param})\n{{\n    {on}->{verb}();\n}}\n",
        "\n".repeat(9)
    );
    scan(
        &files,
        &[route("PUT", middleware, "store")],
        &[(PROFILE, &text)],
    )
}

#[test]
fn saving_the_current_user_is_self_scoped() {
    for (param, on) in [
        ("Authenticatable $user", "$user"),
        ("Request $request", "$request->user()"),
        ("Request $request", "auth()->user()"),
    ] {
        let report = write_in_action(param, on, "save", &["auth"]);
        assert!(report.findings.is_empty(), "{on}: {report:?}");
        assert!(
            report.skipped.len() == 1 && !report.skipped[0].public,
            "{on}: {report:?}"
        );
    }
}

#[test]
fn saving_a_route_bound_model_is_a_certain_finding() {
    let report = write_in_action("User $user", "$user", "save", &["auth"]);
    assert_eq!(report.findings.len(), 1, "{report:?}");
    assert!(!report.findings[0].guess);
    assert!(report.skipped.is_empty());
}

#[test]
fn an_instance_of_unknown_origin_is_a_guess() {
    let report = write_in_action("Request $request", "$order", "save", &["auth"]);
    assert_eq!(report.findings.len(), 1, "{report:?}");
    assert!(report.findings[0].guess);
}

#[test]
fn a_guest_route_is_public_and_a_signed_route_is_guarded() {
    let guest = write_in_action("User $user", "$user", "save", &["api", "throttle:10,1"]);
    assert!(guest.findings.is_empty(), "{guest:?}");
    assert!(
        guest.skipped.len() == 1 && guest.skipped[0].public,
        "{guest:?}"
    );
    let signed = write_in_action("User $user", "$user", "save", &["signed:relative"]);
    assert!(
        signed.findings.is_empty() && signed.skipped.is_empty(),
        "{signed:?}"
    );
}

#[test]
fn a_relation_create_on_the_user_passed_to_a_service_is_self_scoped() {
    let call = stat(
        "OrderController",
        "store",
        12,
        "OrderService::place",
        "App\\Services\\OrderService::place",
        Some("$user"),
    );
    let files = [
        Php::new(PROFILE, "App\\Http\\Controllers")
            .class("OrderController", None)
            .method("OrderController", "store", 10, &["Authenticatable $user"])
            .call(call)
            .done(),
        Php::new(SERVICE, "App\\Services")
            .class("OrderService", None)
            .method("OrderService", "place", 5, &["User $owner"])
            .call(inst(
                "OrderService",
                "place",
                7,
                "create",
                "$owner->orders()",
                Some("Illuminate\\Database\\Eloquent\\Relations\\HasMany::create"),
                None,
            ))
            .done(),
    ];
    let service = format!(
        "{}function place(User $owner)\n{{\n    return $owner\n        ->orders()->create([]);\n}}\n",
        "\n".repeat(4)
    );
    let report = scan(
        &files,
        &[route("POST", &["auth"], "store")],
        &[(SERVICE, &service)],
    );
    assert!(report.findings.is_empty(), "{report:?}");
    assert_eq!(report.skipped.len(), 1, "{report:?}");
}
