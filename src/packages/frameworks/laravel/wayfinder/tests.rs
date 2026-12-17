use super::super::tests::{MemFiles, call, graph, root};
use super::*;
use crate::i18n::Lang;
use crate::model::{Call, FileGraph};
use std::path::PathBuf;

const ACTIONS: &str = "@/actions/App/Http/Controllers/ClientController";

/// Egy generált route-függvény a Wayfinder alakjában.
fn generated_fn(
    name: &str,
    export: bool,
    class: &str,
    method: &str,
    uri: &str,
    verbs: &str,
) -> String {
    let export = if export { "export " } else { "" };
    format!(
        "/**\n* @see \\{class}::{method}\n* @see app/Http/Controllers/X.php:22\n* @route '{uri}'\n*/\n{export}const {name} = (options?: RouteQueryOptions): RouteDefinition<'get'> => ({{\n    url: {name}.url(options),\n    method: 'get',\n}})\n\n{name}.definition = {{\n    methods: [{verbs}],\n    url: '{uri}',\n}} satisfies RouteDefinition<[{verbs}]>\n\n/**\n* @see \\{class}::{method}\n* @route '{uri}'\n*/\n{name}.url = (options?: RouteQueryOptions) => {{\n    return {name}.definition.url + queryParams(options)\n}}\n\n"
    )
}

const CLIENTS: &str = "App\\Http\\Controllers\\ClientController";

fn client_actions() -> String {
    format!(
        "import {{ queryParams }} from './../../../../wayfinder'\n{}{}{}\nconst ClientController = {{ index, store, update }}\n\nexport default ClientController",
        generated_fn(
            "index",
            true,
            CLIENTS,
            "index",
            "/clients",
            "\"get\",\"head\""
        ),
        generated_fn("store", true, CLIENTS, "store", "/clients", "\"post\""),
        generated_fn(
            "update",
            true,
            CLIENTS,
            "update",
            "/clients/{client}",
            "\"put\""
        ),
    )
}

fn imports(list: &[(&str, &str)]) -> Imports {
    let mut map = Imports::default();
    for (alias, full) in list {
        map.insert((*alias).to_owned(), (*full).to_owned());
    }
    map
}

#[test]
fn generated_dirs_are_recognised_under_the_js_root_only() {
    assert_eq!(
        generated_dir("resources/js/actions/App/Http/Controllers/X.ts").as_deref(),
        Some("resources/js/actions")
    );
    assert_eq!(
        generated_dir("/p/resources/js/routes/index.ts").as_deref(),
        Some("/p/resources/js/routes")
    );
    assert_eq!(
        generated_dir("resources/js/wayfinder/index.ts").as_deref(),
        Some("resources/js/wayfinder")
    );
    assert_eq!(generated_dir("resources/js/pages/routes/Index.vue"), None);
    assert_eq!(generated_dir("resources/js/routes.ts"), None);
    assert_eq!(generated_dir("src/routes/index.ts"), None);
}

#[test]
fn the_generated_file_gives_action_uri_and_verbs() {
    let parsed = parse_generated(&client_actions());
    let names: Vec<&str> = parsed.exports.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["index", "store", "update"]);
    let store = &parsed.exports[1];
    assert_eq!(
        (
            store.class.as_str(),
            store.method.as_str(),
            store.uri.as_str()
        ),
        (CLIENTS, "store", "/clients")
    );
    assert_eq!(store.verbs, vec!["POST".to_owned()]);
    assert_eq!(
        parsed.exports[0].verbs,
        vec!["GET".to_owned(), "HEAD".to_owned()]
    );
    assert_eq!(parsed.default.as_deref(), Some("ClientController"));
    assert_eq!(parsed.exports[0].send_verb(), "GET");
}

