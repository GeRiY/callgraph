use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use callgraph::cli::{CliArgs, build_command};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        // a macOS órája csak µs-os: párhuzamos tesztek ugyanazt a nevet kapnák (és egymás alól törölnék) — ezért számláló is
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("callgraph-index-{}-{n}-{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(project: &TempDir, depth: usize) -> Vec<serde_json::Value> {
    let args = CliArgs::parse([
        "callers".into(),
        "Order::saveTranslations".into(),
        "--depth".into(),
        depth.to_string(),
        "--project".into(),
        project.0.to_string_lossy().into_owned(),
    ])
    .unwrap();
    let command = build_command(args).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn creates_project_index_and_updates_changed_file() {
    let project = TempDir::new();
    let source = project.0.join("graph.php");
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function first() { Order::saveTranslations(); } }",
    )
    .unwrap();
    let first = run(&project, 1);
    assert_eq!(first.len(), 1);
    assert!(project.0.join(".callgraph/index.bin").exists());
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function second() { Order::saveTranslations(); } }",
    )
    .unwrap();
    let second = run(&project, 1);
    assert_eq!(second[0]["caller"], "second");
}

/// Durva mtime-felbontású fájlrendszeren (pl. Docker bind mount) két gyors írás azonos mtime-ot kaphat:
/// a méret-eltérésből akkor is észre kell venni a változást.
#[test]
fn reindexes_changed_file_with_identical_mtime() {
    let project = TempDir::new();
    let source = project.0.join("graph.php");
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function a() { Order::saveTranslations(); } }",
    )
    .unwrap();
    let mtime = fs::metadata(&source).unwrap().modified().unwrap();
    assert_eq!(run(&project, 1)[0]["caller"], "a");
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function longer() { Order::saveTranslations(); } }",
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    assert_eq!(fs::metadata(&source).unwrap().modified().unwrap(), mtime);
    assert_eq!(run(&project, 1)[0]["caller"], "longer");
}

#[test]
fn depth_follows_callers_inside_the_project() {
    let project = TempDir::new();
    fs::write(
        project.0.join("graph.php"),
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function inner() { Order::saveTranslations(); } function outer() { $this->inner(); } }",
    )
    .unwrap();
    let rows = run(&project, 2);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["level"], 1);
    assert_eq!(rows[0]["caller"], "inner");
    assert_eq!(rows[1]["level"], 2);
    assert_eq!(rows[1]["caller"], "outer");
}

const HELP_RS: &str = "pub struct Help;\n\nimpl Help {\n    pub fn text() -> String {\n        String::new()\n    }\n\n    pub fn only(&self) -> String {\n        String::new()\n    }\n}\n";
const PAGE_RS: &str = "use crate::help::Help;\n\npub fn label(label: &Unknown) -> String {\n    label.inner.text()\n}\n\npub fn show() -> String {\n    Help::text()\n}\n\npub fn maybe(x: &Unknown) -> String {\n    x.inner.only()\n}\n\npub fn ufcs(h: &Help) -> String {\n    Help::only(h)\n}\n\npub fn outer(h: &Help) -> String {\n    ufcs(h)\n}\n";

/// `callers <fájl>::<metódus> --depth <n>` szöveges kimenete a projektben.
fn callers_of(project: &TempDir, method: &str, depth: usize) -> String {
    let target = format!(
        "{}::{method}",
        project.0.join("src").join("help.rs").display()
    );
    let args = CliArgs::parse([
        "callers".into(),
        target,
        "--depth".into(),
        depth.to_string(),
        "--project".into(),
        project.0.to_string_lossy().into_owned(),
    ])
    .unwrap();
    assert!(matches!(args, CliArgs::CallersOf { .. }), "{args:?}");
    let command = build_command(args).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
    String::from_utf8(out).unwrap()
}

/// A definícióhoz horgonyzott keresés: előbb a biztos hívók szintenként, utána külön a bizonytalanok (`?`);
/// a tag-hívás (`x.m()`) nem hívója a `self` nélküli társított függvénynek.
#[test]
fn callers_of_a_definition_lists_certain_then_uncertain() {
    let project = TempDir::new();
    fs::create_dir_all(project.0.join("src")).unwrap();
    fs::write(project.0.join("src").join("help.rs"), HELP_RS).unwrap();
    fs::write(project.0.join("src").join("page.rs"), PAGE_RS).unwrap();
    // példány-metódus: az UFCS-hívás biztos, a feloldatlan fogadójú tag-hívás bizonytalan
    let only = callers_of(&project, "only", 2);
    assert!(only.contains("Help::only()  L8-10  [method"), "{only}");
    let (certain, uncertain) = only.split_once("(?)").expect("an uncertain section");
    assert!(certain.contains("page::ufcs()  L15-17\n"), "{only}");
    assert!(certain.contains("L16 │ Help::only(h)"), "{only}");
    assert!(certain.contains("page::outer()  L19-21  ← "), "{only}");
    assert!(!certain.contains("page::maybe()"), "{only}");
    assert!(uncertain.contains("page::maybe()  L11-13\n"), "{only}");
    assert!(uncertain.contains("L12 │ x.inner.only()"), "{only}");
    // `self` nélküli társított függvény: a `label.inner.text()` tag-hívás sehol sem szerepel
    let text = callers_of(&project, "Help::text", 1);
    assert!(text.contains("Help::text()  L4-6  [assoc"), "{text}");
    assert!(text.contains("page::show()  L7-9\n"), "{text}");
    assert!(!text.contains("page::label()"), "{text}");
    assert!(!text.contains("(?)"), "{text}");
}
