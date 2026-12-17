//! A composable (`useContacts`) belső függvényei: a destrukturált (`const { load } = useContacts()`) és a
//! közvetlen (`const c = useContacts(); c.load()`) használat a belső függvényre oldódik (hívó-lista, `trace`), a
//! kliens-kérés (`fetch` / `axios`) a saját API-route-on át éri el a controller-akciót (`trace --to`), az
//! `--effects` kiírja a HTTP-hívást, és a `trace fájl::függvény` cél a JS függvényt is elfogadja.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Ideiglenes projekt a Laravel fixture másolatán.
struct Project(PathBuf);

fn unique_dir() -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "callgraph-composable-http-{id}-{}-{n}",
        std::process::id()
    ))
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let root = unique_dir();
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/web/laravel_app"),
            &root,
        );
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    /// A projekt a `@/*` aliasszal (`tsconfig.json` `paths`) vagy anélkül (feloldatlan `@/…` import).
    fn app(alias: bool) -> Self {
        let mut files = vec![
            ("routes/api.php", API_ROUTES),
            (
                "app/Http/Controllers/Api/ContactsApiController.php",
                CONTROLLER,
            ),
            ("resources/js/composables/useContacts.js", COMPOSABLE_JS),
            ("resources/js/composables/useContactApi.ts", COMPOSABLE_TS),
            ("resources/js/pages/Contacts/Api.vue", PAGE_DESTRUCTURED),
            ("resources/js/pages/Contacts/Direct.vue", PAGE_DIRECT),
            ("resources/js/pages/Contacts/Reload.vue", PAGE_ALIAS),
            ("resources/js/pages/Contacts/Typed.vue", PAGE_TS),
        ];
        if alias {
            files.push((
                "tsconfig.json",
                "{\"compilerOptions\":{\"paths\":{\"@/*\":[\"./resources/js/*\"]}}}",
            ));
        }
        Self::new(&files)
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
            .env_remove("CALLGRAPH_OUT_LIMIT")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        // Windowson a kimenet útjai visszaperjelesek: az összehasonlítás előtt egységesítjük
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }

    /// Diagnosztika hiba esetére: a kimenet változatlanul (Windowson a visszaperjelekkel együtt).
    fn raw(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .output()
            .expect("callgraph runs");
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    fn trace(&self, args: &[&str]) -> String {
        let mut all = vec!["trace"];
        all.extend_from_slice(args);
        self.run(&all)
    }

    fn callers(&self, target: &str) -> String {
        self.run(&["callers", target])
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const API_ROUTES: &str = "<?php

use App\\Http\\Controllers\\Api\\ContactsApiController;
use Illuminate\\Support\\Facades\\Route;

Route::get('/contacts', [ContactsApiController::class, 'index']);
Route::post('/contacts', [ContactsApiController::class, 'store']);
Route::delete('/contacts/{contact}', [ContactsApiController::class, 'destroy']);
";

const CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers\\Api;

use Illuminate\\Support\\Facades\\DB;

class ContactsApiController
{
    public function index()
    {
        return DB::table('contacts')->get();
    }

    public function store()
    {
        DB::table('contacts')->insert(['name' => 'x']);
    }

    public function destroy(int $contact)
    {
        DB::table('contacts')->where('id', $contact)->delete();
    }
}
";

/// JS composable: `fetch` GET + DELETE (sablon-literál URL), belső függvények, `return { reload: load }` alias.
const COMPOSABLE_JS: &str = "import { ref } from 'vue'

export function useContacts() {
  const contacts = ref([])

  async function load() {
    const r = await fetch('/api/contacts')
    contacts.value = await r.json()
  }

  async function remove(id) {
    await fetch(`/api/contacts/${id}`, { method: 'DELETE' })
    await load()
  }

  return { contacts, load, remove, reload: load }
}
";

/// TS composable: `axios.get` / `axios.post`, nyílfüggvényes belső függvény is.
const COMPOSABLE_TS: &str = "import axios from 'axios'

export function useContactApi() {
  async function fetchAll() {
    const { data } = await axios.get('/api/contacts')
    return data
  }

  const add = async (payload: object) => {
    await axios.post('/api/contacts', payload)
  }

  return { fetchAll, add }
}
";

const PAGE_DESTRUCTURED: &str = "<script setup>
import { onMounted } from 'vue'
import { useContacts } from '@/composables/useContacts'

const { contacts, load } = useContacts()

onMounted(() => {
  load()
})
</script>

<template>
  <ul><li v-for=\"c in contacts\" :key=\"c.id\">{{ c.name }}</li></ul>
</template>
";

const PAGE_DIRECT: &str = "<script setup>
import { useContacts } from '@/composables/useContacts'

const c = useContacts()

function refreshList() {
  c.load()
}
</script>

<template>
  <button @click=\"refreshList\">Reload</button>
</template>
";

const PAGE_ALIAS: &str = "<script setup>
import { useContacts } from '@/composables/useContacts'

const { reload } = useContacts()

function again() {
  reload()
}
</script>

<template>
  <button @click=\"again\">Again</button>
</template>
";

const PAGE_TS: &str = "<script setup lang=\"ts\">
import { onMounted } from 'vue'
import { useContactApi } from '@/composables/useContactApi'

const { fetchAll, add } = useContactApi()

onMounted(() => {
  fetchAll()
})

function save() {
  add({ name: 'x' })
}
</script>

<template>
  <button @click=\"save\">Save</button>
</template>
";

const LOAD: &str = "resources/js/composables/useContacts.js::useContacts.load";
const INDEX: &str = "ContactsApiController::index";

#[test]
fn callers_of_a_composable_function_include_the_destructured_direct_and_aliased_uses() {
    for alias in [true, false] {
        let project = Project::app(alias);
        let out = project.callers(LOAD);
        // `const { load } = useContacts(); onMounted(() => load())`
        assert!(
            out.contains("pages/Contacts/Api.vue") && out.contains("onMounted"),
            "alias={alias}\n{out}"
        );
        // `const c = useContacts(); c.load()`
        assert!(out.contains("pages/Contacts/Direct.vue"), "{out}");
        // `return { reload: load }` → `const { reload } = useContacts(); reload()`
        assert!(out.contains("pages/Contacts/Reload.vue"), "{out}");
        assert!(!out.contains("no certain caller"), "{out}");
    }
}

#[test]
fn callers_of_a_typescript_composable_arrow_function() {
    let project = Project::app(true);
    let out = project.callers("resources/js/composables/useContactApi.ts::useContactApi.add");
    assert!(out.contains("pages/Contacts/Typed.vue"), "{out}");
    let all = project.callers("resources/js/composables/useContactApi.ts::useContactApi.fetchAll");
    assert!(all.contains("pages/Contacts/Typed.vue"), "{all}");
}

#[test]
fn trace_walks_from_the_page_through_the_composable_and_the_route_to_the_controller() {
    for alias in [true, false] {
        let project = Project::app(alias);
        for page in [
            "resources/js/pages/Contacts/Api.vue",
            "resources/js/pages/Contacts/Direct.vue",
            "resources/js/pages/Contacts/Reload.vue",
        ] {
            let out = project.trace(&[page, "--to", INDEX]);
            assert!(out.starts_with("path "), "alias={alias} {page}\n{out}");
            assert!(out.contains("useContacts.load"), "{out}");
            assert!(out.contains("GET /api/contacts"), "{out}");
            assert!(out.contains("ContactsApiController::index"), "{out}");
        }
    }
    // a TS composable (axios) is ugyanígy
    let project = Project::app(true);
    let out = project.trace(&["resources/js/pages/Contacts/Typed.vue", "--to", INDEX]);
    assert!(out.starts_with("path "), "{out}");
    assert!(out.contains("useContactApi.fetchAll"), "{out}");
}

#[test]
fn effects_list_the_client_http_call_with_its_route_and_action() {
    for alias in [true, false] {
        let project = Project::app(alias);
        let out = project.trace(&["resources/js/pages/Contacts/Api.vue", "--effects"]);
        assert!(
            !out.contains("no side effects"),
            "alias={alias}\n{out}\n--- page outline (raw):\n{}\n--- composable outline (raw):\n{}\n--- callers (raw):\n{}",
            project.raw(&["resources/js/pages/Contacts/Api.vue"]),
            project.raw(&["resources/js/composables/useContacts.js"]),
            project.raw(&[
                "callers",
                "resources/js/composables/useContacts.js::useContacts.load"
            ])
        );
        let http = out
            .lines()
            .find(|l| l.starts_with("http"))
            .unwrap_or_else(|| panic!("no http line:\n{out}"));
        assert!(
            http.contains("GET /api/contacts → ContactsApiController@index"),
            "{out}"
        );
        assert!(http.contains("useContacts.js:"), "{out}");
        // a controller hatása a HTTP-határ túloldaláról
        assert!(out.lines().any(|l| l.starts_with("db read")), "{out}");
    }
    let project = Project::app(true);
    let ts = project.trace(&["resources/js/pages/Contacts/Typed.vue", "--effects"]);
    assert!(
        ts.lines().any(|l| l.starts_with("http")
            && l.contains("GET /api/contacts → ContactsApiController@index")),
        "{ts}"
    );
    assert!(
        ts.lines().any(|l| l.starts_with("http")
            && l.contains("POST /api/contacts → ContactsApiController@store")),
        "{ts}"
    );
}

#[test]
fn a_javascript_function_is_a_trace_target() {
    let project = Project::app(true);
    // a rövid név (egyetlen `load` a fájlban) és a teljes (`useContacts.load`) is
    for target in [
        "resources/js/composables/useContacts.js::load",
        "resources/js/composables/useContacts.js::useContacts.load",
    ] {
        let out = project.trace(&[target]);
        assert!(!out.contains("unknown target"), "{target}\n{out}");
        assert!(out.starts_with("function "), "{out}");
        assert!(out.contains("useContacts.load"), "{out}");
        assert!(
            out.contains("GET /api/contacts → ContactsApiController@index"),
            "{out}"
        );
        assert!(out.contains("called by"), "{out}");
        assert!(out.contains("pages/Contacts/Api.vue"), "{out}");
    }
    // ismeretlen függvénynév: továbbra is egy soros útmutató
    let none = project.trace(&["resources/js/composables/useContacts.js::nothing"]);
    assert!(none.contains("unknown target"), "{none}");
}