#[test]
fn an_invokable_default_export_is_found_without_a_member() {
    let text = format!(
        "{}export default PingController",
        generated_fn(
            "PingController",
            false,
            "App\\Http\\Controllers\\PingController",
            "__invoke",
            "/ping",
            "\"post\""
        )
    );
    let parsed = parse_generated(&text);
    let map = imports(&[("Ping", "@/actions/App/Http/Controllers/PingController")]);
    let direct = reference("@/actions/App/Http/Controllers/PingController::Ping", &map).unwrap();
    assert!(direct.default && direct.member.is_none());
    assert_eq!(parsed.find(&direct).map(|e| e.uri.as_str()), Some("/ping"));
    assert_eq!(direct.methods(), vec!["__invoke".to_owned()]);
    let url = reference(
        "@/actions/App/Http/Controllers/PingController::Ping.url",
        &map,
    )
    .unwrap();
    assert_eq!(url.methods(), vec!["url".to_owned(), "__invoke".to_owned()]);
    assert_eq!(
        parsed.find(&url).map(|e| e.method.as_str()),
        Some("__invoke")
    );
}

#[test]
fn references_come_from_resolved_targets_and_source_args() {
    let store = format!("{ACTIONS}::store");
    let map = imports(&[
        ("storeClient", store.as_str()),
        ("ClientController", ACTIONS),
        ("edit", "@/routes/profile::edit"),
        ("logout", "@/routes::logout"),
        ("useForm", "@inertiajs/vue3::useForm"),
    ]);
    let named = reference(&format!("{ACTIONS}::store.url"), &map).unwrap();
    assert_eq!(
        named,
        Ref {
            kind: Kind::Actions,
            tail: "App/Http/Controllers/ClientController".to_owned(),
            default: false,
            member: Some("store".to_owned()),
        }
    );
    assert_eq!(named.class().as_deref(), Some(CLIENTS));
    let default = reference(&format!("{ACTIONS}::ClientController.update.form"), &map).unwrap();
    assert!(default.default);
    assert_eq!(default.member.as_deref(), Some("update"));
    let route = reference("@/routes/profile::edit", &map).unwrap();
    assert_eq!((route.kind, route.tail.as_str()), (Kind::Routes, "profile"));
    assert_eq!(route.class(), None);
    assert_eq!(
        route.files(),
        vec![
            "resources/js/routes/profile.ts".to_owned(),
            "resources/js/routes/profile/index.ts".to_owned(),
            "resources/js/routes/profile.js".to_owned(),
            "resources/js/routes/profile/index.js".to_owned(),
        ]
    );
    // a `paths` alias szerint fájlra feloldott cél ugyanaz a hivatkozás
    assert_eq!(
        reference(
            "resources/js/actions/App/Http/Controllers/ClientController.ts::store.url",
            &map
        ),
        Some(named.clone())
    );
    assert_eq!(
        reference("resources/js/routes/profile/index.ts::edit", &map),
        Some(route.clone())
    );
    let top = reference("@/routes::logout", &map).unwrap();
    assert_eq!(top.files()[0], "resources/js/routes/index.ts");
    assert!(reference("@inertiajs/vue3::useForm", &map).is_none());
    assert!(reference("@/components/Button.vue", &map).is_none());
    assert!(imports_any(&map));
    assert!(!imports_any(&imports(&[("x", "@/lib/utils::x")])));

    // a forrásbeli cél alakjai
    for arg in [
        "storeClient().url",
        "storeClient.url()",
        "storeClient(props.client.id).url",
        "storeClient()",
        "storeClient.url({ client: 1 })",
    ] {
        assert_eq!(arg_reference(arg, &map), Some(named.clone()), "{arg}");
    }
    assert_eq!(
        arg_reference("ClientController.update(id).url", &map),
        Some(default.clone())
    );
    assert!(arg_reference("route('clients.store')", &map).is_none());
    assert!(arg_reference("'/clients'", &map).is_none());
    assert!(arg_reference("storeClient().url + '/x'", &map).is_none());
    assert!(arg_reference("useForm()", &map).is_none());

    // a normalizált alak oda-vissza
    for reference in [&named, &default, &route, &top] {
        assert_eq!(Ref::from_arg(&reference.to_arg()).as_ref(), Some(reference));
    }
    assert!(Ref::from_arg("route('x')").is_none());
}

