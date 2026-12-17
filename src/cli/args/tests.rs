use super::*;

fn parse(a: &[&str]) -> Result<CliArgs> {
    CliArgs::parse(a.iter().map(|s| s.to_string()))
}

#[test]
fn requires_at_least_one_path_for_analysis() {
    assert!(parse(&[]).is_err());
    assert!(parse(&["--no-cache"]).is_err());
    assert_eq!(
        parse(&["a", "--json"]).unwrap(),
        CliArgs::Analyze {
            paths: vec![PathBuf::from("a")],
            lang: None,
            cache: None,
            no_cache: false
        }
    );
    // a puszta út nézete egyetlen kapcsolón múlik (`bare_path_is_show`): outline vagy a régi nyers JSON
    assert_eq!(
        matches!(parse(&["a"]).unwrap(), CliArgs::Show { .. }),
        bare_path_is_show()
    );
    assert_eq!(
        matches!(parse(&["a"]).unwrap(), CliArgs::Analyze { .. }),
        !bare_path_is_show()
    );
}

#[test]
fn the_bare_form_with_a_show_option_or_selector_is_show() {
    let show = |a: &[&str]| match parse(a).unwrap() {
        CliArgs::Show {
            paths,
            format,
            grep,
            body,
            depth,
            ..
        } => (paths, format, grep, body, depth),
        other => panic!("{a:?}: {other:?}"),
    };
    let path = |p: &str| vec![PathBuf::from(p)];
    assert_eq!(
        show(&[".", "--grep", "save", "--depth", "2"]),
        (path("."), "outline".into(), Some("save".into()), false, 2)
    );
    assert_eq!(
        show(&["app", "--format", "arch"]),
        (path("app"), "arch".into(), None, false, 1)
    );
    assert_eq!(
        show(&["a.php::m", "--body"]),
        (path("a.php::m"), "outline".into(), None, true, 1)
    );
    // a szelektor magában, Windows-úttal is
    assert_eq!(show(&["a.php::m"]).0, path("a.php::m"));
    assert_eq!(
        show(&["C:\\app\\Order.php::save"]).0,
        path("C:\\app\\Order.php::save")
    );
    assert_eq!(show(&["C:\\app\\Order.php", "--format", "json"]).1, "json");
    // ugyanaz, mint a `show` szóval
    assert_eq!(
        parse(&["app", "--strings", "x", "--full"]).unwrap(),
        parse(&["show", "app", "--strings", "x", "--full"]).unwrap()
    );
    assert!(matches!(
        parse(&["app", "--uses", "Order.status"]).unwrap(),
        CliArgs::Touches { .. }
    ));
    // a nyers JSON kapcsolója erősebb: mellette a show-kapcsoló hiba, nem néma JSON
    assert!(parse(&["app", "--no-cache", "--grep", "x"]).is_err());
}

fn usage_error(a: &[&str]) -> String {
    match parse(a) {
        Err(CallgraphError::Usage(text)) => text,
        other => panic!("{a:?}: {other:?}"),
    }
}

#[test]
fn usage_errors_are_one_short_line() {
    for args in [
        &[][..],
        &["--bogus"],
        &["show"],
        &["show", "a.php", "--bogus"],
        &["a.php", "--bogus"],
        &["app", "--grep"],
        &["app", "--depth", "x"],
        &["app", "--format", "nplus1"],
        &["trace"],
        &["trace", "x", "--full"],
        &["trace", "x", "--bogus"],
        &["callers"],
        &["callers", "a::b", "--grep", "x"],
        &["locate"],
        &["field"],
        &["impact", "--depth", "9"],
        &["profile", "--bogus"],
        &["hook"],
        &["setup", "x"],
        &["mcp", "x"],
        &["prune", "--bogus"],
        &["note"],
        &["rename"],
        &["stats", "--days", "0"],
        &["a", "--lang"],
        &["a", "--json", "--grep", "x"],
    ] {
        let text = usage_error(args);
        assert!(text.chars().count() <= 200, "{args:?}: {text}");
        assert!(!text.contains('\n'), "{args:?}: {text}");
    }
    assert_eq!(
        usage_error(&["a.php", "--grep", "x", "--bogus"]),
        crate::t!(
            "unknown option --bogus for show (callgraph help show)",
            "ismeretlen kapcsoló: --bogus (show) (callgraph help show)"
        )
    );
    assert!(usage_error(&["app", "--format", "nplus1"]).contains("--format flow"));
    assert!(usage_error(&["app", "--format", "cycles"]).contains("--format arch"));
    assert!(usage_error(&["trace", "x", "--full"]).contains("--effects"));
}

