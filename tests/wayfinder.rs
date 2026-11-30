//! Laravel Wayfinder egy kis Laravel + Inertia + Vue projekten (valódi binárissal): a Vue-kód a generált
//! route-függvényeket importálja (`@/actions/App/Http/Controllers/ClientController`, `@/routes/clients`) — az
//! űrlap-küldés route-ja (`forms`), a hivatkozott route-nevek (`ziggy`), a hatáselemzés a controller-akciótól a küldő
//! komponensig (`--grep … --depth 2`), és a generált mappák kihagyása a `locate` rangsorából és a profil rétegeiből.
//! A `trace` mélyebb lánca (az akcióból hívott projekt-osztályok) és az osztály-cél ugyanezen a projekten.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, String)]) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-wayfinder-{id}-{}-{n}",
            std::process::id()
        ));
        for (path, body) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const COMPOSER_JSON: &str = r#"{
    "name": "acme/desk",
    "type": "project",
    "require": {
        "php": "^8.3",
        "inertiajs/inertia-laravel": "^2.0",
        "laravel/framework": "^12.0",
        "laravel/wayfinder": "^0.1"
    },
    "autoload": {"psr-4": {"App\\": "app/"}}
}
"#;

const PACKAGE_JSON: &str = r#"{
    "private": true,
    "dependencies": {"@inertiajs/vue3": "^2.0", "vue": "^3.5"}
}
"#;

const TSCONFIG_JSON: &str = r#"{
    "compilerOptions": {"baseUrl": ".", "paths": {"@/*": ["./resources/js/*"]}}
}
"#;

const ROUTES: &str = r"<?php

use App\Http\Controllers\ClientController;
use Illuminate\Support\Facades\Route;

Route::get('clients', [ClientController::class, 'index'])->name('clients.index');
Route::post('clients', [ClientController::class, 'store'])->name('clients.store');
Route::put('clients/{client}', [ClientController::class, 'update'])->name('clients.update');
Route::delete('clients/{client}', [ClientController::class, 'destroy'])->name('clients.destroy');
";

const CONTROLLER: &str = r"<?php

namespace App\Http\Controllers;

use App\Models\Client;
use App\Services\ClientService;
use Illuminate\Http\Request;
use Inertia\Inertia;

class ClientController
{
    public function __construct(private readonly ClientService $clients) {}

    public function index()
    {
        return Inertia::render('Clients/Index');
    }

    public function store(Request $request)
    {
        $data = $request->validate(['name' => 'required', 'email' => 'required']);
        $this->clients->create($data);

        return back();
    }

    public function update(Request $request, Client $client)
    {
        $client->update($request->validate(['name' => 'required']));

        return back();
    }

    public function destroy(Client $client)
    {
        $client->delete();

        return back();
    }
}
";

const SERVICE: &str = r"<?php

namespace App\Services;

use App\Models\Client;
use App\Notifications\ClientCreated;

class ClientService
{
    public function __construct(private readonly Mailer $mailer) {}

    public function create(array $data): Client
    {
        $client = new Client($data);
        $client->save();
        $this->mailer->welcome($client);

        return $client;
    }
}
";

const MAILER: &str = r"<?php

namespace App\Services;

use App\Models\Client;
use App\Notifications\ClientCreated;

class Mailer
{
    public function welcome(Client $client): void
    {
        $client->notify(new ClientCreated($client));
    }
}
";

const MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Client extends Model
{
    protected $fillable = ['name', 'email'];
}
";

const NOTIFICATION: &str = r"<?php

namespace App\Notifications;

use Illuminate\Notifications\Notification;

class ClientCreated extends Notification
{
    public function via(): array
    {
        return ['mail'];
    }
}
";

const APP_JS: &str = r"import { createInertiaApp } from '@inertiajs/vue3'
import { resolvePageComponent } from 'laravel-vite-plugin/inertia-helpers'