const ROUTES: &str = "<?php\nRoute::get('clients', [ClientController::class, 'index'])->name('clients.index');\nRoute::post('clients', [ClientController::class, 'store'])->name('clients.store');\nRoute::put('clients/{client}', [ClientController::class, 'update'])->name('clients.update');\nRoute::get('profile', [ProfileController::class, 'edit'])->name('profile.edit');\n";

const CONTROLLER: &str = "<?php\nnamespace App\\Http\\Controllers;\n\nclass ClientController\n{\n    public function store(Request $request)\n    {\n        $request->validate(['name' => 'required', 'email' => 'required']);\n    }\n\n    public function update(Request $request)\n    {\n        $request->validate(['name' => 'required']);\n    }\n}\n";

const DIALOG: &str = "<script setup lang=\"ts\">\nimport { useForm } from '@inertiajs/vue3';\nimport { store as storeClient, update as updateClient } from '@/actions/App/Http/Controllers/ClientController';\nimport { store as login } from '@/routes/login';\n\nconst form = useForm({ name: '', phone: '' });\n\nfunction submit() {\n    form.put(updateClient(props.client.id).url, options);\n    form.post(storeClient().url, options);\n    form.submit(storeClient());\n    form.post(login.url());\n}\n</script>\n";

const DIALOG_REL: &str = "resources/js/components/ClientFormDialog.vue";

const PHP_IMPORTS: &[(&str, &str)] = &[
    ("ClientController", CLIENTS),
    (
        "ProfileController",
        "App\\Http\\Controllers\\ProfileController",
    ),
];

fn line_of(text: &str, needle: &str) -> u32 {
    let index = text.lines().position(|line| line.contains(needle)).unwrap();
    u32::try_from(index).unwrap() + 1
}

fn in_submit(mut call: Call) -> Call {
    call.caller = Some("submit".into());
    call.container = Some("ClientFormDialog".into());
    call
}

fn dialog_graph() -> FileGraph {
    let send = |needle: &str, verb: &str| {
        in_submit(call(
            "method_call",
            &format!("form.{verb}"),
            Some(&format!("@inertiajs/vue3::useForm().{verb}")),
            "inertia",
            line_of(DIALOG, needle),
        ))
    };
    let wf = |needle: &str, target: &str, resolved: &str| {
        in_submit(call(
            "func_call",
            target,
            Some(resolved),
            "package_use",
            line_of(DIALOG, needle),
        ))
    };
    graph(
        &format!("/p/{DIALOG_REL}"),
        Some(DIALOG_REL),
        &[
            ("useForm", "@inertiajs/vue3::useForm"),
            (
                "storeClient",
                "@/actions/App/Http/Controllers/ClientController::store",
            ),
            (
                "updateClient",
                "@/actions/App/Http/Controllers/ClientController::update",
            ),
            ("login", "@/routes/login::store"),
        ],
        vec![
            call(
                "func_call",
                "useForm",
                Some("@inertiajs/vue3::useForm"),
                "inertia",
                line_of(DIALOG, "const form"),
            ),
            send("form.put(", "put"),
            wf("form.put(", "updateClient", &format!("{ACTIONS}::update")),
            send("form.post(storeClient", "post"),
            wf(
                "form.post(storeClient",
                "storeClient",
                &format!("{ACTIONS}::store"),
            ),
            send("form.submit(", "submit"),
            wf("form.submit(", "storeClient", &format!("{ACTIONS}::store")),
            send("form.post(login", "post"),
            wf("form.post(login", "login.url", "@/routes/login::store.url"),
        ],
    )
}

