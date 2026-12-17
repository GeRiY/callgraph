use super::super::routes::Action;
use super::*;
use crate::model::FileGraphBuilder;

fn route(verb: &str, uri: &str, name: Option<&str>) -> Route {
    Route {
        name: name.map(str::to_owned),
        verb: verb.to_owned(),
        uri: uri.to_owned(),
        action: Action::Closure,
        file: "routes/api.php".to_owned(),
        line: 1,
        middleware: Vec::new(),
        page: None,
    }
}

fn call(kind: &str, target: &str, category: &str, resolved: Option<&str>, line: u32) -> Call {
    Call::new(kind, target, category)
        .at(line)
        .within(Some("api".to_owned()), Some("send".to_owned()))
        .resolved(resolved.map(str::to_owned))
}

/// A forrás soraihoz egy-egy hívás: (fajta, cél, kategória, feloldott cél).
fn requests(lines: &[(&str, &str, &str, &str, Option<&str>)]) -> Vec<ClientRequest> {
    let mut builder = FileGraphBuilder::new("/p/resources/js/api.ts");
    let mut text = String::new();
    for (at, (source, kind, target, category, resolved)) in lines.iter().enumerate() {
        text.push_str(source);
        text.push('\n');
        builder.call(call(kind, target, category, *resolved, at as u32 + 1));
    }
    ClientRequest::scan("/p/resources/js/api.ts", &builder.build(), &text)
}

fn summary(found: &[ClientRequest]) -> Vec<(u32, &str, &str, bool, bool)> {
    found
        .iter()
        .map(|r| {
            (
                r.line,
                r.verb.as_str(),
                r.target.as_str(),
                r.named,
                r.templated,
            )
        })
        .collect()
}

const AXIOS: Option<&str> = Some("axios::axios.post");
const INERTIA: Option<&str> = Some("@inertiajs/vue3::router.post");

#[test]
fn client_calls_become_requests_with_verb_and_target() {
    let found = requests(&[
        (
            "const { data } = await axios.post<Refund>('/api/refunds', { amount });",
            "method_call",
            "axios.post",
            "http_call",
            AXIOS,
        ),
        (
            "await fetch('/api/orders?page=2');",
            "func_call",
            "fetch",
            "native_js",
            None,
        ),
        (
            "await fetch(`/api/orders/${id}`, { method: 'DELETE' });",
            "func_call",
            "fetch",
            "native_js",
            None,
        ),
        (
            "form.post(route('orders.store'));",
            "method_call",
            "form.post",
            "inertia",
            Some("@inertiajs/vue3::useForm().post"),
        ),
        (
            "router.visit('/orders', { method: 'post' });",
            "method_call",
            "router.visit",
            "inertia",
            Some("@inertiajs/vue3::router.visit"),
        ),
        (
            "axios({ method: 'put', url: '/api/orders/5' });",
            "func_call",
            "axios",
            "http_call",
            Some("axios::axios"),
        ),
        (
            "api.delete('/orders/' + id);",
            "method_call",
            "api.delete",
            "module_use",
            Some("resources/js/http.ts::api.delete"),
        ),
    ]);
    assert_eq!(
        summary(&found),
        vec![
            (1, "POST", "/api/refunds", false, false),
            (2, "GET", "/api/orders", false, false),
            (3, "DELETE", "/api/orders/{}", false, true),
            (4, "POST", "orders.store", true, false),
            (5, "POST", "/orders", false, false),
            (6, "PUT", "/api/orders/5", false, false),
            (7, "DELETE", "/orders/{}", false, true),
        ]
    );
    assert!(found.iter().all(|r| !r.unsure));
}

