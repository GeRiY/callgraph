//! `callgraph modify` a binárison át: szerkesztés argumentumként és stdin-ről, több fájl, próba / diff, hibakód és
//! érintetlen fájl hibánál, `undo`, és a súgó.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

const PAY: &str = "<?php\n\nnamespace App;\n\nclass Pay\n{\n    public function charge(int $amount): void\n    {\n        $this->send($amount, 'EUR');\n    }\n}\n";

struct TempProject {
    base: PathBuf,
    root: PathBuf,
}

impl TempProject {
    fn new() -> Self {
        let base = std::env::temp_dir().join(format!(
            "callgraph-modify-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("project");
        fs::create_dir_all(root.join("app")).unwrap();
        fs::create_dir_all(base.join("skill")).unwrap();
        fs::write(root.join("app/Pay.php"), PAY).unwrap();
        fs::write(root.join("notes.txt"), "a\nb\n").unwrap();
        Self {
            root: root.canonicalize().unwrap(),
            base,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_callgraph"));
        command
            .arg("modify")
            .args(args)
            .arg("--project")
            .arg(&self.root)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_SKILL_DIR", self.base.join("skill"))
            .current_dir(&self.root);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args)
            .stdin(Stdio::null())
            .output()
            .expect("callgraph runs")
    }

    fn run_stdin(&self, args: &[&str], input: &str) -> Output {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("callgraph runs");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn undo(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(["undo", "--project"])
            .arg(&self.root)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_SKILL_DIR", self.base.join("skill"))
            .current_dir(&self.root)
            .output()
            .unwrap()
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.root.join(rel)).unwrap()
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn edits_as_arguments_are_applied() {
    let p = TempProject::new();
    let out = p.run(&[
        "app/Pay.php",
        "@@ 9 s/'EUR'/'USD'/",
        "@@ charge{} < $this->guard();",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = p.read("app/Pay.php");
    assert!(
        text.contains("        $this->guard();\n        $this->send($amount, 'USD');"),
        "{text}"
    );
    let report = stdout(&out);
    assert!(report.starts_with("modified app/Pay.php@"), "{report}");
    assert!(report.contains("syntax ok"), "{report}");
    assert!(report.contains("undo: callgraph undo"), "{report}");
}

#[test]
fn multi_line_edits_come_from_stdin() {
    let p = TempProject::new();
    let out = p.run_stdin(
        &["app/Pay.php"],
        "@@ charge >\npublic function refund(int $amount): void\n{\n    $this->send(-$amount, 'EUR');\n}\n",
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let text = p.read("app/Pay.php");
    assert!(
        text.contains("    }\n\n    public function refund(int $amount): void\n    {\n        $this->send(-$amount, 'EUR');\n    }\n}\n"),
        "{text}"
    );
}

#[test]
fn several_files_from_stdin_and_one_undo() {
    let p = TempProject::new();
    let out = p.run_stdin(
        &[],
        "@@ file app/Pay.php\n@@ 9 s/EUR/HUF/\n@@ file notes.txt\n@@ $ > c\n",
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(p.read("app/Pay.php").contains("'HUF'"));
    assert_eq!(p.read("notes.txt"), "a\nb\nc\n");
    let undo = p.undo();
    assert!(undo.status.success(), "{}", stderr(&undo));
    assert_eq!(p.read("app/Pay.php"), PAY);
    assert_eq!(p.read("notes.txt"), "a\nb\n");
}

#[test]
fn an_error_exits_with_2_and_leaves_the_file() {
    let p = TempProject::new();
    let out = p.run(&["app/Pay.php", "@@ 9 s/'GBP'/x/"]);
    assert_eq!(out.status.code(), Some(2));
    let err = stderr(&out);
    assert!(err.starts_with("modify: "), "{err}");
    assert!(
        err.contains("9|        $this->send($amount, 'EUR');"),
        "{err}"
    );
    assert_eq!(p.read("app/Pay.php"), PAY);
}

#[test]
fn a_syntax_error_is_refused_and_force_writes_it() {
    let p = TempProject::new();
    let out = p.run(&["app/Pay.php", "@@ 9 = $this->send($amount"]);
    assert_eq!(out.status.code(), Some(2), "{}", stdout(&out));
    assert!(stderr(&out).contains("--force"), "{}", stderr(&out));
    assert_eq!(p.read("app/Pay.php"), PAY);
    let out = p.run(&["app/Pay.php", "@@ 9 = $this->send($amount", "--force"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_ne!(p.read("app/Pay.php"), PAY);
}

#[test]
fn a_stale_revision_is_refused() {
    let p = TempProject::new();
    let out = p.run(&["app/Pay.php", "@@ 9 s/EUR/USD/"]);
    let header = stdout(&out);
    let rev = header
        .split_whitespace()
        .nth(1)
        .and_then(|f| f.rsplit_once('@'))
        .map(|(_, rev)| rev.to_owned())
        .unwrap();
    let ok = p.run(&[&format!("app/Pay.php@{rev}"), "@@ 9 s/USD/HUF/"]);
    assert!(ok.status.success(), "{}", stderr(&ok));
    let stale = p.run(&[&format!("app/Pay.php@{rev}"), "@@ 9 s/HUF/GBP/"]);
    assert_eq!(stale.status.code(), Some(2));
    assert!(p.read("app/Pay.php").contains("'HUF'"));
}

#[test]
fn dry_and_diff_do_not_write() {
    let p = TempProject::new();
    let out = p.run(&["app/Pay.php", "@@ 9 s/EUR/USD/", "--dry"]);
    assert!(out.status.success());
    assert!(stdout(&out).contains("would modify"), "{}", stdout(&out));
    let out = p.run(&["app/Pay.php", "@@ 9 s/EUR/USD/", "--diff"]);
    let text = stdout(&out);
    assert!(
        text.contains("-9|        $this->send($amount, 'EUR');"),
        "{text}"
    );
    assert!(
        text.contains("+9|        $this->send($amount, 'USD');"),
        "{text}"
    );
    assert_eq!(p.read("app/Pay.php"), PAY);
}

#[test]
fn content_lines_that_look_like_options_go_after_a_double_dash() {
    let p = TempProject::new();
    // a `--` után minden argumentum tartalomsor, ezért itt a projekt a munkakönyvtár (nincs záró `--project`)
    let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["modify", "notes.txt", "--", "@@ 1 =", "--not-an-option"])
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_SKILL_DIR", p.base.join("skill"))
        .current_dir(&p.root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(p.read("notes.txt"), "--not-an-option\nb\n");
    let bad = p.run(&["notes.txt", "@@ 1 = x", "--bogus"]);
    assert_eq!(bad.status.code(), Some(2));
    assert_eq!(p.read("notes.txt"), "--not-an-option\nb\n");
}

#[test]
fn a_signature_change_lists_the_callers_from_the_project() {
    let p = TempProject::new();
    fs::write(
        p.root.join("app/Cart.php"),
        "<?php\n\nnamespace App;\n\nclass Cart\n{\n    public function checkout(Pay $pay): void\n    {\n        $pay->charge(10);\n    }\n}\n",
    )
    .unwrap();
    let out = p.run(&[
        "app/Pay.php",
        "@@ 7 s/int $amount/int $amount, string $currency/",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let report = stdout(&out);
    assert!(
        report.contains("Pay::charge(): signature changed → 1 caller(s): app/Cart.php:9"),
        "{report}"
    );
    // törzs-szerkesztés: nincs hívó-sor
    let body = p.run(&["app/Pay.php", "@@ charge{} < $this->log();"]);
    assert!(body.status.success(), "{}", stderr(&body));
    assert!(
        !stdout(&body).contains("signature changed"),
        "{}",
        stdout(&body)
    );
}

#[test]
fn help_shows_the_usage() {
    let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["help", "modify"])
        .env("CALLGRAPH_LANG", "en")
        .output()
        .unwrap();
    assert!(
        stdout(&out).contains("callgraph modify <file>[@rev]"),
        "{}",
        stdout(&out)
    );
}
