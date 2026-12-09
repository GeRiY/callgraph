//! `callers <minta>` nulla találatnál nem marad néma: az elgépelt `<fájl>::<metódus>` cél hiba a leghasonlóbb
//! indexelt fájllal, a többi minta egy sort ír a hibakimenetre (a standard kimenet gépi JSONL, az üres marad).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

/// Ideiglenes projekt; a gyorsítótár is benne él.
struct Project(PathBuf);

fn unique_dir() -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "callgraph-callers-not-found-{id}-{}-{n}",
        std::process::id()
    ))
}

const GATEWAY: &str = "<?php

namespace App\\Payments\\Contracts;

interface PaymentGateway
{
    public function charge(int $amount): bool;
}
";

const CHECKOUT: &str = "<?php

namespace App\\Payments;

use App\\Payments\\Contracts\\PaymentGateway;

class Checkout
{
    public function __construct(private PaymentGateway $gateway)
    {
    }

    public function pay(int $amount): bool
    {
        return $this->gateway->charge($amount);
    }
}
";

impl Project {
    /// A fizetési példa: az interfész a `Contracts/` almappában van (az agent gyakran e nélkül tippeli az utat).
    fn payments() -> Self {
        let root = unique_dir();
        for (path, text) in [
            ("composer.json", "{}\n"),
            ("app/Payments/Contracts/PaymentGateway.php", GATEWAY),
            ("app/Payments/Checkout.php", CHECKOUT),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    /// `callers <args>` a `dir` munkakönyvtárból, angol kimenettel.
    fn callers_in(&self, dir: &Path, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("callers")
            .args(args)
            .current_dir(dir)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_OUT_LIMIT")
            .output()
            .expect("callgraph runs")
    }

    fn callers(&self, args: &[&str]) -> Output {
        self.callers_in(&self.0, args)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\\', "/")
}

#[test]
fn a_mistyped_file_path_is_an_error_with_the_closest_indexed_file() {
    let project = Project::payments();
    // a fájl a `Contracts/` alatt van: a tippelt út nem létezik
    let out = project.callers(&["app/Payments/PaymentGateway.php::charge"]);
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert_eq!(out.status.code(), Some(1), "{stdout}\n{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.contains("Not found: app/Payments/PaymentGateway.php"),
        "{stderr}"
    );
    // a javaslat a teljes, újra kiadható cél
    assert!(
        stderr.contains("Did you mean: app/Payments/Contracts/PaymentGateway.php::charge"),
        "{stderr}"
    );
}

#[test]
fn a_mistyped_windows_style_path_gets_the_same_suggestion() {
    let project = Project::payments();
    let out = project.callers(&["app\\Payments\\PaymentGateway.php::charge"]);
    let stderr = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("Did you mean: app/Payments/Contracts/PaymentGateway.php::charge"),
        "{stderr}"
    );
}

#[test]
fn a_pattern_without_a_match_says_so_on_stderr_and_keeps_stdout_empty() {
    let project = Project::payments();
    let out = project.callers(&["Nope::missing"]);
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{stderr}");
    // a standard kimenet gépi (JSON-sorok): nulla találatnál üres marad
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr.contains("no call target matches 'Nope::missing'"),
        "{stderr}"
    );
    // `--format json` mellett is a hibakimenetre megy
    let json = project.callers(&["Nope::missing", "--format", "json"]);
    assert!(json.status.success());
    assert!(json.stdout.is_empty(), "{}", text(&json.stdout));
    assert!(
        text(&json.stderr).contains("no call target matches"),
        "{}",
        text(&json.stderr)
    );
    // találatnál nincs ilyen sor
    let found = project.callers(&["PaymentGateway::charge"]);
    assert!(found.status.success());
    assert!(!found.stdout.is_empty());
    assert!(
        !text(&found.stderr).contains("no call target"),
        "{}",
        text(&found.stderr)
    );
}

#[test]
fn a_root_relative_path_given_from_a_subdirectory_is_anchored_on_the_definition() {
    let project = Project::payments();
    // a munkakönyvtár almappa, az út a projekt-gyökérhez viszonyított: a fájl megvan, nem elgépelés
    let out = project.callers_in(
        &project.0.join("app").join("Payments"),
        &["app/Payments/Contracts/PaymentGateway.php::charge"],
    );
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("charge"), "{stdout}\n{stderr}");
    assert!(stdout.contains("Checkout"), "{stdout}\n{stderr}");
    assert!(!stderr.contains("Not found"), "{stderr}");
}
