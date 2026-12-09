//! A CLI felülete a valódi binárissal: a parancsszó nélküli alak (`callgraph <út> --grep x`, `<fájl>::m --body`,
//! `<fájl>`) ugyanaz, mint a `show`; a `--help` rövid, a teljes szöveg a `help all`; a használati hiba egyetlen sor.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use callgraph::cli::bare_path_is_show;

const SOURCE: &str = "<?php\nnamespace App;\n\nclass A\n{\n    public function run(): string\n    {\n        return $this->helper('hello');\n    }\n\n    private function helper(string $s): string\n    {\n        return $s;\n    }\n}\n";

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-cli-surface-{}-{id}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("app")).unwrap();
        fs::write(root.join("app/A.php"), SOURCE).unwrap();
        Self(root.canonicalize().unwrap())
    }

    fn raw(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_STATS", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_GITIGNORE")
            .env_remove("CALLGRAPH_NEXT")
            .env_remove("PHP_AST_HOME")
            .output()
            .expect("callgraph runs")
    }

    fn run(&self, args: &[&str]) -> String {
        let out = self.raw(args);
        assert!(
            out.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// A hibás hívás hibacsatornája: 2-es kód, üres kimenet.
    fn usage_error(&self, args: &[&str]) -> String {
        let out = self.raw(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        String::from_utf8(out.stderr).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_bare_form_with_a_show_option_or_selector_is_show() {
    let project = Project::new();
    // bemelegítés: a projekt-gráf az első hívásnál épül, az összehasonlított párok már ugyanazt az állapotot lássák
    project.run(&["show", "app"]);
    for args in [
        &["app", "--grep", "helper"][..],
        &["app/A.php::run", "--body"],
        &["app/A.php::run"],
        &["app", "--strings", "hello"],
        &["app/A.php", "--format", "api"],
        &["app/A.php", "--lines", "6-9"],
    ] {
        let with_show = project.run(&[&["show"][..], args].concat());
        let bare = project.run(args);
        assert!(!bare.trim().is_empty(), "{args:?}");
        assert_eq!(bare, with_show, "{args:?}");
    }
}

#[test]
fn a_bare_path_is_the_outline_and_json_stays_reachable() {
    let project = Project::new();
    let bare = project.run(&["app/A.php"]);
    if bare_path_is_show() {
        assert_eq!(bare, project.run(&["show", "app/A.php"]));
        assert!(bare.contains("class A"), "{bare}");
        assert!(!bare.starts_with('{'), "{bare}");
        assert!(!bare.contains("\"body\""), "{bare}");
    } else {
        assert!(bare.starts_with("{\"file\":"), "{bare}");
    }
    // a nyers JSON-sorok (metódustörzsekkel) a `--json`-nal, a `show` JSON-ja a `--format json`-nal
    let raw = project.run(&["app/A.php", "--json"]);
    assert!(raw.starts_with("{\"file\":"), "{raw}");
    assert!(raw.contains("\"body\""), "{raw}");
    assert!(
        project
            .run(&["app/A.php", "--no-cache"])
            .starts_with("{\"file\":")
    );
    let json = project.run(&["app/A.php", "--format", "json"]);
    assert!(json.trim_start().starts_with('['), "{json}");
}

#[test]
fn the_default_help_is_short_and_the_full_text_is_help_all() {
    let project = Project::new();
    let short = project.run(&["--help"]);
    assert!(short.chars().count() <= 2_100, "{}", short.chars().count());
    assert_eq!(short, project.run(&["-h"]));
    assert_eq!(short, project.run(&["help"]));
    assert_eq!(short, project.run(&["app", "--grep", "x", "--help"]));
    for needle in [
        "--grep <name>",
        "--body",
        "--uses <X>",
        "arch (",
        "callgraph trace <target>",
        "--effects [--full]",
        "callgraph help all",
    ] {
        assert!(short.contains(needle), "{needle}: {short}");
    }
    let full = project.run(&["help", "all"]);
    assert!(full.chars().count() > 20_000, "{}", full.chars().count());
    assert!(full.contains("Code generator"), "full help");
    let trace = project.run(&["help", "trace"]);
    assert!(trace.starts_with("callgraph trace <target>"), "{trace}");
    assert_eq!(trace, project.run(&["trace", "--help"]));
    assert!(project.run(&["help", "show"]).contains("|unused|"));
    let unknown = project.usage_error(&["help", "nope"]);
    assert!(unknown.contains("unknown help topic: nope"), "{unknown}");
}

#[test]
fn usage_errors_are_one_line_naming_the_option_and_the_fix() {
    let project = Project::new();
    assert_eq!(
        project.usage_error(&["app", "--grep", "x", "--bogus"]),
        "usage: unknown option --bogus for show (callgraph help show)\n"
    );
    assert_eq!(
        project.usage_error(&["trace", "x", "--full"]),
        "usage: --full needs --effects; try: callgraph trace <target> --effects --full (callgraph help trace)\n"
    );
    assert_eq!(
        project.usage_error(&["app", "--format", "nplus1"]),
        "usage: Unknown format: nplus1; use --format flow (branches, loops, N+1 marks)\n"
    );
    assert!(
        project
            .usage_error(&["app", "--format", "cycles"])
            .contains("--format arch")
    );
    for args in [
        &[][..],
        &["show"],
        &["app", "--grep"],
        &["app", "--depth", "0x"],
        &["trace"],
        &["trace", "x", "--efects"],
        &["trace", "x", "--to", "y", "--effects"],
        &["callers"],
        &["callers", "app/A.php::run", "--grep", "x"],
        &["locate"],
        &["field"],
        &["profile", "--bogus"],
        &["app", "--json", "--grep", "x"],
    ] {
        let error = project.usage_error(args);
        assert!(error.starts_with("usage: "), "{args:?}: {error}");
        assert_eq!(error.lines().count(), 1, "{args:?}: {error}");
        assert!(error.trim_end().chars().count() <= 200, "{args:?}: {error}");
    }
    assert!(
        project
            .usage_error(&["trace", "x", "--efects"])
            .contains("did you mean --effects?")
    );
    assert!(
        project
            .usage_error(&["callers", "app/A.php::run", "--grep", "x"])
            .contains("it is a show option: callgraph <path> --grep")
    );
}

#[test]
fn an_unknown_format_lists_the_real_formats() {
    let project = Project::new();
    let error = project.usage_error(&["app", "--format", "nope"]);
    assert_eq!(error.lines().count(), 1, "{error}");
    for name in [
        "outline", "api", "flow", "arch", "hotspots", "unused", "events", "summary",
    ] {
        assert!(error.contains(&format!("{name}|")), "{name}: {error}");
    }
    let typo = project.usage_error(&["app", "--format", "hotspot"]);
    assert!(typo.contains("did you mean hotspots?"), "{typo}");
}