#[test]
fn non_literal_targets_and_other_receivers_are_not_requests() {
    let found = requests(&[
        // változó cél, abszolút URL, változó ige, nem kliens fogadó
        (
            "await axios.post(url, data);",
            "method_call",
            "axios.post",
            "http_call",
            AXIOS,
        ),
        (
            "await axios.post('https://example.test/api/refunds');",
            "method_call",
            "axios.post",
            "http_call",
            AXIOS,
        ),
        (
            "await fetch('/api/orders', { method });",
            "func_call",
            "fetch",
            "native_js",
            None,
        ),
        (
            "cache.get('/api/orders');",
            "method_call",
            "cache.get",
            "external_call",
            None,
        ),
        (
            "router.post(buildUrl('/a'), '/b');",
            "method_call",
            "router.post",
            "inertia",
            INERTIA,
        ),
    ]);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn fetch_with_variable_options_is_an_unsure_get() {
    let found = requests(&[(
        "await fetch('/api/orders', options);",
        "func_call",
        "fetch",
        "native_js",
        None,
    )]);
    assert_eq!(
        summary(&found),
        vec![(1, "GET", "/api/orders", false, false)]
    );
    assert!(found[0].unsure);
}

fn request(verb: &str, target: &str) -> ClientRequest {
    ClientRequest {
        container: None,
        caller: None,
        line: 1,
        verb: verb.to_owned(),
        target: target.to_owned(),
        named: false,
        templated: target.contains(HOLE),
        unsure: false,
    }
}

fn matched<'r>(request: &ClientRequest, routes: &'r [Route]) -> Vec<(&'r str, &'r str, bool)> {
    request
        .routes(routes)
        .into_iter()
        .map(|(route, sure)| (route.verb.as_str(), route.uri.as_str(), sure))
        .collect()
}

#[test]
fn verb_and_full_uri_agreement_is_certain() {
    let routes = [
        route("POST", "/api/orders", None),
        route("POST", "/api/refunds", None),
        route("GET", "/api/refunds", None),
        route("PUT|PATCH", "/api/orders/{order}", None),
        route("GET", "/api/orders/export", None),
        route("GET", "/api/orders/{order}", None),
    ];
    assert_eq!(
        matched(&request("POST", "/api/refunds"), &routes),
        vec![("POST", "/api/refunds", true)]
    );
    // literál szegmens a `{param}` helyén; a szó szerinti route megelőzi a paraméterest
    assert_eq!(
        matched(&request("PATCH", "/api/orders/5/"), &routes),
        vec![("PUT|PATCH", "/api/orders/{order}", true)]
    );
    assert_eq!(
        matched(&request("GET", "/api/orders/export"), &routes),
        vec![("GET", "/api/orders/export", true)]
    );
    // más ige, más URI: nincs egyezés
    assert!(matched(&request("DELETE", "/api/refunds"), &routes).is_empty());
    assert!(matched(&request("POST", "/api/refund"), &routes).is_empty());
}

#[test]
fn look_alikes_are_uncertain_or_no_match() {
    let routes = [
        route("POST", "/api/refunds", None),
        route("POST", "/orders/{order}/cancel", None),
        route("GET", "/admin/users", None),
        route("GET", "/api/users", None),
    ];
    // az `/api` előtag nélkül: csak a vége egyezik
    assert_eq!(
        matched(&request("POST", "/refunds"), &routes),
        vec![("POST", "/api/refunds", false)]
    );
    // sablon-literál a `{param}` helyén
    assert_eq!(
        matched(&request("POST", "/orders/{}/cancel"), &routes),
        vec![("POST", "/orders/{order}/cancel", false)]
    );
    // sablon egy literál szegmens helyén: nem egyezés
    assert!(matched(&request("POST", "/{}/refunds"), &routes).is_empty());
    // az előtag-eltérés két jelölttel semmit nem mond
    assert!(matched(&request("GET", "/users"), &routes).is_empty());
}

#[test]
fn a_route_name_needs_the_same_verb() {
    let routes = [
        route("GET", "/orders", Some("orders.index")),
        route("POST", "/orders", Some("orders.store")),
    ];
    let mut named = request("POST", "orders.store");
    named.named = true;
    assert_eq!(matched(&named, &routes), vec![("POST", "/orders", true)]);
    named.target = "orders.index".to_owned();
    assert!(matched(&named, &routes).is_empty());
}

#[test]
fn optional_trailing_params_may_be_absent() {
    let routes = [route("GET", "/reports/{year?}", None)];
    assert_eq!(
        matched(&request("GET", "/reports"), &routes),
        vec![("GET", "/reports/{year?}", true)]
    );
    assert_eq!(
        matched(&request("GET", "/reports/2026"), &routes),
        vec![("GET", "/reports/{year?}", true)]
    );
}

