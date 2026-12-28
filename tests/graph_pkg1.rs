//! A gráf-csomag 1. fázis (G) javításai: a kimeneti korlátok, a típus-lekérés névvel, a mappa-elrendezés nézet és a
//! `search` / `locate` javított viselkedése — kitalált mintaprojekttel, a kész binárison.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

impl Project {
    fn files(files: &[(&str, &str)]) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-pkg1-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        Self(dir.canonicalize().unwrap())
    }

    /// `callgraph <args> --project <dir>`; a kimenet `/`-rel írt utakkal (Windowson is).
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
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        text.replace('\\', "/")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn strings_skip_test_files_with_a_count_line_unless_asked() {
    let project = Project::files(&[
        (
            "src/lib.rs",
            "pub fn a() -> &'static str {\n    \"policy check\"\n}\n",
        ),
        (
            "tests/t.rs",
            "#[test]\nfn t() {\n    let _ = \"policy fixture\";\n}\n",
        ),
    ]);
    let out = project.run(&["show", "--strings", "policy"]);
    assert!(out.contains("src/lib.rs"), "{out}");
    assert!(!out.contains("tests/t.rs"), "{out}");
    assert!(
        out.contains("(tests: 1 hits in 1 files — add --tests)"),
        "{out}"
    );
    let out = project.run(&["show", "--strings", "policy", "--tests"]);
    assert!(out.contains("tests/t.rs"), "{out}");
    assert!(!out.contains("(tests:"), "{out}");
    // csak teszt-találat: azok maradnak
    let out = project.run(&["show", "--strings", "fixture"]);
    assert!(out.contains("tests/t.rs"), "{out}");
}

#[test]
fn a_type_is_fetched_by_name() {
    let project = Project::files(&[
        (
            "src/a.rs",
            "pub struct Header {\n    pub version: u32,\n}\n\npub enum Kind {\n    One,\n    Two,\n}\n\npub type Pair =\n    (u8, u8);\n\npub trait Shape {\n    fn area(&self) -> u32;\n}\n\nimpl Header {\n    pub fn bump(&self) -> u32 {\n        1\n    }\n}\n",
        ),
        (
            "app/Order.php",
            "<?php\nclass Order {\n    public function total() {}\n}\n\ninterface Payable {\n    public function pay();\n}\n",
        ),
        (
            "web/types.ts",
            "export interface Ticket {\n  id: number;\n}\n",
        ),
    ]);
    let body = |target: &str| project.run(&[target, "--body"]);
    let out = body("src/a.rs::Header");
    assert!(out.contains("pub struct Header {"), "{out}");
    assert!(out.contains("pub version: u32"), "{out}");
    let out = body("src/a.rs::Kind");
    assert!(
        out.contains("pub enum Kind {") && out.contains("Two,"),
        "{out}"
    );
    let out = body("src/a.rs::Shape");
    assert!(out.contains("pub trait Shape {"), "{out}");
    let out = body("src/a.rs::Pair");
    assert!(
        out.contains("pub type Pair =") && out.contains("(u8, u8);"),
        "{out}"
    );
    let out = body("app/Order.php::Order");
    assert!(out.contains("class Order {"), "{out}");
    let out = body("app/Order.php::Payable");
    assert!(out.contains("interface Payable {"), "{out}");
    let out = body("web/types.ts::Ticket");
    assert!(out.contains("interface Ticket {"), "{out}");
    let out = body("src/a.rs::Nothing");
    assert!(out.contains("No such method"), "{out}");
}

#[test]
fn a_rust_struct_field_lists_its_reads_and_writes_even_next_to_php_files() {
    let project = Project::files(&[
        (
            "src/call.rs",
            "pub struct Call {\n    pub args: Vec<u8>,\n}\n",
        ),
        (
            "src/user.rs",
            "use crate::call::Call;\n\npub fn make() -> Call {\n    let mut c = Call { args: Vec::new() };\n    c.args = vec![1];\n    c\n}\n\npub fn size(c: &Call) -> usize {\n    c.args.len()\n}\n",
        ),
        ("fixtures/Foo.php", "<?php\nclass Foo {}\n"),
    ]);
    let out = project.run(&["show", "--uses", "Call.args"]);
    assert!(!out.contains("not found in the project"), "{out}");
    assert!(out.contains("src/call.rs:2"), "{out}");
    assert!(out.contains("src/user.rs:4"), "{out}");
    assert!(out.contains("src/user.rs:5"), "{out}");
    assert!(out.contains("src/user.rs:10"), "{out}");
}

#[test]
fn locate_names_a_gitignored_file_it_does_not_index() {
    let project = Project::files(&[
        (".gitignore", "/.measure/\n"),
        (".measure/KOVETELMENYEK.md", "# requirements\n"),
        ("src/a.rs", "pub fn a() {}\n"),
    ]);
    let out = project.run(&["locate", "KOVETELMENYEK"]);
    assert!(
        out.contains("ignored by .gitignore: .measure/KOVETELMENYEK.md"),
        "{out}"
    );
    // egy indexelt fájl nevére nincs ilyen sor
    let out = project.run(&["locate", "a"]);
    assert!(!out.contains("ignored by .gitignore"), "{out}");
}

#[test]
fn the_layout_view_lists_folders_to_a_depth_with_counts() {
    let project = Project::files(&[
        ("docs/a.rs", "pub fn a() {}\n"),
        ("docs/sub/b.rs", "pub fn b() {}\n"),
        ("docs/sub/deep/c.rs", "pub fn c() {}\n"),
        ("docs/sub/deep/d.rs", "pub fn d() {}\n"),
    ]);
    let out = project.run(&["show", "docs", "--format", "layout", "--depth", "2"]);
    assert!(out.contains("docs/  1 files — a.rs"), "{out}");
    assert!(
        out.contains("docs/sub/  1 files — b.rs  ▸ 1 sub-folders (2 files): deep/"),
        "{out}"
    );
    // a mélyebb fájlok nevei nem szerepelnek
    assert!(!out.contains("c.rs"), "{out}");
    let out = project.run(&["show", "docs", "--format", "layout"]);
    assert!(
        out.contains("docs/  1 files — a.rs  ▸ 1 sub-folders (3 files): sub/"),
        "{out}"
    );
}
