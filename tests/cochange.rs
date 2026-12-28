//! Git co-change mining (`src/cochange/`): `impact` names the files that usually change together with a changed
//! file and are missing from the diff. Temporary repositories; skipped without git.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success())
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn class(name: &str, n: usize) -> String {
    format!(
        "<?php\nclass {name}\n{{\n    public function f(): int\n    {{\n        return {n};\n    }}\n}}\n"
    )
}

impl Repo {
    /// A directory with the files; a git repository when `init`.
    fn new<S: AsRef<str>>(files: &[(S, String)], init: bool) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-cochange-{id}-{}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        for (path, text) in files {
            fs::write(root.join(path.as_ref()), text).unwrap();
        }
        if init {
            git(&root, &["init", "-q"]);
            git(&root, &["config", "user.email", "t@example.com"]);
            git(&root, &["config", "user.name", "t"]);
            fs::write(root.join(".gitignore"), ".callgraph/\n").unwrap();
            git(&root, &["add", "-A"]);
            git(&root, &["commit", "-q", "-m", "init"]);
        }
        Self(root)
    }

    /// Rewrites the files and commits them.
    fn commit<S: AsRef<str>>(&self, files: &[(S, String)]) {
        for (path, text) in files {
            fs::write(self.0.join(path.as_ref()), text).unwrap();
        }
        git(&self.0, &["add", "-A"]);
        git(&self.0, &["commit", "-q", "-m", "change"]);
    }

    fn impact(&self, args: &[&str], envs: &[(&str, &str)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_callgraph"));
        command
            .arg("impact")
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_NO_COCHANGE")
            .env_remove("CALLGRAPH_OUT_LIMIT");
        for (key, value) in envs {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    fn text(&self, args: &[&str]) -> String {
        let out = self.impact(args, &[]);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn sidecar(&self) -> PathBuf {
        self.0.join(".callgraph").join("cochange.bin")
    }
}

/// `a.php` and `b.php` change together 4× (the first commit has `c.php` too), `c.php` twice alone.
fn history() -> Repo {
    let repo = Repo::new(
        &[
            ("a.php", class("A", 0)),
            ("b.php", class("B", 0)),
            ("c.php", class("C", 0)),
        ],
        true,
    );
    for n in 1..=3 {
        repo.commit(&[("a.php", class("A", n)), ("b.php", class("B", n))]);
    }
    for n in 1..=2 {
        repo.commit(&[("c.php", class("C", n))]);
    }
    repo
}

const LINE: &str = "usually changed together: b.php (4/4)";

#[test]
fn a_missing_partner_is_named_once_per_changed_file() {
    if !git_available() {
        return;
    }
    let repo = history();
    fs::write(repo.0.join("a.php"), class("A", 9)).unwrap();
    let text = repo.text(&[]);
    assert!(text.contains(LINE), "{text}");
    assert!(!text.contains("c.php"), "{text}");
    assert_eq!(
        text.matches("usually changed together").count(),
        1,
        "{text}"
    );
    // --compact: the same line after the file name
    let compact = repo.text(&["--compact"]);
    assert!(compact.contains(&format!("a.php  {LINE}")), "{compact}");
    // JSON: a `cochange` entry per file report, the existing keys untouched
    let json = repo.text(&["--format", "json"]);
    assert!(
        json.contains("\"cochange\"")
            && json.contains("\"together\": 4")
            && json.contains("\"of\": 4"),
        "{json}"
    );
    assert!(
        json.contains("\"syntaxErrorLine\"") && json.contains("\"symbols\""),
        "{json}"
    );
}

#[test]
fn a_partner_already_in_the_diff_is_not_missing() {
    if !git_available() {
        return;
    }
    let repo = history();
    fs::write(repo.0.join("a.php"), class("A", 9)).unwrap();
    fs::write(repo.0.join("b.php"), class("B", 9)).unwrap();
    let text = repo.text(&[]);
    assert!(!text.contains("usually changed together"), "{text}");
    // `c.php` changed alone, so it has no partner at all
    fs::write(repo.0.join("c.php"), class("C", 9)).unwrap();
    assert!(!repo.text(&[]).contains("together: c.php"));
}

#[test]
fn the_switches_turn_it_off() {
    if !git_available() {
        return;
    }
    let repo = history();
    fs::write(repo.0.join("a.php"), class("A", 9)).unwrap();
    assert!(repo.text(&[]).contains(LINE));
    assert!(!repo.text(&["--no-cochange"]).contains("together"));
    let out = repo.impact(&[], &[("CALLGRAPH_NO_COCHANGE", "1")]);
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("together"));
}

#[test]
fn a_commit_with_forty_files_is_ignored() {
    if !git_available() {
        return;
    }
    let names: Vec<String> = (0..40).map(|n| format!("m{n:02}.php")).collect();
    let files = |n: usize| -> Vec<(String, String)> {
        names
            .iter()
            .map(|name| (name.clone(), class("M", n)))
            .collect()
    };
    let first = files(0);
    let repo = Repo::new(&first, true);
    for n in 1..=4 {
        repo.commit(&files(n));
    }
    fs::write(repo.0.join("m00.php"), class("M", 99)).unwrap();
    let text = repo.text(&[]);
    assert!(!text.contains("usually changed together"), "{text}");
}

#[test]
fn new_commits_extend_the_sidecar_and_a_rewritten_history_rebuilds_it() {
    if !git_available() {
        return;
    }
    let repo = history();
    fs::write(repo.0.join("a.php"), class("A", 9)).unwrap();
    assert!(repo.text(&[]).contains(LINE));
    assert!(repo.sidecar().is_file());
    // a new commit on top: only the new one is read, the counts grow
    repo.commit(&[("a.php", class("A", 10)), ("b.php", class("B", 10))]);
    fs::write(repo.0.join("a.php"), class("A", 11)).unwrap();
    assert!(
        repo.text(&[])
            .contains("usually changed together: b.php (5/5)"),
        "incremental refresh"
    );
    // history rewrite: the stored HEAD is no longer an ancestor → full re-mine of the new history
    git(&repo.0, &["reset", "-q", "--hard", "HEAD~5"]);
    repo.commit(&[("c.php", class("C", 20))]);
    fs::write(repo.0.join("a.php"), class("A", 12)).unwrap();
    let text = repo.text(&[]);
    assert!(!text.contains("usually changed together"), "{text}");
}

#[test]
fn without_git_there_is_no_line_and_no_error() {
    let repo = Repo::new(&[("a.php", class("A", 0)), ("b.php", class("B", 0))], false);
    let out = repo.impact(&["--diff", "-"], &[]);
    // the stdin diff is empty: a clean answer, nothing about git or co-change
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("together"), "{text}");
    assert!(!repo.0.join(".callgraph").join("cochange.bin").exists());
}
