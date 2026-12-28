//! Javítókör (csomag 2) CLI-tesztjei: nem kód fájlnév a `locate`-ben, a `layout` összesítő sora, a `config.` kulcs-alak.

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
            "callgraph-fix2-{}-{nanos}-{}",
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
fn locate_names_an_existing_non_code_file_instead_of_no_match() {
    let project = Project::files(&[
        ("phpunit.xml", "<phpunit/>\n"),
        ("src/a.rs", "pub fn a() {}\n"),
    ]);
    let out = project.run(&["locate", "phpunit.xml"]);
    assert!(
        out.contains("not indexed (non-code file): ./phpunit.xml"),
        "{out}"
    );
    assert!(!out.contains("no match: phpunit.xml"), "{out}");
    // nem létező fájlnév: marad a „nincs találat”
    let out = project.run(&["locate", "missing.xml"]);
    assert!(out.contains("no match: missing.xml"), "{out}");
    assert!(!out.contains("non-code file"), "{out}");
}

#[test]
fn the_layout_view_rolls_up_a_folder_without_own_files() {
    let project = Project::files(&[
        ("app/z.rs", "pub fn z() {}\n"),
        ("app/Http/Controllers/a.rs", "pub fn a() {}\n"),
        ("app/Http/Middleware/b.rs", "pub fn b() {}\n"),
        ("app/Http/Requests/c.rs", "pub fn c() {}\n"),
    ]);
    let out = project.run(&["show", "app", "--format", "layout"]);
    assert!(
        out.contains("app/Http/  3 files in 3 subfolders: Controllers/, Middleware/, Requests/"),
        "{out}"
    );
    assert!(out.contains("app/  1 files (+3 in Http/) — z.rs"), "{out}");
}

#[test]
fn a_config_prefixed_key_reads_the_config_key_not_a_package() {
    let project = Project::files(&[
        ("config/app.php", "<?php\nreturn ['name' => 'Demo'];\n"),
        (
            "app/Name.php",
            "<?php\nfunction appName() {\n    return config('app.name');\n}\n",
        ),
    ]);
    for term in ["config.app.name", "config:app.name"] {
        let out = project.run(&["uses", term]);
        assert!(!out.contains("unknown package"), "{term}: {out}");
        assert!(out.contains("app/Name.php"), "{term}: {out}");
    }
}