/// A Wayfinder-fixture: route-fájl, controller, a generált `actions` / `routes` fájlok és a küldő komponens.
fn project(references: bool) -> Laravel {
    let actions = client_actions();
    let login = generated_fn(
        "store",
        true,
        "Laravel\\Fortify\\Http\\Controllers\\AuthenticatedSessionController",
        "store",
        "/login",
        "\"post\"",
    );
    let mem = MemFiles::new(&[
        ("routes/web.php", ROUTES),
        ("app/Http/Controllers/ClientController.php", CONTROLLER),
        (
            "resources/js/actions/App/Http/Controllers/ClientController.ts",
            actions.as_str(),
        ),
        ("resources/js/routes/login/index.ts", login.as_str()),
        (DIALOG_REL, DIALOG),
    ]);
    let web = graph("/p/routes/web.php", None, PHP_IMPORTS, Vec::new());
    let dialog = dialog_graph();
    let paths: Vec<PathBuf> = vec![root().join("routes/web.php"), root().join(DIALOG_REL)];
    let graphs = [(paths[0].as_path(), &web), (paths[1].as_path(), &dialog)];
    let mut laravel = Laravel::new(&root());
    laravel.scan(graphs.iter().copied(), &mem, references);
    laravel.scan_forms(graphs.iter().copied(), &mem);
    laravel
}

#[test]
fn form_sends_resolve_through_the_generated_functions() {
    let laravel = project(false);
    let forms = &laravel.forms.items;
    let seen: Vec<(String, String, String)> = forms
        .iter()
        .map(|form| (form.verb.clone(), form.uri.clone(), form.action()))
        .collect();
    let action = |method: &str| format!("{CLIENTS}@{method}");
    assert_eq!(
        seen,
        vec![
            (
                "PUT".to_owned(),
                "/clients/{client}".to_owned(),
                action("update")
            ),
            ("POST".to_owned(), "/clients".to_owned(), action("store")),
            // `form.submit(store())`: az ige a generált függvényé
            ("POST".to_owned(), "/clients".to_owned(), action("store")),
            // csomag-route (nincs a táblában): az URI a generált fájlból
            ("POST".to_owned(), "/login".to_owned(), String::new()),
        ]
    );
    // a validáció összevetése a feloldott akcióval megy
    assert_eq!(forms[1].unvalidated, vec!["phone".to_owned()]);
    assert_eq!(forms[1].missing_required, vec!["email".to_owned()]);
    let lines = laravel.form_view_lines(&[DIALOG_REL.to_owned()], Lang::En);
    assert!(
        lines.iter().all(|line| !line.contains("dynamic URL")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("POST /login · ? not in the route table")),
        "{lines:?}"
    );
}

#[test]
fn generated_functions_count_as_route_references() {
    let laravel = project(true);
    let lines = laravel.view_lines(&[DIALOG_REL.to_owned()], Lang::En);
    // a `clients.store` és a `clients.update` hivatkozott; a csomag-route (login) nincs a táblában
    assert_eq!(
        lines,
        vec!["routes: 4 named, 2 referenced from JS".to_owned()]
    );
}

#[test]
fn without_the_generated_files_the_send_stays_dynamic() {
    let mem = MemFiles::new(&[("routes/web.php", ROUTES), (DIALOG_REL, DIALOG)]);
    let web = graph("/p/routes/web.php", None, PHP_IMPORTS, Vec::new());
    let dialog = dialog_graph();
    let paths: Vec<PathBuf> = vec![root().join("routes/web.php"), root().join(DIALOG_REL)];
    let graphs = [(paths[0].as_path(), &web), (paths[1].as_path(), &dialog)];
    let mut laravel = Laravel::new(&root());
    laravel.scan(graphs.iter().copied(), &mem, true);
    laravel.scan_forms(graphs.iter().copied(), &mem);
    assert!(
        laravel
            .forms
            .items
            .iter()
            .all(|form| form.action().is_empty())
    );
    assert_eq!(
        laravel.view_lines(&[DIALOG_REL.to_owned()], Lang::En),
        vec!["routes: 4 named, 0 referenced from JS".to_owned()]
    );
}