#[test]
fn help_takes_a_topic() {
    let topic = |a: &[&str]| match parse(a).unwrap() {
        CliArgs::Help { topic } => topic,
        other => panic!("{a:?}: {other:?}"),
    };
    assert_eq!(topic(&["help", "all"]), Some("all".to_owned()));
    assert_eq!(topic(&["help", "trace"]), Some("trace".to_owned()));
    assert_eq!(topic(&["trace", "--help"]), Some("trace".to_owned()));
    assert_eq!(topic(&["app", "--grep", "x", "-h"]), None);
    assert!(parse(&["help", "nope"]).is_err());
    assert_eq!(parse(&["gen", "--help"]).unwrap(), CliArgs::GenHelp);
}

#[test]
fn parses_cache_flags() {
    let a = parse(&["--cache", "c.jsonl", "x", "--no-cache"]).unwrap();
    assert_eq!(
        a,
        CliArgs::Analyze {
            paths: vec![PathBuf::from("x")],
            lang: None,
            cache: Some(PathBuf::from("c.jsonl")),
            no_cache: true
        }
    );
    assert!(parse(&["x", "--cache"]).is_err());
    assert!(matches!(
        parse(&["--cache=d.jsonl", "y"]).unwrap(),
        CliArgs::Analyze { cache: Some(_), .. }
    ));
}

#[test]
fn parses_and_validates_language_filter() {
    assert_eq!(
        parse(&["--lang", "php, css", "src"]).unwrap(),
        CliArgs::Analyze {
            paths: vec![PathBuf::from("src")],
            lang: Some(vec!["php".into(), "css".into()]),
            cache: None,
            no_cache: false,
        }
    );
    assert!(parse(&["--lang=wat", "src"]).is_err());
    assert!(parse(&["--lang", "php,", "src"]).is_err());
}

#[test]
fn parses_prune() {
    assert_eq!(
        parse(&["prune"]).unwrap(),
        CliArgs::Prune {
            paths: vec![],
            cache: None,
            dry_run: false
        }
    );
    assert_eq!(
        parse(&["prune", "--cache", "c.jsonl", "--dry-run"]).unwrap(),
        CliArgs::Prune {
            paths: vec![],
            cache: Some(PathBuf::from("c.jsonl")),
            dry_run: true
        }
    );
    assert!(parse(&["prune", "--bogus"]).is_err());
}

#[test]
fn parses_the_compact_switch() {
    let compact = |a: &[&str]| match parse(a).unwrap() {
        CliArgs::Show { compact, .. } => compact,
        other => panic!("{other:?}"),
    };
    assert!(!compact(&["show", "--grep", "x", "--depth", "2", "src"]));
    assert!(compact(&[
        "show",
        "--grep",
        "x",
        "--depth",
        "2",
        "--compact",
        "src"
    ]));
}

#[test]
fn parses_body_modes() {
    let mode = |a: &[&str]| match parse(a).unwrap() {
        CliArgs::Show {
            body, body_mode, ..
        } => (body, body_mode),
        other => panic!("{other:?}"),
    };
    assert_eq!(mode(&["show", "a.php::m"]), (false, BodyMode::Compact));
    assert_eq!(
        mode(&["show", "--body", "a.php::m"]),
        (true, BodyMode::Compact)
    );
    assert_eq!(
        mode(&["show", "--body", "--doc", "a.php::m"]),
        (true, BodyMode::Doc)
    );
    // a --doc / --raw magában is --body; a --raw erősebb
    assert_eq!(mode(&["show", "--raw", "a.php::m"]), (true, BodyMode::Raw));
    assert_eq!(
        mode(&["show", "--raw", "--doc", "a.php::m"]),
        (true, BodyMode::Raw)
    );
}