#[test]
fn the_source_is_read_only_when_a_target_is_near_a_client_call() {
    let mut builder = FileGraphBuilder::new("/p/resources/js/api.ts");
    builder.call(call("method_call", "axios.post", "http_call", AXIOS, 3));
    let mut graph = builder.build();
    assert!(!ClientRequest::any(&graph));
    graph.strings.push(crate::model::StringLit {
        container: Some("api".to_owned()),
        caller: Some("send".to_owned()),
        line: 3,
        end_line: None,
        value: "/api/refunds".to_owned(),
        inline: false,
    });
    assert!(ClientRequest::any(&graph));
    assert!(ClientRequest::is_client_file(
        "C:\\p\\resources\\js\\Pages\\Create.VUE"
    ));
    assert!(!ClientRequest::is_client_file("app/Http/Controllers/X.php"));
}

const PHP_TEST: &str = "/p/tests/Feature/ContactsTest.php";

/// PHP tesztfájl soraihoz egy-egy hívás: (forrás, fajta, cél, fogadó).
fn test_requests(lines: &[(&str, &str, &str, Option<&str>)]) -> Vec<ClientRequest> {
    let mut builder = FileGraphBuilder::new(PHP_TEST);
    let mut text = String::new();
    for (at, (source, kind, target, on)) in lines.iter().enumerate() {
        text.push_str(source);
        text.push('\n');
        builder.call(
            Call::new(*kind, *target, "external_call")
                .at(at as u32 + 1)
                .within(Some("ContactsTest".to_owned()), Some("test_x".to_owned()))
                .on(on.map(str::to_owned)),
        );
    }
    ClientRequest::scan(PHP_TEST, &builder.build(), &text)
}

const ACTING: Option<&str> = Some("<expr>ret:Tests\\Feature\\ContactsTest::actingAs");

#[test]
fn php_test_requests_on_this_become_requests() {
    let found = test_requests(&[
        (
            "        $this->get('/contacts?search=a');",
            "method_call",
            "get",
            Some("this"),
        ),
        (
            "            ->post(route('contacts.store'), ['a' => 1]);",
            "method_call",
            "post",
            ACTING,
        ),
        (
            "        $this->putJson('/contacts/'.$contact->id.'/restore');",
            "method_call",
            "putJson",
            Some("this"),
        ),
        (
            "        $this->json('PATCH', \"/contacts/{$contact->id}\");",
            "method_call",
            "json",
            Some("this"),
        ),
        (
            "        $response = $this->delete(\"/contacts/$id\");",
            "method_call",
            "delete",
            Some("this"),
        ),
    ]);
    assert_eq!(
        summary(&found),
        vec![
            (1, "GET", "/contacts", false, false),
            (2, "POST", "contacts.store", true, false),
            (3, "PUT", "/contacts/{}/restore", false, true),
            (4, "PATCH", "/contacts/{}", false, true),
            (5, "DELETE", "/contacts/{}", false, true),
        ]
    );
    assert!(found.iter().all(|r| !r.unsure));
}

#[test]
fn php_calls_on_other_receivers_or_without_a_literal_are_not_requests() {
    let found = test_requests(&[
        // property-ből induló lánc (modell törlése), más fogadó, változó cél, abszolút URL
        (
            "        $this->user->contacts()->first()->delete('/x');",
            "method_call",
            "delete",
            Some("<expr>ret:Tests\\Feature\\ContactsTest::.user>contacts>first"),
        ),
        (
            "        $client->get('/contacts');",
            "method_call",
            "get",
            Some("$client"),
        ),
        (
            "        $this->get($url);",
            "method_call",
            "get",
            Some("this"),
        ),
        (
            "        $this->get('https://example.test/contacts');",
            "method_call",
            "get",
            Some("this"),
        ),
    ]);
    assert!(found.is_empty(), "{found:?}");
    assert!(ClientRequest::is_test_file(PHP_TEST));
    assert!(!ClientRequest::is_test_file(
        "/p/app/Http/ContactsController.php"
    ));
    assert!(!ClientRequest::is_test_file("/p/tests/contacts.test.ts"));
}
