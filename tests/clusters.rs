//! `show <mappa> --format clusters`: a funkció-szeletek (a fájlok közösségei a hívásgráfból). A fixture a
//! `tests/fixtures/web/laravel_app` másolata + egy visszatérítés-funkció (Vue page → ts kliens → HTTP → controller →
//! service → repository); a fixtúrát nem módosítjuk.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

fn unique_dir() -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "callgraph-clusters-{id}-{}-{n}",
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
    fn laravel(extra: &[(&str, &str)]) -> Self {
        let root = unique_dir();
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/web/laravel_app"),
            &root,
        );
        for (path, text) in extra {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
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
            .env_remove("CALLGRAPH_OUT_LIMIT")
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

const ROUTES: &str = "<?php

use App\\Http\\Controllers\\RefundController;
use Illuminate\\Support\\Facades\\Route;

Route::post('refunds', [RefundController::class, 'store']);
";

const CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use App\\Refunds\\RefundService;

class RefundController
{
    public function __construct(private RefundService $refunds)
    {
    }

    public function store()
    {
        return $this->refunds->request(1, 2.5);
    }
}
";

const SERVICE: &str = "<?php

namespace App\\Refunds;

class RefundService
{
    public function __construct(private RefundRepository $repo)
    {
    }

    public function request(int $orderId, float $amount)
    {
        return $this->repo->create($orderId, $amount);
    }
}
";

const REPOSITORY: &str = "<?php

namespace App\\Refunds;

class RefundRepository
{
    public function create(int $orderId, float $amount)
    {
        return ['order' => $orderId, 'amount' => $amount];
    }
}
";

const CLIENT: &str = "import axios from 'axios';

export async function requestRefund(orderId: number, amount: number) {
  const { data } = await axios.post<{ id: number }>('/api/refunds', { order_id: orderId, amount });
  return data;
}
";

const PAGE: &str = "<script setup lang=\"ts\">
import { ref } from 'vue';
import { requestRefund } from '../../api/refunds';

const amount = ref(0);

async function submit() {
  await requestRefund(1, amount.value);
}
</script>

<template>
  <form @submit.prevent=\"submit\"><button type=\"submit\">Refund</button></form>
</template>
";

fn refunds() -> Project {
    Project::laravel(&[
        ("routes/api.php", ROUTES),
        ("app/Http/Controllers/RefundController.php", CONTROLLER),
        ("app/Refunds/RefundService.php", SERVICE),
        ("app/Refunds/RefundRepository.php", REPOSITORY),
        ("resources/js/api/refunds.ts", CLIENT),
        ("resources/js/pages/Refunds/Create.vue", PAGE),
    ])
}

/// A `feature: <név> …` fejlécű blokk fájl-sora.
fn files_of<'a>(out: &'a str, name: &str) -> &'a str {
    let head = format!("feature: {name} (");
    let mut lines = out.lines();
    lines
        .find(|line| line.starts_with(&head))
        .unwrap_or_else(|| panic!("no '{name}' cluster in:\n{out}"));
    lines.next().unwrap_or_default()
}

#[test]
fn the_refund_feature_spans_the_page_the_client_the_controller_and_the_service() {
    let project = refunds();
    let out = project.run(&["show", ".", "--format", "clusters", "--full"]);
    let files = files_of(&out, "refund");
    for name in [
        "RefundController.php",
        "RefundService.php",
        "RefundRepository.php",
        "api/refunds.ts",
        "Refunds/Create.vue",
    ] {
        assert!(files.contains(name), "{name} missing:\n{out}");
    }
    // a route-fájl nem tagja (a HTTP-kérés átköt rajta), az út `/`-es minden platformon
    assert!(!files.contains("routes/api.php"), "{out}");
    assert!(!out.contains('\\'), "{out}");
    assert!(
        out.lines()
            .any(|line| line.starts_with("feature: refund (5 files) · cohesion 1.00")),
        "{out}"
    );
}

#[test]
fn the_output_is_stable_and_the_path_defaults_to_the_project_root() {
    let project = refunds();
    let first = project.run(&["show", "--format", "clusters"]);
    let again = project.run(&["show", ".", "--format", "clusters"]);
    assert_eq!(first, again);
    assert!(first.starts_with("feature: "), "{first}");
}

#[test]
fn a_scope_keeps_only_its_files_and_an_alias_points_to_the_view() {
    let project = refunds();
    let out = project.run(&["show", "app/Refunds", "--format", "clusters"]);
    assert!(
        out.starts_with("feature: refund (2 files) · cohesion 1.00\n"),
        "{out}"
    );
    assert!(!out.contains("RefundController"), "{out}");
    let error = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["show", ".", "--format", "features", "--project"])
        .arg(&project.0)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_UPDATE_CHECK", "0")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&error.stderr).into_owned()
        + &String::from_utf8_lossy(&error.stdout);
    assert!(text.contains("--format clusters"), "{text}");
}

/// Options API page: the template handlers (`@submit.prevent="update"`) are its own methods. Every `Edit.vue` is the
/// `Edit` component, so the `Edit::update` key is shared by all of them.
const EDIT_PAGE: &str = "<template>
  <form @submit.prevent=\"update\">
    <button type=\"button\" @click=\"destroy\">Delete</button>
  </form>
</template>

<script>
export default {
  methods: {
    update() {
      this.form.put('/x')
    },
    destroy() {
      this.form.delete('/x')
    },
  },
}
</script>
";

#[test]
fn same_named_pages_do_not_link_through_their_template_handlers() {
    let project = Project::laravel(&[
        ("resources/js/admin/Contacts/Edit.vue", EDIT_PAGE),
        ("resources/js/admin/Users/Edit.vue", EDIT_PAGE),
    ]);
    // the handlers call the methods of their own file: the two pages are not linked
    let out = project.run(&[
        "show",
        "resources/js/admin",
        "--format",
        "clusters",
        "--full",
    ]);
    assert_eq!(out, "clusters: no files in scope call each other\n");
}