createInertiaApp({
    resolve: (name) => resolvePageComponent(`./pages/${name}.vue`, import.meta.glob('./pages/**/*.vue')),
    setup({ el, App, props, plugin }) {
        return createApp({ render: () => h(App, props) }).use(plugin).mount(el)
    },
})
";

/// Egy generált route-függvény a Wayfinder alakjában (docblock, deklaráció, `definition`, `url`).
fn generated_fn(name: &str, class: &str, method: &str, uri: &str, verbs: &[&str]) -> String {
    let list = verbs
        .iter()
        .map(|verb| format!("\"{verb}\""))
        .collect::<Vec<_>>()
        .join(",");
    let first = verbs[0];
    format!(
        "/**\n* @see \\{class}::{method}\n* @see app/Http/Controllers/ClientController.php:1\n* @route '{uri}'\n*/\nexport const {name} = (options?: RouteQueryOptions): RouteDefinition<'{first}'> => ({{\n    url: {name}.url(options),\n    method: '{first}',\n}})\n\n{name}.definition = {{\n    methods: [{list}],\n    url: '{uri}',\n}} satisfies RouteDefinition<[{list}]>\n\n/**\n* @see \\{class}::{method}\n* @see app/Http/Controllers/ClientController.php:1\n* @route '{uri}'\n*/\n{name}.url = (options?: RouteQueryOptions) => {{\n    return {name}.definition.url + queryParams(options)\n}}\n\n"
    )
}

const CLIENTS: &str = "App\\Http\\Controllers\\ClientController";

fn generated_file(import: &str, object: &str) -> String {
    format!(
        "import {{ queryParams, type RouteQueryOptions, type RouteDefinition }} from '{import}'\n{}{}{}{}const {object} = {{ index, store, update, destroy }}\n\nexport default {object}\n",
        generated_fn("index", CLIENTS, "index", "/clients", &["get", "head"]),
        generated_fn("store", CLIENTS, "store", "/clients", &["post"]),
        generated_fn("update", CLIENTS, "update", "/clients/{client}", &["put"]),
        generated_fn(
            "destroy",
            CLIENTS,
            "destroy",
            "/clients/{client}",
            &["delete"]
        ),
    )
}

const WAYFINDER_TS: &str = "export type RouteQueryOptions = { query?: Record<string, string> }\nexport type RouteDefinition<T> = { url: string; method: T }\nexport const queryParams = (options?: RouteQueryOptions): string => (options ? '?' : '')\n";

const DIALOG_VUE: &str = r"<script setup lang='ts'>
import { useForm } from '@inertiajs/vue3';
import {
    store as storeClient,
    update as updateClient,
} from '@/actions/App/Http/Controllers/ClientController';

const props = defineProps<{ clientId?: number }>();

const form = useForm({
    name: '',
    phone: '',
});

function submit() {
    if (props.clientId) {
        form.put(updateClient(props.clientId).url);
    } else {
        form.post(storeClient().url);
    }
}
</script>

<template>
    <form @submit.prevent='submit'>
        <input v-model='form.name' />
    </form>
</template>
";

const PAGE_VUE: &str = r"<script setup lang='ts'>
import { router } from '@inertiajs/vue3';
import ClientFormDialog from '@/components/ClientFormDialog.vue';
import { index, destroy } from '@/routes/clients';

function reload() {
    router.visit(index().url);
}

function remove(id: number) {
    router.delete(destroy(id).url);
}
</script>

<template>
    <ClientFormDialog />
    <button @click='reload'>Reload</button>
    <button @click='remove(1)'>Remove</button>
</template>
";

const DIALOG: &str = "resources/js/components/ClientFormDialog.vue";