#[test]
fn a_directory_view_without_a_path_runs_on_the_project_root() {
    let paths = |a: &[&str]| match parse(a).unwrap() {
        CliArgs::Show { paths, .. } => paths,
        other => panic!("{other:?}"),
    };
    let dot = vec![PathBuf::from(".")];
    for format in ["hotspots", "arch", "unused", "clusters", "routes", "events"] {
        assert_eq!(paths(&["show", "--format", format]), dot, "{format}");
    }
    assert_eq!(paths(&["show", "--format=arch", "--full"]), dot);
    assert_eq!(
        paths(&["show", "--project", "/p", "--format", "hotspots"]),
        vec![PathBuf::from("/p")]
    );
    // a fájl-nézetek (és a formátum nélküli `show`) útja továbbra is kötelező
    assert!(parse(&["show"]).is_err());
    assert!(parse(&["show", "--full"]).is_err());
    for format in ["outline", "flow", "json", "mermaid", "api"] {
        assert!(parse(&["show", "--format", format]).is_err(), "{format}");
    }
}

#[test]
fn layer_switches_without_a_path_run_on_the_project_root() {
    let paths = |a: &[&str]| match parse(a).unwrap() {
        CliArgs::Show { paths, .. } => paths,
        other => panic!("{other:?}"),
    };
    let dot = vec![PathBuf::from(".")];
    assert_eq!(paths(&["show", "--layer", "service"]), dot);
    assert_eq!(paths(&["show", "--layers"]), dot);
    assert_eq!(paths(&["show", "--by-layer", "--grep", "x"]), dot);
    assert_eq!(
        paths(&["show", "--project", "/p", "--layer", "service"]),
        vec![PathBuf::from("/p")]
    );
    // útvonallal változatlan
    assert_eq!(
        paths(&["show", "--layers", "src"]),
        vec![PathBuf::from("src")]
    );
    // réteg-kapcsoló nélkül továbbra is használati hiba
    assert!(parse(&["show"]).is_err());
    assert!(parse(&["show", "--project", "/p"]).is_err());
    assert!(parse(&["show", "--grep", "x"]).is_err());
}

#[test]
fn parses_note_subcommands() {
    assert_eq!(
        parse(&[
            "note",
            "add",
            "a.rs::run",
            "slow",
            "path",
            "--project",
            "sp"
        ])
        .unwrap(),
        CliArgs::Note {
            action: NoteAction::Add {
                target: "a.rs::run".into(),
                text: "slow path".into()
            },
            project: Some("sp".into())
        }
    );
    assert_eq!(
        parse(&["note", "add", "a.rs", "--", "-1 is a sentinel"]).unwrap(),
        CliArgs::Note {
            action: NoteAction::Add {
                target: "a.rs".into(),
                text: "-1 is a sentinel".into()
            },
            project: None
        }
    );
    assert_eq!(
        parse(&["note", "list", "--project=/x", "src"]).unwrap(),
        CliArgs::Note {
            action: NoteAction::List {
                path: Some("src".into())
            },
            project: Some("/x".into())
        }
    );
    assert_eq!(
        parse(&["note", "rm", "ab12cd34"]).unwrap(),
        CliArgs::Note {
            action: NoteAction::Rm {
                id: "ab12cd34".into()
            },
            project: None
        }
    );
    assert!(parse(&["note"]).is_err());
    assert!(parse(&["note", "add", "a.rs"]).is_err());
    assert!(parse(&["note", "rm"]).is_err());
    assert!(parse(&["note", "list", "--bogus"]).is_err());
    assert!(matches!(
        parse(&["show", "src", "--notes", "cache"]).unwrap(),
        CliArgs::Show { notes: Some(n), .. } if n == "cache"
    ));
}

