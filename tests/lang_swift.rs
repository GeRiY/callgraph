//! A Swift frontend: regisztráció, bejárás, és a `show` outline / stats kimenete egy SwiftUI-mintán.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use callgraph::io::FileWalker;
use callgraph::lang::{LanguageRegistry, LanguageRole};

struct TempDir(PathBuf);

impl TempDir {
    /// Ideiglenes projekt a `golden/samples/swift/` másolatával.
    fn with_samples() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("callgraph-swift-{id}-{}-{}", std::process::id(), {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            }));
        fs::create_dir_all(&path).unwrap();
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("golden/samples/swift");
        for entry in fs::read_dir(samples).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), path.join(entry.file_name())).unwrap();
        }
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn show(file: &Path, format: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .arg("show")
        .arg(file)
        .args(["--format", format])
        .env("CALLGRAPH_LANG", "en")
        .output()
        .expect("callgraph runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn registry_routes_swift_to_frontend() {
    let r = LanguageRegistry::with_defaults();
    let l = r.for_path(Path::new("App/ContentView.swift")).unwrap();
    assert_eq!((l.id(), l.role()), ("swift", LanguageRole::Frontend));
    // a nagybetűs kiterjesztés is Swift
    let upper = r.for_path(Path::new("App/ContentView.SWIFT")).unwrap();
    assert_eq!(upper.id(), "swift");
}

#[test]
fn walker_visits_swift_files() {
    let project = TempDir::with_samples();
    let r = LanguageRegistry::with_defaults();
    let files = FileWalker::for_registry(&r).collect(std::slice::from_ref(&project.0), &mut |_| {});
    let names: Vec<_> = files
        .iter()
        .filter_map(|f| f.file_name()?.to_str().map(str::to_string))
        .collect();
    for name in ["ContentView.swift", "Todo.swift", "TodoStore.swift"] {
        assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
    }
}

#[test]
fn outline_shows_swiftui_component() {
    let project = TempDir::with_samples();
    let text = show(&project.0.join("ContentView.swift"), "outline");
    for expected in [
        "component ContentView implements View  L4-40",
        "@State newTitle: String",
        "@EnvironmentObject settings: AppSettings",
        "  body: some View  L11-32 [get]",
        "    swiftui_view Button, HStack, List, NavigationStack, TextField, VStack",
        "    component_use TodoRow",
        "    internal_helper addTodo",
        "💬 [TODO] TODO: validate the title length before adding",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    assert!(
        text.contains(".padding") && text.contains(".onAppear"),
        "{text}"
    );
}

#[test]
fn outline_shows_types_extension_and_protocol() {
    let project = TempDir::with_samples();
    let todo = show(&project.0.join("Todo.swift"), "outline");
    assert!(
        todo.contains("enum Priority extends Int implements CaseIterable"),
        "{todo}"
    );
    assert!(todo.contains("low = 1 [enum case]"), "{todo}");
    assert!(
        todo.contains("extension Todo@L24 extends Todo  L24-35"),
        "{todo}"
    );
    let store = show(&project.0.join("TodoStore.swift"), "outline");
    assert!(store.contains("protocol TodoStore  L4-8"), "{store}");
    assert!(store.contains("fetch()  L6-6 [abstract]"), "{store}");
    assert!(store.contains("actor SyncService  L10-16"), "{store}");
    assert!(store.contains("module TodoStore.swift"), "{store}");
}

#[test]
fn stats_count_swift_categories() {
    let project = TempDir::with_samples();
    let text = show(&project.0.join("TodoViewModel.swift"), "stats");
    for expected in [
        "containers: 1 (class)",
        "properties: 3",
        "constants: 1",
        "methods: 6",
        "native_swift",
        "internal_helper",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
}

/// A projekt a git-gyökér almappája (`<git>/ios/`, jelölőfájl nélkül), a parancs onnan fut: a `callers` útjai is
/// a munkamappától látszanak (`GroupChat/…`), mint a `show` / `locate` kimenetében, nem a git-gyökértől (`ios/…`).
#[test]
fn callers_paths_are_relative_to_the_project_folder_below_the_git_root() {
    let project = TempDir::with_samples();
    // a minták a temp-mappa gyökerében: a git-gyökér egy üres almappa
    let repo = project.0.join("repo");
    let ios = repo.join("ios");
    let group = ios.join("GroupChat");
    fs::create_dir_all(&group).unwrap();
    fs::write(
        group.join("Store.swift"),
        "enum Store {\n    static func load() -> [String] { [] }\n}\n",
    )
    .unwrap();
    fs::write(
        group.join("ChatView.swift"),
        "import SwiftUI\n\nstruct ChatView: View {\n    var body: some View { Text(\"x\") }\n\n    func reload() {\n        let fresh = Store.load()\n        print(fresh)\n    }\n}\n",
    )
    .unwrap();
    let initialized = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .output()
        .is_ok_and(|out| out.status.success());
    if !initialized {
        // git nélkül: a gyökér-keresésnek elég a `.git` mappa
        fs::create_dir_all(repo.join(".git")).unwrap();
    }
    let callers = |target: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(["callers", target])
            .current_dir(&ios)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_OUT_LIMIT")
            .output()
            .expect("callgraph runs");
        let stdout = String::from_utf8_lossy(&out.stdout).replace('\\', "/");
        assert!(
            out.status.success(),
            "{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout
    };
    for target in ["GroupChat/Store.swift::load", "Store::load"] {
        let out = callers(target);
        assert!(
            out.contains("GroupChat/ChatView.swift  ChatView::reload()"),
            "{target}:\n{out}"
        );
        assert!(out.contains("GroupChat/Store.swift"), "{target}:\n{out}");
        assert!(!out.contains("ios/"), "{target}:\n{out}");
    }
}