/// A projekt; `alias`: van-e `tsconfig.json` `paths` (ilyenkor a gráf az importot fájlra oldja).
fn desk(alias: bool) -> Project {
    let mut files: Vec<(&str, String)> = vec![
        ("composer.json", COMPOSER_JSON.to_owned()),
        ("package.json", PACKAGE_JSON.to_owned()),
        ("routes/web.php", ROUTES.to_owned()),
        (
            "app/Http/Controllers/ClientController.php",
            CONTROLLER.to_owned(),
        ),
        ("app/Services/ClientService.php", SERVICE.to_owned()),
        ("app/Services/Mailer.php", MAILER.to_owned()),
        ("app/Models/Client.php", MODEL.to_owned()),
        (
            "app/Notifications/ClientCreated.php",
            NOTIFICATION.to_owned(),
        ),
        ("resources/js/app.js", APP_JS.to_owned()),
        (
            "resources/js/actions/App/Http/Controllers/ClientController.ts",
            generated_file("./../../../../wayfinder", "ClientController"),
        ),
        (
            "resources/js/routes/clients/index.ts",
            generated_file("./../../wayfinder", "clients"),
        ),
        ("resources/js/wayfinder/index.ts", WAYFINDER_TS.to_owned()),
        (DIALOG, DIALOG_VUE.to_owned()),
        ("resources/js/pages/Clients/Index.vue", PAGE_VUE.to_owned()),
    ];
    if alias {
        files.push(("tsconfig.json", TSCONFIG_JSON.to_owned()));
    }
    Project::new(&files)
}

#[test]
fn forms_resolve_the_route_of_a_generated_function() {
    for alias in [false, true] {
        let project = desk(alias);
        let out = project.run(&["show", ".", "--format", "forms"]);
        assert!(!out.contains("dynamic URL"), "alias={alias}: {out}");
        // a `store` akció `email`-t kér, az űrlap `phone`-t küld
        assert!(
            out.contains(&format!("{DIALOG} L"))
                && out.contains("POST /clients · ClientController@store"),
            "alias={alias}: {out}"
        );
        assert!(
            out.contains("PUT /clients/{client} · ClientController@update"),
            "alias={alias}: {out}"
        );
        assert!(
            out.contains("forms: 2 checked, 2 with issues"),
            "alias={alias}: {out}"
        );
    }
}

#[test]
fn generated_functions_count_as_referenced_routes() {
    for alias in [false, true] {
        let project = desk(alias);
        let out = project.run(&["show", ".", "--format", "ziggy"]);
        assert!(
            out.contains("routes: 4 named, 4 referenced from JS"),
            "alias={alias}: {out}"
        );
        assert!(!out.contains("unknown route name"), "alias={alias}: {out}");
    }
}

#[test]
fn depth_reaches_the_posting_component_from_the_service() {
    for alias in [false, true] {
        let project = desk(alias);
        let out = project.run(&[
            "show",
            ".",
            "--grep",
            "ClientService::create",
            "--depth",
            "2",
        ]);
        // Windowson `\` az út-elválasztó: az összevetés `/`-rel megy
        let out = out.replace('\\', "/");
        assert!(
            out.contains("app/Http/Controllers/ClientController.php"),
            "alias={alias}: {out}"
        );
        // 2. szint: a route mellett a generált függvényt hívó komponens
        assert!(out.contains(DIALOG), "alias={alias}: {out}");
        assert!(
            out.contains("form.post(storeClient().url)"),
            "alias={alias}: {out}"
        );
        // a generált fájlok nem hívók
        assert!(
            !out.contains("resources/js/actions/"),
            "alias={alias}: {out}"
        );
    }
}

#[test]
fn generated_dirs_stay_out_of_locate_and_the_profile() {
    let project = desk(false);
    let located = project
        .run(&["locate", "ClientController", "store", "--all"])
        .replace('\\', "/");
    assert!(
        located.contains("app/Http/Controllers/ClientController.php"),
        "{located}"
    );
    assert!(!located.contains("resources/js/actions/"), "{located}");
    assert!(!located.contains("resources/js/routes/"), "{located}");
    let profile = project.run(&["profile"]).replace('\\', "/");
    assert!(profile.contains("generated: 3 files skipped"), "{profile}");
    assert!(profile.contains("resources/js/actions"), "{profile}");
}