#[test]
fn parses_refresh() {
    assert_eq!(
        parse(&["refresh"]).unwrap(),
        CliArgs::Refresh {
            paths: vec![],
            project: None,
            background: false
        }
    );
    assert_eq!(
        parse(&["refresh", "--background", "--project", "sp", "a.php", "src"]).unwrap(),
        CliArgs::Refresh {
            paths: vec![PathBuf::from("a.php"), PathBuf::from("src")],
            project: Some("sp".into()),
            background: true
        }
    );
    assert_eq!(
        parse(&["refresh", "--project=/x", "--", "-odd.php"]).unwrap(),
        CliArgs::Refresh {
            paths: vec![PathBuf::from("-odd.php")],
            project: Some("/x".into()),
            background: false
        }
    );
    assert!(parse(&["refresh", "--bogus"]).is_err());
    assert!(parse(&["refresh", "--project="]).is_err());
}

#[test]
fn parses_locate() {
    assert_eq!(
        parse(&[
            "locate",
            "RefundController",
            "--all",
            "--project",
            "sp",
            "refund"
        ])
        .unwrap(),
        CliArgs::Locate {
            terms: vec!["RefundController".into(), "refund".into()],
            all: true,
            project: Some("sp".into()),
        }
    );
    assert_eq!(
        parse(&["locate", "--project=/x", "--", "-odd"]).unwrap(),
        CliArgs::Locate {
            terms: vec!["-odd".into()],
            all: false,
            project: Some("/x".into()),
        }
    );
    assert!(parse(&["locate"]).is_err());
    assert!(parse(&["locate", "--all"]).is_err());
    // egy ismeretlen `--név` kifejezés (CSS custom property), az ismert kapcsolók kapcsolók maradnak
    assert_eq!(
        parse(&["locate", "--orange-500", "--all", "x"]).unwrap(),
        CliArgs::Locate {
            terms: vec!["--orange-500".into(), "x".into()],
            all: true,
            project: None,
        }
    );
    assert!(parse(&["locate", "x", "-b"]).is_err());
    assert!(parse(&["locate", "x", "--project"]).is_err());
    assert!(parse(&["locate", "x", "--project="]).is_err());
}

#[test]
fn no_gitignore_is_taken_anywhere_before_the_separator() {
    let mut args: Vec<String> = ["show", "--no-gitignore", "src", "--no-gitignore"]
        .map(String::from)
        .to_vec();
    assert!(take_no_gitignore(&mut args));
    assert_eq!(args, ["show", "src"]);
    let mut args: Vec<String> = ["locate", "--", "--no-gitignore"]
        .map(String::from)
        .to_vec();
    assert!(!take_no_gitignore(&mut args));
    assert_eq!(args.len(), 3);
    let mut args: Vec<String> = ["--no-gitignore", "locate", "x", "--", "--no-gitignore"]
        .map(String::from)
        .to_vec();
    assert!(take_no_gitignore(&mut args));
    assert_eq!(args, ["locate", "x", "--", "--no-gitignore"]);
}

#[test]
fn parses_hook() {
    assert_eq!(
        parse(&["hook", "post-edit"]).unwrap(),
        CliArgs::Hook {
            action: HookAction::PostEdit,
            settings: None
        }
    );
    assert_eq!(
        parse(&["hook", "install", "--settings", "/s.json"]).unwrap(),
        CliArgs::Hook {
            action: HookAction::Install,
            settings: Some(PathBuf::from("/s.json"))
        }
    );
    assert_eq!(
        parse(&["hook", "--settings=/s.json", "uninstall"]).unwrap(),
        CliArgs::Hook {
            action: HookAction::Uninstall,
            settings: Some(PathBuf::from("/s.json"))
        }
    );
    assert!(parse(&["hook"]).is_err());
    assert!(parse(&["hook", "bogus"]).is_err());
    assert!(parse(&["hook", "status", "install"]).is_err());
}

