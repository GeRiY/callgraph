//! A felső szintű PHP-függvények (`function f() {}`, `if (!function_exists('f')) { function f() {} }`) definícióként:
//! az outline `functions (N):` szakasza, a `--body fájl::függvény` és a hívó-lista a valódi binárissal.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-php-functions-it-{}-{id}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let project = Self(root.canonicalize().unwrap());
        project.write(
            "helpers.php",
            "<?php\nif (!function_exists('shout')) {\n    function shout(string $s): string\n    {\n        return strtoupper($s);\n    }\n}\n\nfunction whisper($s)\n{\n    return shout($s);\n}\n",
        );
        project
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// `<alparancs> --project <gyökér> …` angol kimenettel.
    fn run(&self, command: &str, args: &[&str]) -> String {
        let root = self.0.to_string_lossy().into_owned();
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg(command)
            .args(args)
            .args(["--project", root.as_str()])
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_STATS", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_GITIGNORE")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{command} {args:?}: {}{}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn outline_lists_the_functions_of_a_procedural_file() {
    let project = Project::new();
    let out = project.run("show", &["helpers.php", "--format", "outline"]);
    assert!(out.contains("  functions (2):\n"), "{out}");
    assert!(out.contains("    shout("), "{out}");
    assert!(out.contains("    whisper("), "{out}");
}

#[test]
fn body_of_a_function_nested_in_function_exists_works() {
    let project = Project::new();
    // a projekt gyökeréhez relatív út (Windowson a `\\?\C:\…` + `/` vegyes abszolút út nem oldódik fel)
    let out = project.run("show", &["helpers.php::shout", "--body"]);
    assert!(out.contains("<file>::shout"), "{out}");
    assert!(out.contains("strtoupper($s)"), "{out}");
}

#[test]
fn callers_of_a_function_name_the_calling_function() {
    let project = Project::new();
    let out = project.run("callers", &["shout"]);
    let rows: Vec<serde_json::Value> = out
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    assert!(rows.iter().any(|row| row["caller"] == "whisper"), "{out}");
}