#[test]
fn trace_follows_the_action_into_project_classes() {
    let project = desk(false);
    let out = project.run(&["trace", "ClientController@store"]);
    assert!(out.lines().count() <= 30, "{out}");
    assert!(
        out.contains("action ClientController@store  app/Http/Controllers/ClientController.php:"),
        "{out}"
    );
    assert!(
        out.contains("calls ClientService::create  app/Services/ClientService.php:12 → models Client(clients)"),
        "{out}"
    );
    assert!(
        out.contains("  calls Mailer::welcome  app/Services/Mailer.php:10 → models Client(clients) · notifies ClientCreated"),
        "{out}"
    );
}

#[test]
fn trace_takes_a_project_class_as_the_target() {
    let project = desk(false);
    for target in [
        "ClientService",
        "App\\Services\\ClientService",
        "ClientService::create",
    ] {
        let out = project.run(&["trace", target]);
        assert!(
            out.starts_with("class ClientService  app/Services/ClientService.php:8\n"),
            "{target}: {out}"
        );
        assert!(
            out.contains(
                "entry create  app/Services/ClientService.php:12 → models Client(clients)\n"
            ),
            "{target}: {out}"
        );
        assert!(
            out.contains("calls Mailer::welcome  app/Services/Mailer.php:10"),
            "{target}: {out}"
        );
        assert!(
            out.contains("called by ClientController@store  POST /clients\n"),
            "{target}: {out}"
        );
    }
    let unknown = project.run(&["trace", "ClientServise"]);
    assert_eq!(unknown.lines().count(), 1, "{unknown}");
    assert!(unknown.contains("unknown target"), "{unknown}");
}

/// `callers <fájl>::<metódus>`: a generált Wayfinder-fájl a PHP-akció tükre, nem hívója; a generált függvényt hívó
/// komponens (az index kötése) és a route igen. A konténer névtérrel (`Ns\Osztály::metódus`) is megadható.
#[test]
fn callers_of_an_action_skip_the_generated_files() {
    for alias in [false, true] {
        let project = desk(alias);
        let out = project
            .run(&[
                "callers",
                "app/Http/Controllers/ClientController.php::store",
            ])
            .replace('\\', "/");
        assert!(out.contains(DIALOG), "alias={alias}: {out}");
        assert!(out.contains("routes/web.php"), "alias={alias}: {out}");
        assert!(
            !out.contains("resources/js/actions/"),
            "alias={alias}: {out}"
        );
        assert!(
            !out.contains("resources/js/routes/"),
            "alias={alias}: {out}"
        );
        let namespaced = project
            .run(&[
                "callers",
                "app/Http/Controllers/ClientController.php::App\\Http\\Controllers\\ClientController::store",
            ])
            .replace('\\', "/");
        assert_eq!(namespaced, out, "alias={alias}");
    }
}

/// `show <mappa> --grep … --depth 2`: az index által kötött 1. szintű hívó (a generált függvényt hívó komponens) csak
/// akkor jelenik meg, ha a lekérdezett hatókörben áll — az `app` mappára szűkített keresésben nem.
#[test]
fn linked_callers_stay_inside_the_queried_scope() {
    let project = desk(false);
    let grep = ["--grep", "ClientController::store$", "--depth", "2"];
    let whole = project
        .run(&[["show", "."].as_slice(), grep.as_slice()].concat())
        .replace('\\', "/");
    assert!(whole.contains(DIALOG), "{whole}");
    for flags in [grep.as_slice(), &grep[..2]] {
        let scoped = project
            .run(&[["show", "app"].as_slice(), flags].concat())
            .replace('\\', "/");
        assert!(!scoped.contains("resources/js/"), "{flags:?}: {scoped}");
    }
}