#[test]
fn parses_version_and_self_update() {
    assert_eq!(parse(&["--version"]).unwrap(), CliArgs::Version);
    assert_eq!(parse(&["-V"]).unwrap(), CliArgs::Version);
    assert_eq!(parse(&["version"]).unwrap(), CliArgs::Version);
    for flag in ["--help", "-h", "help"] {
        assert_eq!(parse(&[flag]).unwrap(), CliArgs::Help { topic: None });
    }
    // több argumentummal a `version` egy út (mint eddig): a puszta alak szabálya szerint
    assert_eq!(
        matches!(parse(&["version", "x"]).unwrap(), CliArgs::Show { .. }),
        bare_path_is_show()
    );
    assert_eq!(
        parse(&["mcp"]).unwrap(),
        CliArgs::Mcp {
            auto_update: false,
            allow: Vec::new()
        }
    );
    assert_eq!(
        parse(&["mcp", "--auto-update"]).unwrap(),
        CliArgs::Mcp {
            auto_update: true,
            allow: Vec::new()
        }
    );
    assert_eq!(
        parse(&[
            "mcp",
            "--allow",
            "../android",
            "--auto-update",
            "--allow=/tmp/x"
        ])
        .unwrap(),
        CliArgs::Mcp {
            auto_update: true,
            allow: vec!["../android".to_owned(), "/tmp/x".to_owned()]
        }
    );
    assert_eq!(
        parse(&["setup", "--client", "claude,cursor", "--dry-run", "--user"]).unwrap(),
        CliArgs::Setup {
            clients: vec![crate::setup::Client::Claude, crate::setup::Client::Cursor],
            project: None,
            user: true,
            dry_run: true,
            uninstall: false
        }
    );
    assert!(matches!(
        parse(&["setup", "--project=/p", "--uninstall", "--yes"]).unwrap(),
        CliArgs::Setup {
            uninstall: true,
            ..
        }
    ));
    assert!(parse(&["setup", "--client", "nope"]).is_err());
    assert!(parse(&["setup", "--user", "--project", "/p"]).is_err());
    assert!(parse(&["setup", "x"]).is_err());
    assert!(parse(&["mcp", "--allow"]).is_err());
    assert!(parse(&["mcp", "x"]).is_err());
    assert!(parse(&["mcp", "--auto-update", "x"]).is_err());
    assert!(parse(&["mcp", "x", "--auto-update"]).is_err());
    assert_eq!(
        parse(&["self-update", "--check"]).unwrap(),
        CliArgs::Skill {
            command: "self-update".into(),
            args: vec!["--check".into()]
        }
    );
}

