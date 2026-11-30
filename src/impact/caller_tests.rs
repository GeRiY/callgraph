//! The callers of a changed symbol on a small Rust project: the call form filters the name-only (`?`) matches, and
//! they are dropped when the symbol has a certain caller.

use std::path::PathBuf;

use super::diff::{FileDiff, Status};
use super::{SymbolReport, analyse};
use crate::analysis::Analyzer;

/// A temporary project (removed on drop); the graph store lives inside it.
struct TempProject(PathBuf);

impl TempProject {
    fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-impact-callers-{}-{n}-{id}",
            std::process::id()
        ));
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    /// The symbol reports of a one-line change at `line` of `path`.
    fn changed(&self, path: &str, line: u32) -> Vec<SymbolReport> {
        let diff = FileDiff {
            path: path.to_owned(),
            old_path: None,
            status: Status::Modified,
            binary: false,
            added: vec![(line, line)],
            removed_after: Vec::new(),
        };
        let (reports, unmapped) = analyse(&self.0, &Analyzer::with_defaults(), &[diff], 1).unwrap();
        assert!(unmapped.is_empty(), "{unmapped:?}");
        reports.into_iter().flat_map(|file| file.symbols).collect()
    }

    /// `(caller, uncertain)` of the one symbol changed at `line` of `src/help.rs`.
    fn callers_at(&self, line: u32) -> Vec<(String, bool)> {
        let symbols = self.changed("src/help.rs", line);
        assert_eq!(symbols.len(), 1);
        symbols[0]
            .callers
            .iter()
            .map(|caller| (caller.who(), caller.uncertain))
            .collect()
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const HELP: &str = "pub struct Help;\n\nimpl Help {\n    pub fn text() -> String {\n        String::new()\n    }\n\n    pub fn blank() -> String {\n        String::new()\n    }\n\n    pub fn title(&self) -> String {\n        String::new()\n    }\n\n    pub fn only(&self) -> String {\n        String::new()\n    }\n}\n";

const PAGE: &str = "use crate::help::Help;\n\npub fn label(label: &Unknown) -> String {\n    label.inner.text()\n}\n\npub fn show() -> String {\n    Help::text()\n}\n\npub fn empty(x: &Unknown) -> String {\n    x.inner.blank()\n}\n\npub fn head(h: &Help) -> usize {\n    h.title().len()\n}\n\npub fn guess(other: &Unknown) -> usize {\n    other.inner.title().len()\n}\n\npub fn maybe(x: &Unknown) -> String {\n    x.inner.only()\n}\n";

fn project() -> TempProject {
    TempProject::new(&[
        (
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "mod help;\nmod page;\n"),
        ("src/help.rs", HELP),
        ("src/page.rs", PAGE),
    ])
}

#[test]
fn a_dot_call_is_not_a_caller_of_an_associated_function_without_self() {
    let project = project();
    // `Help::text()` has no `self`: `label.inner.text()` (another type's method) is not its caller
    assert_eq!(project.callers_at(5), [("page::show".to_owned(), false)]);
    // no certain caller either: the name-only fallback does not bring the dot-call back
    assert!(project.callers_at(9).is_empty());
}

#[test]
fn name_only_callers_are_dropped_when_a_certain_caller_exists() {
    let project = project();
    // `Help::title(&self)`: `h.title()` is certain, so `other.inner.title()` (`?`) is left out
    assert_eq!(project.callers_at(13), [("page::head".to_owned(), false)]);
    // `Help::only(&self)` has only a name-only caller: it stays, marked uncertain
    assert_eq!(project.callers_at(17), [("page::maybe".to_owned(), true)]);
}
