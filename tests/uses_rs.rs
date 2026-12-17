//! `callgraph show --uses <X>` Rust forrással: kitalált mintaprojekt (a tesztben írva) — struct (mezőkkel), enum
//! (variánsokkal), `impl`, struct-literál, minta, `use`, asszociált hívás.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const SHAPE: &str = "use crate::kind::Kind;
pub struct Shape {
    pub width: u32,
    pub kind: Kind,
}
impl Shape {
    pub fn new(width: u32) -> Self {
        Shape { width, kind: Kind::Round }
    }
    pub fn grow(&mut self) {
        self.width += 1;
        println!(\"{}\", self.width);
    }
}
pub fn area(s: &Shape) -> u32 {
    let Shape { width, .. } = s;
    *width
}
pub fn make() -> Vec<Shape> { vec![Shape::new(1)] }
";

const KIND: &str = "pub enum Kind {
    Round,
    Square,
}
pub fn name(k: &Kind) -> &'static str {
    match k {
        Kind::Round => \"round\",
        Kind::Square => \"square\",
    }
}
";

const MAIN: &str = "use crate::shape::Shape;
fn main() {
    let _ = Shape::new(2);
}
";

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-uses-rs-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in [
            ("src/shape.rs", SHAPE),
            ("src/kind.rs", KIND),
            ("src/main.rs", MAIN),
        ] {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        Self(dir.canonicalize().unwrap())
    }

    fn uses(&self, what: &str) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(["show", "--uses", what, "--project"])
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
            "{what}: {}",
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

/// Van-e `kind` fajtájú sor a `file:line` helyen.
fn has(out: &str, kind: &str, at: &str) -> bool {
    out.lines()
        .any(|l| l.starts_with(kind) && l.contains(&format!(" {at}")))
}

#[test]
fn a_type_name_lists_declaration_impl_literal_pattern_type_use_and_assoc_calls() {
    let out = Project::new().uses("Shape");
    assert!(has(&out, "def", "src/shape.rs:2"), "{out}");
    assert!(has(&out, "impl", "src/shape.rs:6"), "{out}");
    assert!(has(&out, "new", "src/shape.rs:8"), "{out}");
    assert!(has(&out, "type", "src/shape.rs:16"), "{out}");
    assert!(has(&out, "type", "src/shape.rs:15"), "{out}");
    assert!(has(&out, "static", "src/shape.rs:19"), "{out}");
    assert!(has(&out, "type", "src/main.rs:1"), "{out}");
    assert!(has(&out, "static", "src/main.rs:3"), "{out}");
}

#[test]
fn an_enum_variant_lists_the_declaration_constructions_and_patterns() {
    let out = Project::new().uses("Kind::Round");
    assert!(has(&out, "def", "src/kind.rs:2"), "{out}");
    assert!(has(&out, "static", "src/shape.rs:8"), "{out}");
    assert!(has(&out, "read", "src/kind.rs:7"), "{out}");
    assert!(!out.contains("kind.rs:8"), "{out}");
}

#[test]
fn a_struct_field_is_split_into_writes_and_reads() {
    let out = Project::new().uses("Shape.width");
    assert!(has(&out, "def", "src/shape.rs:3"), "{out}");
    // a struct-literál mező és az `+=`
    assert!(has(&out, "write", "src/shape.rs:8"), "{out}");
    assert!(has(&out, "write", "src/shape.rs:11"), "{out}");
    // a makró-argumentum és a minta
    assert!(has(&out, "read", "src/shape.rs:12"), "{out}");
    assert!(has(&out, "read", "src/shape.rs:16"), "{out}");
    assert!(!out.contains('?'), "{out}");
}

#[test]
fn a_use_path_member_lists_the_use_item() {
    let out = Project::new().uses("kind");
    assert!(has(&out, "type", "src/shape.rs:1"), "{out}");
}