#[test]
fn callers_with_an_existing_file_is_anchored_on_the_definition() {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let file = PathBuf::from(manifest).join("Cargo.toml");
    let target = format!("{}::main", file.display());
    assert_eq!(
        parse(&["callers", target.as_str(), "--depth", "2"]).unwrap(),
        CliArgs::CallersOf {
            file: file.clone(),
            method: "main".into(),
            depth: 2,
            project: None,
            full: false,
        }
    );
    // `--full`: a kimeneti korlát nélkül; a névteres konténer (`Ns\Típus::metódus`) egyben marad
    let namespaced = format!("{}::App\\Services\\Mailer::send", file.display());
    assert_eq!(
        parse(&["callers", "--full", namespaced.as_str()]).unwrap(),
        CliArgs::CallersOf {
            file: file.clone(),
            method: "App\\Services\\Mailer::send".into(),
            depth: 1,
            project: None,
            full: true,
        }
    );
    // projekt-relatív út, a cél a kapcsolók után áll; a metódus `Konténer::név` is lehet
    let src = PathBuf::from(manifest).join("src");
    let project = src.to_string_lossy().into_owned();
    assert_eq!(
        parse(&[
            "callers",
            "--project",
            project.as_str(),
            "main.rs::Type::run"
        ])
        .unwrap(),
        CliArgs::CallersOf {
            file: src.join("main.rs"),
            method: "Type::run".into(),
            depth: 1,
            project: Some(src.clone()),
            full: false,
        }
    );
    // nem létező fájl: minta-keresés (JSON-sorok); `--def`-fel hiba
    assert!(matches!(
        parse(&["callers", "Order::cancel"]).unwrap(),
        CliArgs::Callers { depth: 1, .. }
    ));
    assert!(matches!(
        parse(&["callers", "useForm.js::submit", "--depth=3"]).unwrap(),
        CliArgs::Callers { depth: 3, .. }
    ));
    assert!(parse(&["callers", "--def", "missing.rs::run"]).is_err());
    // `Osztály.mező`: a mező írói és azok hívói — üres fájllal, a teljes cél a `method`-ban
    for target in ["Order.status", "App\\Models\\Order.status"] {
        assert_eq!(
            parse(&["callers", target, "--depth", "2"]).unwrap(),
            CliArgs::CallersOf {
                file: PathBuf::new(),
                method: target.into(),
                depth: 2,
                project: None,
                full: false,
            },
            "{target}"
        );
    }
    // kisbetűs bal oldal, `::`, reguláris jel, JSON / réteg szerinti kimenet: minta marad
    for argv in [
        vec!["callers", "order.status"],
        vec!["callers", "useForm.submit"],
        vec!["callers", "Order::status"],
        vec!["callers", "(Order|Invoice).status"],
        vec!["callers", "Order.status.code"],
        vec!["callers", "Order.status", "--format", "json"],
        vec!["callers", "Order.status", "--by-layer"],
    ] {
        assert!(
            matches!(parse(&argv).unwrap(), CliArgs::Callers { .. }),
            "{argv:?}"
        );
    }
    // a `--by-layer` a minta-keresésé
    assert!(matches!(
        parse(&["callers", target.as_str(), "--by-layer"]).unwrap(),
        CliArgs::Callers { by_layer: true, .. }
    ));
    assert!(parse(&["callers"]).is_err());
    assert!(parse(&["callers", "a", "b"]).is_err());
    assert!(parse(&["callers", "a", "--depth", "0"]).is_err());
}

#[test]
fn a_callers_pattern_with_a_path_on_the_left_is_recognised() {
    // `/` a bal oldalon, vagy forrás-kiterjesztés (Windows-úttal, nagybetűs kiterjesztéssel is)
    assert_eq!(
        path_like_target("app/Payments/PaymentGateway.php::charge"),
        Some(("app/Payments/PaymentGateway.php", "charge"))
    );
    assert_eq!(
        path_like_target("useForm.js::submit"),
        Some(("useForm.js", "submit"))
    );
    assert_eq!(
        path_like_target("app\\Payments\\Gateway.PHP::charge"),
        Some(("app\\Payments\\Gateway.PHP", "charge"))
    );
    assert_eq!(
        path_like_target("src/store::save"),
        Some(("src/store", "save"))
    );
    // a metódus `Konténer::név` is lehet: a fájl az első `::` előtti rész
    assert_eq!(
        path_like_target("app/X.php::App\\Svc::run"),
        Some(("app/X.php", "App\\Svc::run"))
    );
    // nem út: típus, névteres típus, reguláris minta, ismeretlen kiterjesztés, hiányzó fél
    for pattern in [
        "Order::cancel",
        "App\\Services\\Mailer::send",
        "(^|::|\\.|->)save$",
        "a/(b|c).php::run",
        "Order.status::x",
        ".php::run",
        "app/X.php::",
        "app/X.php",
        "save",
    ] {
        assert_eq!(path_like_target(pattern), None, "{pattern}");
    }
    // a nem létező, fájlnak látszó cél az elemzésnél minta marad (a parancs dönt nulla találatnál)
    assert!(matches!(
        parse(&["callers", "app/Payments/PaymentGateway.php::charge"]).unwrap(),
        CliArgs::Callers { .. }
    ));
}
