//! Terepjelentés (1922) 1–3: a `--lines` sáv metódus nélkül / `__top__`-pal a kért fájl-sorokat adja (Vue-n is),
//! a metóduson kívüli sáv hibája egy sorban mondja a működő hívást, és a nagy mappa-`--grep` fájlonként /
//! mappánként csoportosít.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Project(PathBuf);

impl Project {
    fn new(files: &[(String, String)]) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "callgraph-lines-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    /// `show <args> --project <gyökér>` angol kimenettel, `/` elválasztós utakkal; a kilépési kód 0.
    fn show(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("show")
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_STATS", "0")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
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

const SVC: &str = "<?php\nclass Svc\n{\n    public function run()\n    {\n        return 1;\n    }\n\n    // tail one\n    // tail two\n}\n";
const PAGE: &str = "<script setup>\nconst a = 1;\nconst b = 2;\n</script>\n<template>\n  <div>{{ a }}</div>\n</template>\n";

fn small() -> Project {
    Project::new(&[
        ("Svc.php".to_owned(), SVC.to_owned()),
        ("page.vue".to_owned(), PAGE.to_owned()),
    ])
}

#[test]
fn top_with_a_line_range_prints_the_requested_file_lines() {
    let p = small();
    for body in [false, true] {
        let mut args = vec!["Svc.php::__top__", "--lines", "9-10"];
        if body {
            args.push("--body");
        }
        let out = p.show(&args);
        assert!(out.contains("     9      // tail one\n"), "{body}: {out}");
        assert!(out.contains("    10      // tail two\n"), "{body}: {out}");
        assert!(!out.contains("<?php"), "{body}: {out}");
        // Vue: nincs `__top__` metódusa, a sáv mégis a fájlé
        let mut args = vec!["page.vue::__top__", "--lines", "5-6"];
        if body {
            args.push("--body");
        }
        let vue = p.show(&args);
        assert!(vue.contains("     5  <template>\n"), "{body}: {vue}");
        assert!(
            vue.contains("     6    <div>{{ a }}</div>\n"),
            "{body}: {vue}"
        );
        assert!(!vue.contains("No such method"), "{body}: {vue}");
    }
    // sáv metódus nélkül, Vue-n is
    let plain = p.show(&["page.vue", "--lines", "2-3"]);
    assert!(plain.contains("     2  const a = 1;\n"), "{plain}");
    assert!(!plain.contains("<template>"), "{plain}");
}

#[test]
fn common_line_range_spellings_are_accepted() {
    let p = small();
    for range in ["L9-L10", "9:10", "9..10", "9 - 10", "l9-10"] {
        let out = p.show(&["Svc.php", "--lines", range]);
        assert!(out.contains("     9      // tail one\n"), "{range}: {out}");
        assert!(out.contains("    10      // tail two\n"), "{range}: {out}");
        assert!(!out.contains("    11  }"), "{range}: {out}");
    }
    // hibás alak: angol, egysoros hiba a helyes alakkal
    let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["show", "Svc.php", "--lines", "x-y", "--project"])
        .arg(&p.0)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_STATS", "0")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("--lines takes <n>-<m>"), "{err}");
}

#[test]
fn a_range_outside_the_method_suggests_the_file_range_call() {
    let p = small();
    let out = p.show(&["Svc.php::run", "--body", "--lines", "9-10"]);
    let line = out
        .lines()
        .find(|line| line.contains("are outside"))
        .unwrap_or_else(|| panic!("{out}"));
    assert_eq!(
        line,
        "(lines 9-10 are outside Svc::run (L4-7); for a file range drop the method: callgraph Svc.php --lines 9-10)"
    );
}

/// `n` hívás `helper(…)`-re fájlonként, `files` fájlban, a `dir` mappában (minden hívás más kódsor).
fn callers(dir: &str, files: usize, n: usize) -> Vec<(String, String)> {
    (0..files)
        .map(|f| {
            let calls: String = (0..n).map(|i| format!("    helper({f}, {i});\n")).collect();
            (
                format!("{dir}/F{f}.php"),
                format!("<?php\nfunction run{f}() {{\n{calls}}}\n"),
            )
        })
        .collect()
}

#[test]
fn a_big_directory_grep_is_one_line_per_file() {
    let p = Project::new(&callers("src", 2, 40));
    let out = p.show(&["src", "--grep", "helper"]);
    assert!(
        out.contains("⚠ 80 calls in 2 files — 1 line per file"),
        "{out}"
    );
    let first = out
        .lines()
        .find(|line| line.starts_with("src/F0.php"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        first.starts_with("src/F0.php  40 calls: run0()  L3, L4, L5, L6 +36"),
        "{first}"
    );
    assert!(out.lines().count() < 10, "{out}");
    // `--full`: minden hívás-sor marad
    let full = p.show(&["src", "--grep", "helper", "--full"]);
    assert!(!full.contains("1 line per file"), "{full}");
    assert!(full.contains("helper(1, 39)"), "{full}");
    // kevés hívás: a hívásonkénti sorok maradnak
    let small = Project::new(&callers("src", 2, 3));
    let out = small.show(&["src", "--grep", "helper"]);
    assert!(!out.contains("1 line per file"), "{out}");
    assert!(out.contains("helper(1, 2)"), "{out}");
}

#[test]
fn a_grep_over_many_files_is_one_line_per_directory() {
    let mut files = callers("src/a", 45, 1);
    files.extend(callers("src/b", 20, 1));
    let p = Project::new(&files);
    let out = p.show(&["src", "--grep", "helper"]);
    assert!(
        out.contains("⚠ 65 calls in 65 files — 1 line per directory"),
        "{out}"
    );
    assert!(out.contains("\nsrc/a  45 calls, 45 files\n"), "{out}");
    assert!(out.contains("\nsrc/b  20 calls, 20 files\n"), "{out}");
    assert!(out.lines().count() < 10, "{out}");
}
