use super::super::params::{FrameworkView, OneOrMany, OutlineFormat};
use super::*;

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| (*x).to_owned()).collect()
}

fn root() -> ProjectRoot {
    ProjectRoot::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
        "cg".into(),
    )
    .unwrap()
}

#[test]
fn outline_maps_format_method_and_full() {
    let q = ShowQuery::outline(OutlineParams {
        path: "src/main.rs".into(),
        format: Some(OutlineFormat::Flow),
        method: Some("main".into()),
        full: true,
        ..OutlineParams::default()
    })
    .unwrap();
    let file = std::path::Path::new("src")
        .join("main.rs")
        .display()
        .to_string();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--full", "--format", "flow", &format!("{file}::main")])
    );
    let q = ShowQuery::outline(OutlineParams {
        path: "src".into(),
        ..OutlineParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--format", "outline", "src"])
    );
}

#[test]
fn outline_layout_maps_the_depth() {
    let q = ShowQuery::outline(OutlineParams {
        path: ".measure".into(),
        format: Some(OutlineFormat::Layout),
        depth: Some(2),
        ..OutlineParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--format", "layout", "--depth", "2", ".measure"])
    );
}

#[test]
fn method_body_selects_every_method() {
    let q = ShowQuery::method_body(MethodBodyParams {
        path: "Cargo.toml".into(),
        method: OneOrMany::Many(s(&["a", "", "b"])),
        ..MethodBodyParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--body", "Cargo.toml::a", "Cargo.toml::b"])
    );
    assert!(ShowQuery::method_body(MethodBodyParams::default()).is_err());
    let q = ShowQuery::method_body(MethodBodyParams {
        path: "Cargo.toml".into(),
        method: OneOrMany::One("a".into()),
        doc: true,
        ..MethodBodyParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--body", "--doc", "Cargo.toml::a"])
    );
    let q = ShowQuery::method_body(MethodBodyParams {
        path: "Cargo.toml".into(),
        method: OneOrMany::One("a".into()),
        raw: true,
        ..MethodBodyParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--body", "--raw", "Cargo.toml::a"])
    );
}

#[test]
fn method_body_lines_replace_the_method() {
    let q = ShowQuery::method_body(MethodBodyParams {
        path: "Cargo.toml".into(),
        lines: Some(" 10-20 ".into()),
        ..MethodBodyParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--lines", "10-20", "Cargo.toml"])
    );
    // metódussal a sáv a metódus törzsét szűkíti
    let q = ShowQuery::method_body(MethodBodyParams {
        path: "Cargo.toml".into(),
        method: OneOrMany::One("a".into()),
        lines: Some("10-20".into()),
        ..MethodBodyParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--body", "--lines", "10-20", "Cargo.toml::a"])
    );
    // üres `lines` + nincs metódus: hiba
    assert!(
        ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            lines: Some(String::new()),
            ..MethodBodyParams::default()
        })
        .is_err()
    );
}

#[test]
fn method_body_top_or_a_range_as_method_means_file_lines() {
    // `__top__` + sáv: a kért fájl-sorok (nem a top-level kód)
    for top in ["__top__", "__module__"] {
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            method: OneOrMany::One(top.into()),
            lines: Some("20-25".into()),
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--lines", "20-25", "Cargo.toml"])
        );
    }
    // a metódus helyére írt sáv: a fájl sorai
    for range in ["120-140", "L120-L140", "7"] {
        let q = ShowQuery::method_body(MethodBodyParams {
            path: "Cargo.toml".into(),
            method: OneOrMany::One(range.into()),
            ..MethodBodyParams::default()
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&["--lines", range, "Cargo.toml"])
        );
    }
    // valódi metódus + top: a metódus-ág marad
    let q = ShowQuery::method_body(MethodBodyParams {
        path: "Cargo.toml".into(),
        method: OneOrMany::Many(s(&["__top__", "run"])),
        lines: Some("1-5".into()),
        ..MethodBodyParams::default()
    })
    .unwrap();
    assert!(q.to_args(&root()).unwrap().contains(&"--body".to_owned()));
    // semmi: egysoros hiba a helyes hívással
    let error = ShowQuery::method_body(MethodBodyParams {
        path: "Cargo.toml".into(),
        ..MethodBodyParams::default()
    })
    .unwrap_err();
    assert!(error.contains("lines") && !error.contains('\n'), "{error}");
    assert!(!looks_like_range("run2") && !looks_like_range("L") && looks_like_range("l12"));
}

#[test]
fn find_callers_with_path_and_method_is_anchored_on_the_definition() {
    let q = ShowQuery::find_callers(FindCallersParams {
        path: Some("Cargo.toml".into()),
        method: Some("run".into()),
        depth: Some(2),
        ..FindCallersParams::default()
    })
    .unwrap();
    let root = root();
    assert_eq!(q.head(&root)[0], "callers");
    assert_eq!(q.head(&root).len(), 3);
    assert_eq!(
        q.to_args(&root).unwrap(),
        s(&["--def", "--depth", "2", "Cargo.toml::run"])
    );
    assert_eq!(q.symbol().as_deref(), Some("run"));
    // a teljes argumentumlista a CLI-n definíció-keresésként értelmeződik (a fájl a gyökérhez képest létezik)
    let mut args = q.head(&root);
    args.extend(q.to_args(&root).unwrap());
    assert!(matches!(
        crate::cli::CliArgs::parse(args).unwrap(),
        crate::cli::CliArgs::CallersOf { depth: 2, .. }
    ));
    // `full`: a `--full` kapcsoló; a névteres konténer (`Ns\Típus::metódus`) egyben marad a szelektorban
    let full = ShowQuery::find_callers(FindCallersParams {
        path: Some("Cargo.toml".into()),
        method: Some("App\\Services\\Mailer::send".into()),
        full: true,
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(
        full.to_args(&root).unwrap(),
        s(&[
            "--full",
            "--def",
            "--depth",
            "1",
            "Cargo.toml::App\\Services\\Mailer::send"
        ])
    );
    let mut args = full.head(&root);
    args.extend(full.to_args(&root).unwrap());
    match crate::cli::CliArgs::parse(args).unwrap() {
        crate::cli::CliArgs::CallersOf { method, full, .. } => {
            assert_eq!(method, "App\\Services\\Mailer::send");
            assert!(full);
        }
        other => panic!("{other:?}"),
    }
    // `method` fájl nélkül: hiba; üres `method`: a minta kell
    let no_path = FindCallersParams {
        method: Some("run".into()),
        ..FindCallersParams::default()
    };
    assert!(ShowQuery::find_callers(no_path).is_err());
    let blank = FindCallersParams {
        method: Some(" ".into()),
        ..FindCallersParams::default()
    };
    assert!(ShowQuery::find_callers(blank).is_err());
}

#[test]
fn find_callers_with_a_path_like_pattern_exposes_the_file_target() {
    let q = ShowQuery::find_callers(FindCallersParams {
        pattern: "app/Servces/Gateway.php::charge".into(),
        depth: Some(2),
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(
        q.file_target(),
        Some(("app/Servces/Gateway.php", "charge", "2"))
    );
    // a névteres típus és a reguláris kifejezés minta marad; a `path` + `method` mód nem minta-mód
    for pattern in ["App\\Services\\Gateway::charge", "(^|::)charge$", "charge"] {
        let q = ShowQuery::find_callers(FindCallersParams {
            pattern: pattern.into(),
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(q.file_target(), None, "{pattern}");
    }
    let anchored = ShowQuery::find_callers(FindCallersParams {
        path: Some("Cargo.toml".into()),
        method: Some("run".into()),
        ..FindCallersParams::default()
    })
    .unwrap();
    // a `path` + `method` mód fájlja is cél: a hiányzó fájl ugyanazt a hibát kapja, mint a minta-módban
    assert_eq!(anchored.file_target(), Some(("Cargo.toml", "run", "1")));
}

#[test]
fn find_callers_with_a_class_field_pattern_exposes_the_field_target() {
    let q = ShowQuery::find_callers(FindCallersParams {
        pattern: "Order.status".into(),
        depth: Some(2),
        full: true,
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(q.field_target(), Some(("Order.status", "2", true)));
    let namespaced = ShowQuery::find_callers(FindCallersParams {
        pattern: "App\\Models\\Order.status".into(),
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(
        namespaced.field_target(),
        Some(("App\\Models\\Order.status", "1", false))
    );
    // metódus, reguláris kifejezés, JS-kulcs, kisbetűs fogadó: minta marad
    for pattern in [
        "Order::status",
        "(^|::|\\.|->)status$",
        "useForm.js::submit",
        "order.status",
        "status",
    ] {
        let q = ShowQuery::find_callers(FindCallersParams {
            pattern: pattern.into(),
            ..FindCallersParams::default()
        })
        .unwrap();
        assert_eq!(q.field_target(), None, "{pattern}");
    }
    // rétegre bontva / szűrve a mező-mód nem él
    let by_layer = ShowQuery::find_callers(FindCallersParams {
        pattern: "Order.status".into(),
        by_layer: true,
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(by_layer.field_target(), None);
    let anchored = ShowQuery::find_callers(FindCallersParams {
        path: Some("app/Order.php".into()),
        method: Some("status".into()),
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(anchored.field_target(), None);
}

#[test]
fn find_callers_compact_becomes_the_compact_flag() {
    let q = ShowQuery::find_callers(FindCallersParams {
        pattern: "execute".into(),
        depth: Some(2),
        compact: true,
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--grep", "execute", "--depth", "2", "--compact", "."])
    );
}

#[test]
fn find_callers_validates_depth_and_defaults_to_root() {
    let q = ShowQuery::find_callers(FindCallersParams {
        pattern: "Repo::find".into(),
        depth: Some(3),
        guess: true,
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--grep", "Repo::find", "--depth", "3", "--guess", "."])
    );
    for depth in [0, 6] {
        let p = FindCallersParams {
            pattern: "x".into(),
            depth: Some(depth),
            ..FindCallersParams::default()
        };
        assert!(ShowQuery::find_callers(p).is_err());
    }
    assert!(ShowQuery::find_callers(FindCallersParams::default()).is_err());
}

#[test]
fn search_and_framework_views_map_to_flags() {
    let q = ShowQuery::search(SearchParams {
        kind: SearchKind::Constants,
        pattern: "STATUS".into(),
        path: Some("src".into()),
        project: Some("alias".into()),
        layer: None,
        full: false,
        limit: None,
    })
    .unwrap();
    assert_eq!(q.project.as_deref(), Some("alias"));
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--const", "STATUS", "src"])
    );
    let q = ShowQuery::framework_view(FrameworkViewParams {
        view: FrameworkView::Routes,
        path: "src".into(),
        project: None,
        full: false,
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--format", "routes", "src"])
    );
}

#[test]
fn layer_params_map_to_the_layer_flags() {
    let q = ShowQuery::outline(OutlineParams {
        path: "src".into(),
        layer: Some("service".into()),
        ..OutlineParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--format", "outline", "--layer", "service", "src"])
    );
    let q = ShowQuery::find_callers(FindCallersParams {
        pattern: "Repo::find".into(),
        depth: Some(2),
        layer: Some("controller".into()),
        by_layer: true,
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&[
            "--grep",
            "Repo::find",
            "--depth",
            "2",
            "--by-layer",
            "--layer",
            "controller",
            "."
        ])
    );
    let q = ShowQuery::search(SearchParams {
        kind: SearchKind::Strings,
        pattern: "x".into(),
        path: None,
        project: None,
        layer: Some(" ".into()),
        full: false,
        limit: None,
    })
    .unwrap();
    assert_eq!(q.to_args(&root()).unwrap(), s(&["--strings", "x", "."]));
}

#[test]
fn search_uses_maps_to_the_uses_flag() {
    let q = ShowQuery::search(SearchParams {
        kind: SearchKind::Uses,
        pattern: "Order.status".into(),
        path: None,
        project: None,
        layer: None,
        full: true,
        limit: None,
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--full", "--uses", "Order.status", "."])
    );
}

#[test]
fn search_limit_maps_to_the_limit_flag_unless_full() {
    let params = |full| SearchParams {
        kind: SearchKind::Strings,
        pattern: "label".into(),
        path: Some("BigSamples.js".into()),
        project: None,
        layer: None,
        full,
        limit: Some(5),
    };
    let q = ShowQuery::search(params(false)).unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--strings", "label", "--limit", "5", "BigSamples.js"])
    );
    let q = ShowQuery::search(params(true)).unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--full", "--strings", "label", "BigSamples.js"])
    );
}

#[test]
fn notes_maps_to_the_notes_flag() {
    let q = ShowQuery::notes(NotesParams {
        pattern: Some("cache".into()),
        path: Some("src".into()),
        project: None,
    })
    .unwrap();
    assert_eq!(q.to_args(&root()).unwrap(), s(&["--notes", "cache", "src"]));
    let q = ShowQuery::notes(NotesParams::default()).unwrap();
    assert_eq!(q.to_args(&root()).unwrap(), s(&["--notes", "", "."]));
}

#[test]
fn locate_maps_terms_after_a_separator() {
    let q = ShowQuery::locate(LocateParams {
        terms: OneOrMany::Many(s(&["RefundController", " ", "-odd"])),
        project: Some("alias".into()),
        all: true,
    })
    .unwrap();
    assert_eq!(q.project.as_deref(), Some("alias"));
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--all", "--", "RefundController", "-odd"])
    );
    let head = q.head(&root());
    assert_eq!(head[0], "locate");
    assert!(!head.contains(&"--label".to_owned()), "{head:?}");
    let show = ShowQuery::notes(NotesParams::default()).unwrap();
    assert_eq!(show.head(&root())[0], "show");
    assert!(show.head(&root()).contains(&"--label".to_owned()));
    assert!(ShowQuery::locate(LocateParams::default()).is_err());
}

/// A használati mérés szimbóluma: metódusnevek, hívó-minta, egyetlen azonosítós keresés; a `locate`, a
/// szabad szöveges keresés és a jegyzet-minta nem.
#[test]
fn the_symbol_names_methods_patterns_and_single_identifiers() {
    let body = ShowQuery::method_body(MethodBodyParams {
        path: "app/Order.php".into(),
        method: OneOrMany::Many(s(&["cancel", "refund"])),
        ..MethodBodyParams::default()
    })
    .unwrap();
    assert_eq!(body.symbol().as_deref(), Some("cancel refund"));
    let callers = ShowQuery::find_callers(FindCallersParams {
        pattern: "Order::cancel".into(),
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(callers.symbol().as_deref(), Some("Order::cancel"));
    let search = |kind, pattern: &str| {
        ShowQuery::search(SearchParams {
            kind,
            pattern: pattern.into(),
            path: None,
            project: None,
            layer: None,
            full: false,
            limit: None,
        })
        .unwrap()
        .symbol()
    };
    assert_eq!(
        search(SearchKind::Constants, "STATUS_ACTIVE").as_deref(),
        Some("STATUS_ACTIVE")
    );
    assert_eq!(search(SearchKind::Strings, "Order not found"), None);
    let outline = ShowQuery::outline(OutlineParams {
        path: "app".into(),
        ..OutlineParams::default()
    })
    .unwrap();
    assert_eq!(outline.symbol(), None);
    let notes = ShowQuery::notes(NotesParams {
        pattern: Some("refund".into()),
        ..NotesParams::default()
    })
    .unwrap();
    assert_eq!(notes.symbol(), None);
    let locate = ShowQuery::locate(LocateParams {
        terms: OneOrMany::One("--grep".into()),
        ..LocateParams::default()
    })
    .unwrap();
    assert_eq!(locate.symbol(), None);
}

#[test]
fn field_maps_the_target_and_rejects_other_shapes() {
    let query = ShowQuery::field(FieldParams {
        target: " Client.phone ".into(),
        project: Some("shop".into()),
    })
    .unwrap();
    assert_eq!(query.head(&root())[0], "field");
    assert!(!query.head(&root()).contains(&"--label".to_owned()));
    assert_eq!(query.to_args(&root()).unwrap(), s(&["Client.phone"]));
    assert_eq!(query.project.as_deref(), Some("shop"));
    assert_eq!(query.symbol(), None);
    for bad in ["", "Client", "--project", "Client.pho ne"] {
        let q = ShowQuery::field(FieldParams {
            target: bad.into(),
            project: None,
        });
        assert!(q.is_err(), "{bad}");
    }
}

#[test]
fn impact_maps_the_range_staged_and_depth() {
    let head = ShowQuery::impact(ImpactParams::default()).unwrap();
    assert_eq!(head.head(&root())[0], "impact");
    assert!(!head.head(&root()).contains(&"--label".to_owned()));
    assert_eq!(head.to_args(&root()).unwrap(), Vec::<String>::new());
    let range = ShowQuery::impact(ImpactParams {
        diff: Some(" main...HEAD ".into()),
        depth: Some(2),
        ..ImpactParams::default()
    })
    .unwrap();
    assert_eq!(
        range.to_args(&root()).unwrap(),
        s(&["--diff", "main...HEAD", "--depth", "2"])
    );
    let staged = ShowQuery::impact(ImpactParams {
        diff: Some("main".into()),
        staged: true,
        ..ImpactParams::default()
    })
    .unwrap();
    assert_eq!(staged.to_args(&root()).unwrap(), s(&["--staged"]));
    for bad in ["-", "--output=x"] {
        let q = ShowQuery::impact(ImpactParams {
            diff: Some(bad.into()),
            ..ImpactParams::default()
        });
        assert!(q.is_err(), "{bad}");
    }
    for depth in [0, 4] {
        let q = ShowQuery::impact(ImpactParams {
            depth: Some(depth),
            ..ImpactParams::default()
        });
        assert!(q.is_err(), "{depth}");
    }
    assert_eq!(head.symbol(), None);
}

#[test]
fn escaping_targets_are_rejected() {
    let q = ShowQuery::outline(OutlineParams {
        path: "../etc".into(),
        ..OutlineParams::default()
    })
    .unwrap();
    assert!(q.to_args(&root()).is_err());
}

#[test]
fn a_dash_pattern_goes_in_the_equals_form_so_it_is_not_read_as_a_flag() {
    for (kind, flag) in [
        (SearchKind::Uses, "--uses"),
        (SearchKind::Strings, "--strings"),
        (SearchKind::Constants, "--const"),
    ] {
        let q = ShowQuery::search(SearchParams {
            kind,
            pattern: "--z-modal".into(),
            path: None,
            project: None,
            layer: None,
            full: false,
            limit: None,
        })
        .unwrap();
        assert_eq!(
            q.to_args(&root()).unwrap(),
            s(&[&format!("{flag}=--z-modal"), "."])
        );
    }
    // a szóközös minta külön argumentum marad (egy argv elem): a `uses` adja a „egy nevet vár” sort
    let q = ShowQuery::search(SearchParams {
        kind: SearchKind::Uses,
        pattern: "two words".into(),
        path: None,
        project: None,
        layer: None,
        full: false,
        limit: None,
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--uses", "two words", "."])
    );
}

#[test]
fn find_callers_with_a_module_method_and_no_path_is_the_bare_callers_form() {
    let q = ShowQuery::find_callers(FindCallersParams {
        method: Some("dominators::must_pass".into()),
        ..FindCallersParams::default()
    })
    .unwrap();
    assert_eq!(
        q.to_args(&root()).unwrap(),
        s(&["--depth", "1", "dominators::must_pass"])
    );
    // egyetlen név fájl nélkül továbbra is hiba
    assert!(
        ShowQuery::find_callers(FindCallersParams {
            method: Some("must_pass".into()),
            ..FindCallersParams::default()
        })
        .is_err()
    );
}
