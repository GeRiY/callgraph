//! PHP láncolt hívások: a `X::make('k')->id(1)->push()` fogadó-típusa a másik fájl visszatérési típusaiból
//! (`callers`, `trace --to`, `trace --effects`), a `Http::timeout(10)->post($url)` lánc http-hatás, és a privát
//! metódus név szerinti találgatása kívülről.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Ideiglenes projekt (nem Laravel-fixture): csak a megadott fájlok.
struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("callgraph-chains-{id}-{}-{n}", std::process::id()));
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn run(&self, command: &str, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg(command)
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
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const FLUENT: &str = "<?php
namespace App\\Support;

class Fluent
{
    public static function make(string $key): self
    {
        return new self();
    }

    public function id(int $id): static
    {
        return $this;
    }

    /** @return $this */
    public function ga($name)
    {
        return $this;
    }

    public function push(): void
    {
    }

    private function secret(): void
    {
    }
}
";

const RUNNER: &str = "<?php
namespace App\\Jobs;

use App\\Support\\Fluent;

class Runner
{
    public function go()
    {
        Fluent::make('k')
            ->id(1)
            ->ga('x')
            ->push();
    }

    public function other($thing)
    {
        $thing->secret();
    }
}
";

fn fluent_project() -> Project {
    Project::new(&[
        ("app/Support/Fluent.php", FLUENT),
        ("app/Jobs/Runner.php", RUNNER),
    ])
}

/// A biztos hívók szakasza (a `(?)` bizonytalan szakasz előtt).
fn certain_part(out: &str) -> &str {
    out.split_once("(?)").map_or(out, |(certain, _)| certain)
}

#[test]
fn a_static_factory_chain_across_files_is_a_certain_caller() {
    let project = fluent_project();
    let root = project.0.display().to_string().replace('\\', "/");
    let target = format!("{root}/app/Support/Fluent.php::push");
    let out = project.run("callers", &[&target]);
    assert!(
        certain_part(&out).contains("Runner::go()"),
        "the chained push() is a certain caller:\n{out}"
    );
}

#[test]
fn a_chain_has_a_certain_path_to_the_last_link() {
    let project = fluent_project();
    let out = project.run("trace", &["Runner::go", "--to", "Fluent::push"]);
    assert!(
        out.starts_with("path Runner::go → Fluent::push  (1 hop)"),
        "{out}"
    );
    assert!(!out.contains(" ?"), "{out}");
    // a lánc közbülső szeme is biztos él
    let mid = project.run("trace", &["Runner::go", "--to", "Fluent::ga"]);
    assert!(
        mid.starts_with("path Runner::go → Fluent::ga  (1 hop)"),
        "{mid}"
    );
}

#[test]
fn a_private_method_is_not_a_name_only_caller_from_outside() {
    let project = fluent_project();
    let root = project.0.display().to_string().replace('\\', "/");
    let target = format!("{root}/app/Support/Fluent.php::secret");
    let out = project.run("callers", &[&target]);
    // `$thing->secret()` egy másik osztályból: a privát metódus nem hívható kívülről
    assert!(!out.contains("Runner::other()"), "{out}");
    // a hívásgráf sem találgat: nincs út a privát metódushoz
    let path = project.run("trace", &["Runner::other", "--to", "Fluent::secret"]);
    assert!(path.starts_with("? no path"), "{path}");
}

#[test]
fn http_builder_chains_are_http_effects() {
    let notifier = "<?php
namespace App\\Services;

use Illuminate\\Support\\Facades\\Http;

class Notifier
{
    public function send($url)
    {
        Http::withHeaders(['X-Key' => 'k'])
            ->timeout(8)
            ->post($url);
    }

    public function form($url)
    {
        Http::asForm()->timeout(15)->post($url);
    }
}
";
    let project = Project::new(&[("app/Services/Notifier.php", notifier)]);
    for method in ["send", "form"] {
        let out = project.run("trace", &[&format!("Notifier::{method}"), "--effects"]);
        let http = out
            .lines()
            .find(|l| l.starts_with("http"))
            .unwrap_or_else(|| panic!("no http line in:\n{out}"));
        assert!(http.contains("PendingRequest::post"), "{out}");
        assert!(http.contains("app/Services/Notifier.php"), "{out}");
        assert!(!http.ends_with(" ?"), "{out}");
    }
}
