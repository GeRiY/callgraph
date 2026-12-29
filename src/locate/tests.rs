//! A locate egységtesztjei: szavakra bontás, egyes / többes szám, kifejezés-előkészítés, egyezés-fajták, rangsor.

use super::callers::{CallerCounts, Callers};
use super::matcher::{Hit, Kind, Matcher, Symbol};
use super::rank::{FileMatch, rank, score};
use super::reasons::{Budget, group, pick, pick_specific};
use super::terms::{Term, TermKind, drop_stopwords, same_word, split_member, words};
use crate::model::{Call, Container, FileGraph, Method, Property, StringLit};

fn w(text: &str) -> Vec<String> {
    words(text)
}

#[test]
fn splits_camel_pascal_snake_kebab_and_dots() {
    assert_eq!(w("processRefund"), ["process", "refund"]);
    assert_eq!(w("RefundJob"), ["refund", "job"]);
    assert_eq!(w("refunds_table"), ["refunds", "table"]);
    assert_eq!(w("process-refund"), ["process", "refund"]);
    assert_eq!(w("orders.show"), ["orders", "show"]);
    assert_eq!(w("HTTPServer"), ["http", "server"]);
    assert_eq!(
        w("App\\Services\\RefundService"),
        ["app", "services", "refund", "service"]
    );
    assert_eq!(w("md5Hash"), ["md5", "hash"]);
    assert_eq!(w("PAYMENT_STATUS"), ["payment", "status"]);
    assert!(w("__").is_empty());
}

#[test]
fn plural_tolerance_is_symmetric_and_simple() {
    assert!(same_word("refund", "refunds"));
    assert!(same_word("refunds", "refund"));
    assert!(same_word("status", "statuses"));
    assert!(same_word("category", "categories"));
    assert!(same_word("box", "boxes"));
    assert!(!same_word("refund", "refunded"));
    assert!(!same_word("order", "border"));
    assert!(!same_word("a", "as"), "one-letter words have no plural");
}

#[test]
fn terms_are_trimmed_split_lowercased_and_deduplicated() {
    // szóköz nélkül vessző mentén bontva (régebben a szóköz is bontott: most egy szóközös elem egyetlen kifejezés)
    let terms = Term::parse_all(&["'RefundController'", "refund,Refund,payment_status", ""]);
    let raw: Vec<&str> = terms.iter().map(|t| t.raw.as_str()).collect();
    assert_eq!(raw, ["RefundController", "refund", "payment_status"]);
    assert_eq!(terms[0].lower, "refundcontroller");
    assert_eq!(terms[2].words, ["payment", "status"]);
    let member = Term::new("RefundService::processRefund").unwrap();
    assert_eq!(
        member.member,
        Some(("refundservice".into(), "processrefund".into()))
    );
    let dotted = Term::new("api.refund").unwrap();
    assert_eq!(dotted.member, Some(("api".into(), "refund".into())));
    assert!(Term::new("  \"\" ").is_none());
    assert_eq!(split_member("?::run"), (Some("?"), "run"));
    assert_eq!(
        split_member("$this->repo->find"),
        (Some("$this->repo"), "find")
    );
}

#[test]
fn a_quoted_phrase_and_a_route_name_are_single_terms() {
    let terms = Term::parse_all(&["Szervező  további\teseményei", "route::events.show"]);
    assert_eq!(terms.len(), 2);
    assert_eq!(terms[0].raw, "Szervező további eseményei");
    assert_eq!(terms[0].lower, "szervező további eseményei");
    assert_eq!(terms[0].kind, TermKind::Phrase);
    // nem bontva, név-részletként nem illeszt
    assert!(terms[0].words.is_empty() && terms[0].member.is_none());
    assert!(!terms[0].matches_words(&w("eseményeim")));
    assert_eq!(terms[1].kind, TermKind::Route("events.show".into()));
    assert!(terms[1].member.is_none());
    assert_eq!(Term::new("x").unwrap().kind, TermKind::Name);
    // a `route::` önmagában név
    assert_eq!(Term::new("route::").unwrap().kind, TermKind::Name);
}

#[test]
fn a_verb_and_uri_is_a_route_term_with_an_upper_case_verb_target() {
    let term = Term::new("route:GET:/orders/{order}").unwrap();
    assert_eq!(term.kind, TermKind::Route("get:/orders/{order}".into()));
    assert_eq!(super::route_target(&term.raw), "GET:/orders/{order}");
    assert_eq!(super::route_target("route::orders.show"), "orders.show");
    assert_eq!(super::route_target("Route::Orders.Show"), "Orders.Show");
    // ige és URI nélkül a `route:` előtag nem útvonal
    assert_eq!(Term::new("route:orders").unwrap().kind, TermKind::Name);
}

#[test]
fn name_part_needs_every_term_word_and_three_letters() {
    let term = Term::new("refund").unwrap();
    assert!(term.matches_words(&w("RefundJob")));
    assert!(term.matches_words(&w("refunds_table")));
    assert!(term.matches_words(&w("process-refund")));
    assert!(!term.matches_words(&w("Refunded")));
    let two = Term::new("paymentStatus").unwrap();
    assert!(two.matches_words(&w("payment_statuses")));
    assert!(!two.matches_words(&w("payment_method")));
    assert!(!Term::new("id").unwrap().matches_words(&w("user_id")));
}

fn container(name: &str, line: u32, end: u32) -> Container {
    Container {
        kind: "class".into(),
        name: name.into(),
        line,
        end_line: end,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    }
}

fn method(container: Option<&str>, name: &str, line: u32, end: u32) -> Method {
    Method {
        container: container.map(Into::into),
        name: name.into(),
        line,
        end_line: Some(end),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: None,
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

fn call(container: &str, caller: &str, line: u32, target: &str) -> Call {
    Call {
        in_loop: false,
        container: Some(container.into()),
        caller: Some(caller.into()),
        line,
        end_line: None,
        kind: "method".into(),
        target: target.into(),
        resolved: None,
        on: None,
        category: "external_call".into(),
        args: None,
        handler: None,
        from: None,
    }
}

fn graph(file: &str) -> FileGraph {
    FileGraph {
        loops: Vec::new(),
        file: file.into(),
        module: None,
        framework: None,
        namespace: None,
        imports: Default::default(),
        containers: Vec::new(),
        properties: Vec::new(),
        constants: Vec::new(),
        methods: Vec::new(),
        calls: Vec::new(),
        comments: Vec::new(),
        control_flow: Vec::new(),
        strings: Vec::new(),
        writes: Vec::new(),
        sfc: None,
        attributes: Vec::new(),
        closures: Vec::new(),
        flows: Vec::new(),
        generics: Vec::new(),
        binary: false,
        parse_errors: Vec::new(),
        facts: None,
    }
}

#[test]
fn matcher_finds_every_kind_of_match() {
    let mut service = graph("app/Services/RefundService.php");
    service.containers.push(container("RefundService", 5, 80));
    service
        .methods
        .push(method(Some("RefundService"), "processRefund", 22, 71));
    let mut controller = graph("app/Http/RefundController.php");
    controller
        .containers
        .push(container("RefundController", 12, 140));
    controller.calls.push(call(
        "RefundController",
        "store",
        44,
        "$this->service->processRefund",
    ));
    let mut order = graph("app/Models/Order.php");
    order.strings.push(StringLit {
        inline: false,
        container: Some("Order".into()),
        caller: None,
        line: 33,
        end_line: None,
        value: "payment_status".into(),
    });
    let terms = Term::parse_all(&["processRefund", "RefundService", "payment_status", "Order"]);
    let callers = CallerCounts::build([&service, &controller, &order]);
    let matcher = Matcher::new(&terms, &callers);

    let hits = matcher.file_hits("app/Services/RefundService.php", &service, true);
    let kinds = |hits: &[Hit], term: usize| -> Vec<Kind> {
        hits.iter()
            .filter(|h| h.term == term)
            .map(|h| h.kind)
            .collect()
    };
    assert!(kinds(&hits, 0).contains(&Kind::Definition), "{hits:?}");
    assert!(kinds(&hits, 1).contains(&Kind::FileName), "{hits:?}");
    assert!(kinds(&hits, 1).contains(&Kind::Definition), "{hits:?}");
    let method_callers = hits.iter().find_map(|h| match &h.symbol {
        Symbol::Method { callers, .. } => Some(callers.clone()),
        _ => None,
    });
    assert_eq!(
        method_callers,
        Some(Callers {
            count: 1,
            sample: vec!["RefundController::store".into()],
            tests: 0,
            guessed: 0,
            uncalled: false,
        })
    );

    let hits = matcher.file_hits("app/Http/RefundController.php", &controller, true);
    assert_eq!(kinds(&hits, 0), [Kind::Call], "{hits:?}");

    let hits = matcher.file_hits("app/Models/Order.php", &order, true);
    assert_eq!(kinds(&hits, 2), [Kind::StringLit], "{hits:?}");
    assert_eq!(kinds(&hits, 3), [Kind::FileName], "{hits:?}");

    // dokumentum (md, json): csak a fájlneve számít
    let mut doc = graph("docs/refund.md");
    doc.methods.push(method(None, "processRefund", 1, 3));
    let hits = matcher.file_hits("docs/refund.md", &doc, false);
    assert!(hits.is_empty(), "{hits:?}");
}

fn json_key(name: &str, line: u32) -> (Kind, Symbol) {
    let symbol = Symbol::Key {
        name: name.into(),
        line,
    };
    (Kind::Definition, symbol)
}

const PACKAGE_JSON: &[u8] = br#"{"scripts": {"build": "vite build"},
"devDependencies": {"laravel-vite-plugin": "^1.0"}}
"#;

#[test]
fn json_keys_match_exactly_by_full_path_or_last_segment() {
    use crate::lang::Language;
    use crate::lang::json::JsonDocument;
    let file = crate::core::SourceFile::new("package.json", PACKAGE_JSON.to_vec(), None);
    let json = JsonDocument.analyze(&file).unwrap().graph;
    let terms = Term::parse_all(&["laravel-vite-plugin", "scripts.build", "vite", "laravel"]);
    let callers = CallerCounts::build([&json]);
    let matcher = Matcher::new(&terms, &callers);
    let hits = matcher.file_hits("package.json", &json, false);
    let found = |term: usize| -> Vec<(Kind, Symbol)> {
        hits.iter()
            .filter(|h| h.term == term)
            .map(|h| (h.kind, h.symbol.clone()))
            .collect()
    };
    assert_eq!(
        found(0),
        [json_key("devDependencies.laravel-vite-plugin", 2)]
    );
    assert_eq!(found(1), [json_key("scripts.build", 1)]);
    // csak pontos egyezés: a név-részlet és az érték nem illeszkedik
    assert!(found(2).is_empty(), "{hits:?}");
    assert!(found(3).is_empty(), "{hits:?}");
}

fn hit(term: usize, kind: Kind) -> Hit {
    Hit {
        term,
        kind,
        symbol: Symbol::Str {
            value: format!("v{term}"),
            line: 1,
            caller: None,
        },
    }
}

#[test]
fn distinct_terms_beat_repeated_hits_of_one_term() {
    // azonos fajtánál a két különböző kifejezés többet ér, mint egy kifejezés sok találata
    let repeated: Vec<Hit> = (0..20).map(|_| hit(0, Kind::NamePart)).collect();
    let two = vec![hit(0, Kind::NamePart), hit(1, Kind::NamePart)];
    assert!(score(&two) > score(&repeated));
}

#[test]
fn an_exact_definition_beats_weak_matches_of_common_terms_in_tests() {
    // a koel-eset: egy osztály pontos definíciója ne maradjon le a több, általános kifejezésre csak
    // név-részlettel illő tesztfájlok mögött (ritkaság + teszt-szorzó)
    let mut files = vec![
        FileMatch::new(
            "app/Http/Controllers/PlaylistController.php".into(),
            vec![hit(0, Kind::Definition), hit(2, Kind::NamePart)],
        )
        .unwrap(),
    ];
    for n in 0..6 {
        files.push(
            FileMatch::new(
                format!("tests/Feature/Playlist{n}Test.php"),
                vec![
                    hit(1, Kind::NamePart),
                    hit(2, Kind::NamePart),
                    hit(3, Kind::NamePart),
                ],
            )
            .unwrap(),
        );
    }
    for n in 0..20 {
        files.push(
            FileMatch::new(format!("app/Other{n}.php"), vec![hit(2, Kind::NamePart)]).unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(
        ranked[0].path,
        "app/Http/Controllers/PlaylistController.php"
    );
}

#[test]
fn test_paths_are_recognised() {
    for path in [
        "tests/Feature/PlaylistSongTest.php",
        "src/__tests__/store.ts",
        "resources/js/components/Foo.spec.ts",
        "lib/util.test.js",
        "crates/core/src/lib_test.rs",
        "App/AppTests.swift",
        "internal/repo/repo_test.go",
        "packages\\a\\test\\x.php",
    ] {
        assert!(super::rank::is_test_path(path), "{path}");
    }
    for path in [
        "app/Services/TestingService.php",
        "src/contest.ts",
        "app/Http/Controllers/A.php",
        "internal/repo/repo.go",
    ] {
        assert!(!super::rank::is_test_path(path), "{path}");
    }
}

#[test]
fn a_definition_beats_a_string_and_ties_are_ordered_by_path() {
    let files = vec![
        FileMatch::new("b/strings.php".into(), vec![hit(0, Kind::StringLit)]).unwrap(),
        FileMatch::new("c/def.php".into(), vec![hit(0, Kind::Definition)]).unwrap(),
        FileMatch::new("a/strings.php".into(), vec![hit(0, Kind::StringLit)]).unwrap(),
    ];
    let order: Vec<String> = rank(files, super::rank::is_test_path)
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(order, ["c/def.php", "a/strings.php", "b/strings.php"]);
    // a sok string-ismétlés sem éri utol a definíciót
    let many: Vec<Hit> = (0..50).map(|_| hit(0, Kind::StringLit)).collect();
    assert!(score(&[hit(0, Kind::Definition)]) > score(&many));
    assert!(FileMatch::new("x".into(), Vec::new()).is_none());
}

#[test]
fn reasons_merge_lines_and_prefer_new_terms() {
    let same = |line| Hit {
        term: 0,
        kind: Kind::StringLit,
        symbol: Symbol::Str {
            value: "payment_status".into(),
            line,
            caller: None,
        },
    };
    let mut hits = vec![same(57), same(33)];
    hits.extend((0..4).map(|i| Hit {
        term: 0,
        kind: Kind::Call,
        symbol: Symbol::Call {
            caller: None,
            target: format!("t{i}"),
            line: 10 + i,
        },
    }));
    hits.push(hit(1, Kind::Call));
    let reasons = group(&hits);
    assert_eq!(reasons[0].lines, [33, 57]);
    let budget = Budget {
        rows: 3,
        fill: true,
        top: false,
    };
    let picked = pick(reasons, budget);
    assert_eq!(picked.len(), 3);
    assert!(picked.iter().any(|r| r.terms.contains(&1)), "{picked:?}");
}

fn string(line: u32, value: &str) -> StringLit {
    StringLit {
        inline: false,
        container: None,
        caller: None,
        line,
        end_line: None,
        value: value.into(),
    }
}

#[test]
fn route_terms_match_equal_strings_and_the_definition_in_routes() {
    let mut routes = graph("routes/web.php");
    routes.strings.push(string(5, "/events/{e}"));
    routes.strings.push(string(5, "events.show"));
    routes.strings.push(string(6, "events.show.extra"));
    let mut controller = graph("app/Http/Controllers/EventController.php");
    controller.strings.push(string(8, "events.show"));
    let mut nav = graph("resources/js/nav.js");
    nav.calls
        .push(call("nav", "goEvent", 2, "route::events.show"));
    let mut other = graph("app/Show.php");
    other.containers.push(container("EventsShow", 1, 9));
    let terms = Term::parse_all(&["route::events.show"]);
    let callers = CallerCounts::build([&routes, &controller, &nav, &other]);
    let matcher = Matcher::new(&terms, &callers);
    let kinds = |rel: &str, graph: &FileGraph| -> Vec<Kind> {
        matcher
            .file_hits(rel, graph, true)
            .iter()
            .map(|h| h.kind)
            .collect()
    };
    assert_eq!(kinds("routes/web.php", &routes), [Kind::Definition]);
    assert_eq!(
        kinds("app/Http/Controllers/EventController.php", &controller),
        [Kind::StringLit]
    );
    assert_eq!(kinds("resources/js/nav.js", &nav), [Kind::Call]);
    // név-részlet / fájlnév nem illeszt
    assert!(kinds("app/Show.php", &other).is_empty());
}

#[test]
fn a_phrase_matches_strings_as_a_whole() {
    let mut lang = graph("lang/hu.php");
    lang.strings
        .push(string(3, "Szervező\n  további eseményei"));
    lang.strings.push(string(4, "Eseményeim"));
    let mut vue = graph("resources/js/Pages/Events.vue");
    vue.containers.push(container("Eseményei", 1, 9));
    let terms = Term::parse_all(&["szervező további eseményei", "eseményei"]);
    let callers = CallerCounts::build([&lang, &vue]);
    let matcher = Matcher::new(&terms, &callers);
    let hits = matcher.file_hits("lang/hu.php", &lang, true);
    let phrase: Vec<u32> = hits
        .iter()
        .filter(|h| h.term == 0)
        .filter_map(|h| match &h.symbol {
            Symbol::Str { line, .. } => Some(*line),
            _ => None,
        })
        .collect();
    assert_eq!(phrase, [3]);
    // a több szavas kifejezés definícióra nem illeszt
    let hits = matcher.file_hits("resources/js/Pages/Events.vue", &vue, true);
    assert!(hits.iter().all(|h| h.term == 1), "{hits:?}");
}

#[test]
fn exact_matches_rank_before_files_matching_more_terms_by_strings() {
    // a „Szervező további eseményei” + EventDetailContent eset: a sok kifejezésre stringgel illő fordítási /
    // build-fájlok se előzzék meg a komponenst
    let mut files = vec![
        FileMatch::new(
            "resources/js/Components/EventDetailContent.vue".into(),
            vec![hit(1, Kind::FileName), hit(1, Kind::Definition)],
        )
        .unwrap(),
    ];
    for n in 0..4 {
        files.push(
            FileMatch::new(
                format!("lang/l{n}.php"),
                vec![
                    hit(0, Kind::StringLit),
                    hit(1, Kind::StringLit),
                    hit(2, Kind::StringLit),
                    hit(3, Kind::StringLit),
                ],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(
        ranked[0].path,
        "resources/js/Components/EventDetailContent.vue"
    );
    // a többi pontszám szerint, út szerint holtversenyben
    let rest: Vec<&str> = ranked[1..].iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        rest,
        ["lang/l0.php", "lang/l1.php", "lang/l2.php", "lang/l3.php"]
    );
}

#[test]
fn an_identifier_joining_terms_counts_its_independent_terms() {
    let terms = Term::parse_all(&["favorite", "podcast", "episode", "toggle", "favorites"]);
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let matcher = Matcher::new(&terms, &callers);
    // `toggleFavorite`: toggle + favorite (a `favorites` ugyanaz a szó, nem számít külön)
    let mut service = graph("app/Services/FavoriteService.php");
    service.containers.push(container("FavoriteService", 3, 30));
    service
        .methods
        .push(method(Some("FavoriteService"), "toggleFavorite", 5, 20));
    let hits = matcher.file_hits("app/Services/FavoriteService.php", &service, true);
    assert_eq!(matcher.multi_terms(&hits), 2, "{hits:?}");
    // a fájlnév is egyesíthet: `PodcastEpisodeController`
    let controller = graph("app/Http/PodcastEpisodeController.php");
    let hits = matcher.file_hits("app/Http/PodcastEpisodeController.php", &controller, true);
    assert_eq!(matcher.multi_terms(&hits), 2, "{hits:?}");
    // külön azonosítókban, illetve stringben a kifejezések nem egyesülnek
    let mut model = graph("app/Models/Podcast.php");
    model.containers.push(container("Podcast", 3, 30));
    model
        .methods
        .push(method(Some("Podcast"), "episodes", 5, 8));
    model.strings.push(StringLit {
        inline: false,
        container: Some("Podcast".into()),
        caller: None,
        line: 9,
        end_line: None,
        value: "favorite toggle".into(),
    });
    let hits = matcher.file_hits("app/Models/Podcast.php", &model, true);
    assert_eq!(matcher.multi_terms(&hits), 1, "{hits:?}");
    // a bővebb kifejezés lefedi a szűkebbet: `RefundController` + `refund` egy kifejezésnyi
    let terms = Term::parse_all(&["RefundController", "refund"]);
    let matcher = Matcher::new(&terms, &callers);
    let mut refund = graph("app/Http/RefundController.php");
    refund.containers.push(container("RefundController", 3, 30));
    let hits = matcher.file_hits("app/Http/RefundController.php", &refund, true);
    assert_eq!(matcher.multi_terms(&hits), 1, "{hits:?}");
}

fn symbol_hit(term: usize, kind: Kind, name: &str) -> Hit {
    Hit {
        term,
        kind,
        symbol: Symbol::Container {
            kind: "class".into(),
            name: name.into(),
            line: 1,
            end: 9,
        },
    }
}

#[test]
fn a_multi_term_identifier_ranks_before_declarations_and_single_exact_terms() {
    let declaration_hits = vec![
        symbol_hit(0, Kind::Definition, "Favorite"),
        symbol_hit(1, Kind::Definition, "Podcast"),
        symbol_hit(2, Kind::Definition, "Episode"),
    ];
    let mut files = vec![
        FileMatch::new("resources/js/types.d.ts".into(), declaration_hits).unwrap(),
        FileMatch::new(
            "app/Models/Podcast.php".into(),
            vec![
                symbol_hit(1, Kind::Definition, "Podcast"),
                hit(0, Kind::StringLit),
            ],
        )
        .unwrap(),
        FileMatch::new(
            "app/Services/FavoriteService.php".into(),
            vec![
                symbol_hit(0, Kind::NamePart, "toggleFavorite"),
                symbol_hit(3, Kind::NamePart, "toggleFavorite"),
            ],
        )
        .unwrap()
        .with_multi(2),
    ];
    for n in 0..10 {
        files.push(
            FileMatch::new(
                format!("app/Other{n}.php"),
                vec![hit(0, Kind::StringLit), hit(3, Kind::StringLit)],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    let order: Vec<&str> = ranked.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(order[0], "app/Services/FavoriteService.php", "{order:?}");
    assert_eq!(order[1], "app/Models/Podcast.php", "{order:?}");
    // a deklarációs fájl definíciói nem emelik a pontos szintre
    let at = |path: &str| order.iter().position(|p| *p == path).unwrap();
    assert!(at("resources/js/types.d.ts") > 1, "{order:?}");
    // a több kifejezés többet ér: három kifejezés > kettő
    let two = FileMatch::new("a.php".into(), vec![hit(0, Kind::NamePart)])
        .unwrap()
        .with_multi(2);
    let three = FileMatch::new("b.php".into(), vec![hit(0, Kind::NamePart)])
        .unwrap()
        .with_multi(3);
    let ranked = rank(vec![two, three], super::rank::is_test_path);
    assert_eq!(ranked[0].path, "b.php");
}

#[test]
fn declaration_paths_are_recognised() {
    use super::rank::is_declaration_path;
    for path in [
        "resources/js/types.d.ts",
        "src\\Global.D.TS",
        "x.d.mts",
        "stubs/a.pyi",
    ] {
        assert!(is_declaration_path(path), "{path}");
    }
    for path in ["src/types.ts", "src/d.ts.vue", "app.py"] {
        assert!(!is_declaration_path(path), "{path}");
    }
}

fn property(container: &str, name: &str, line: u32) -> Property {
    Property {
        container: Some(container.into()),
        name: name.into(),
        line,
        type_hint: None,
        visibility: "protected".into(),
        is_static: false,
        readonly: false,
        doc: None,
        default: None,
        js: false,
    }
}

fn property_symbol(container: &str, name: &str, line: u32) -> Symbol {
    Symbol::Property {
        container: Some(container.into()),
        name: name.into(),
        line,
    }
}

#[test]
fn properties_match_by_exact_name_or_name_part() {
    let terms = Term::parse_all(&[
        "fillable",
        "$fillable",
        "Invoice::$fillable",
        "guarded",
        "fill",
        "secretToken",
        "Order::fillable",
    ]);
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let matcher = Matcher::new(&terms, &callers);
    let mut invoice = graph("app/Models/Invoice.php");
    invoice.containers.push(container("Invoice", 3, 30));
    invoice.properties.push(property("Invoice", "fillable", 12));
    invoice
        .properties
        .push(property("Invoice", "guardedColumns", 13));
    let hits = matcher.file_hits("app/Models/Invoice.php", &invoice, true);
    let found = |term: usize| -> Vec<(Kind, Symbol)> {
        hits.iter()
            .filter(|h| h.term == term)
            .map(|h| (h.kind, h.symbol.clone()))
            .collect()
    };
    // pontos név: a `$` nélkül, `$`-jellel és `Típus::$név` alakban is; PHP-ban `$`-jellel kiírva
    let fillable = (
        Kind::Definition,
        property_symbol("Invoice", "$fillable", 12),
    );
    for term in 0..3 {
        assert_eq!(
            found(term),
            std::slice::from_ref(&fillable),
            "{term}: {hits:?}"
        );
    }
    // név-részlet: a `guarded` a `guardedColumns` szavai között
    let guarded = (
        Kind::NamePart,
        property_symbol("Invoice", "$guardedColumns", 13),
    );
    assert_eq!(found(3), [guarded]);
    // a szó eleje nem név-részlet, a másik típus tagja nem pontos egyezés
    assert!(found(4).is_empty(), "{hits:?}");
    assert!(found(6).is_empty(), "{hits:?}");
    // a property nem egyesít kifejezéseket (nem emel a pontos szintre többkifejezésesként)
    assert_eq!(matcher.multi_terms(&hits), 0, "{hits:?}");

    // TS private field: a `#` nélkül is pontos, a kiírt név a forrásbeli
    let mut cart = graph("resources/js/Cart.ts");
    cart.properties.push(property("Cart", "#secretToken", 4));
    let hits = matcher.file_hits("resources/js/Cart.ts", &cart, true);
    let want = Hit {
        term: 5,
        kind: Kind::Definition,
        symbol: property_symbol("Cart", "#secretToken", 4),
    };
    assert_eq!(hits, [want]);

    // dokumentumban (md, json) a property nem számít
    let hits = matcher.file_hits("docs/a.md", &invoice, false);
    assert!(hits.is_empty(), "{hits:?}");
}

#[test]
fn a_property_reason_reads_like_a_constant() {
    use super::reasons::describe;
    let terms = Term::parse_all(&["fillable", "guarded"]);
    let hits = vec![
        Hit {
            term: 0,
            kind: Kind::Definition,
            symbol: property_symbol("Invoice", "$fillable", 12),
        },
        Hit {
            term: 1,
            kind: Kind::NamePart,
            symbol: property_symbol("Invoice", "$guardedColumns", 13),
        },
    ];
    let lines: Vec<String> = group(&hits)
        .iter()
        .map(|reason| describe(reason, &terms, 2))
        .collect();
    // a címke a kimenet nyelvén (a teszt a környezet nyelvétől függetlenül)
    let exact = crate::t!("exact property", "pontos property");
    let part = crate::t!("name part", "név-részlet");
    assert_eq!(
        lines,
        [
            format!("property $fillable  L12  ← \"fillable\" ({exact})"),
            format!("property $guardedColumns  L13  ~ \"guarded\" ({part})"),
        ]
    );
}

fn property_hit(term: usize, kind: Kind, name: &str) -> Hit {
    Hit {
        term,
        kind,
        symbol: property_symbol("Model", name, 5),
    }
}

#[test]
fn a_property_defined_in_many_files_does_not_bury_other_matches() {
    // `refund status`: a 20 modellben definiált `status` property nem kerül a pontos szintre, így a
    // `RefundController` (név-részlet, ritka kifejezés) elöl marad
    let mut files = vec![
        FileMatch::new(
            "app/Http/RefundController.php".into(),
            vec![symbol_hit(0, Kind::NamePart, "RefundController")],
        )
        .unwrap(),
    ];
    for n in 0..20 {
        files.push(
            FileMatch::new(
                format!("app/Models/M{n}.php"),
                vec![property_hit(1, Kind::Definition, "$status")],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(
        ranked[0].path, "app/Http/RefundController.php",
        "{ranked:?}"
    );

    // `Invoice fillable`: a pontos osztály-találat a sok modell `$fillable`-je előtt
    let mut files = vec![
        FileMatch::new(
            "app/Models/Invoice.php".into(),
            vec![
                symbol_hit(0, Kind::Definition, "Invoice"),
                property_hit(1, Kind::Definition, "$fillable"),
            ],
        )
        .unwrap(),
    ];
    for n in 0..20 {
        files.push(
            FileMatch::new(
                format!("app/Models/A{n}.php"),
                vec![property_hit(1, Kind::Definition, "$fillable")],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(ranked[0].path, "app/Models/Invoice.php", "{ranked:?}");
}

#[test]
fn a_rare_property_is_an_exact_match() {
    // egyetlen fájl definiálja: a pontos szintre kerül a több kifejezésre gyengén illő fájl elé
    let files = vec![
        FileMatch::new(
            "app/Models/Invoice.php".into(),
            vec![property_hit(0, Kind::Definition, "$paymentGatewayToken")],
        )
        .unwrap(),
        FileMatch::new(
            "app/Services/Other.php".into(),
            vec![
                hit(0, Kind::StringLit),
                hit(1, Kind::NamePart),
                hit(2, Kind::NamePart),
                hit(3, Kind::NamePart),
            ],
        )
        .unwrap(),
    ];
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(ranked[0].path, "app/Models/Invoice.php", "{ranked:?}");
}

/// A `guzzle` kifejezés a `GuzzleHttp\Client`-et hívó fájlban „pkg guzzle” indoklást ad (név-részlet súllyal); ahol
/// a kifejezés már erősebben illik (a fájl neve), ott nem.
#[test]
fn package_term_gives_a_uses_package_reason_in_the_calling_file() {
    use crate::packages::{Ecosystem, EcosystemPackages, Package, Packages, ProjectPackages};
    let guzzle = Package {
        name: "guzzlehttp/guzzle".into(),
        ecosystem: Ecosystem::Php,
        declared: Some("^7.9".into()),
        installed: Some("7.9.2".into()),
        dev: false,
        namespaces: vec!["GuzzleHttp\\".into()],
        auto_discovered: false,
        plugin: false,
    };
    let packages = Packages::from_map(ProjectPackages {
        root: "/p".into(),
        parts: vec![EcosystemPackages {
            root: "/p".into(),
            ecosystem: Ecosystem::Php,
            name: None,
            packages: vec![guzzle],
            installed_only: Vec::new(),
            own_namespaces: vec!["App\\".into()],
            lock: Some("composer.lock".into()),
        }],
    });
    let mut pay = graph("app/Services/Pay.php");
    let mut request = call("Pay", "charge", 42, "request");
    request.kind = "method_call".into();
    request.resolved = Some("GuzzleHttp\\Client::request".into());
    pay.calls.push(request);
    let terms = Term::parse_all(&["guzzle"]);
    let callers = CallerCounts::build([&pay]);
    let matcher = Matcher::new(&terms, &callers).with_packages(Some(&packages));
    let path = std::path::Path::new("/p/app/Services/Pay.php");
    let mut hits = matcher.file_hits("app/Services/Pay.php", &pay, true);
    assert!(hits.is_empty(), "{hits:?}");
    matcher.package_hits(path, &pay, &mut hits);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].kind, Kind::NamePart);
    let reasons = group(&hits);
    let text = super::reasons::describe(&reasons[0], &terms, 2);
    assert!(text.starts_with("pkg guzzle  L42  ← \"guzzle\""), "{text}");
    // a csomagtérkép nélküli matcher nem ad ilyen egyezést
    let mut none = Vec::new();
    Matcher::new(&terms, &callers).package_hits(path, &pay, &mut none);
    assert!(none.is_empty());
    // erősebb egyezés (a fájl neve `Guzzle.php`) mellett nincs külön csomag-indoklás
    let mut named = graph("app/Guzzle.php");
    named.calls = pay.calls.clone();
    let mut hits = matcher.file_hits("app/Guzzle.php", &named, true);
    let before = hits.len();
    assert!(before > 0, "{hits:?}");
    matcher.package_hits(std::path::Path::new("/p/app/Guzzle.php"), &named, &mut hits);
    assert_eq!(hits.len(), before, "{hits:?}");
}

/// A page-név kifejezés (`Board`, `Users/Index`): a render-hely fájljában a page-név string-egyezése helyett
/// „page ← Osztály::metódus” indoklás (ugyanannyi egyezés, ugyanaz a súly), a page-fájl a fájlnév-egyezést kapja.
#[test]
fn page_term_gives_a_page_reason_at_the_render_site() {
    let inertia = crate::packages::Inertia::fixture(
        std::path::Path::new("/p"),
        "resources/js/Pages",
        &[
            "resources/js/Pages/Board.vue",
            "resources/js/Pages/Users/Index.vue",
        ],
        &[
            (
                "app/Http/Controllers/BoardController.php",
                "BoardController",
                "show",
                23,
                "Board",
            ),
            (
                "app/Http/Controllers/UserController.php",
                "UserController",
                "index",
                12,
                "Users/Index",
            ),
        ],
    );
    let mut controller = graph("app/Http/Controllers/BoardController.php");
    controller.strings.push(StringLit {
        inline: false,
        container: Some("BoardController".into()),
        caller: Some("show".into()),
        line: 23,
        end_line: None,
        value: "Board".into(),
    });
    let terms = Term::parse_all(&["Board", "Users/Index"]);
    let callers = CallerCounts::build([&controller]);
    let matcher = Matcher::new(&terms, &callers);
    let rel = "app/Http/Controllers/BoardController.php";
    let mut hits = matcher.file_hits(rel, &controller, true);
    let before: Vec<(usize, Kind)> = hits.iter().map(|hit| (hit.term, hit.kind)).collect();
    matcher.page_hits(rel, &inertia, &mut hits);
    let after: Vec<(usize, Kind)> = hits.iter().map(|hit| (hit.term, hit.kind)).collect();
    assert_eq!(before, after, "{hits:?}");
    let plain = matcher.file_hits(rel, &controller, true);
    assert_eq!(score(&hits), score(&plain));
    let page = hits
        .iter()
        .find(|hit| matches!(hit.symbol, Symbol::Page { .. }))
        .unwrap_or_else(|| panic!("{hits:?}"));
    let reasons = group(std::slice::from_ref(page));
    let text = super::reasons::describe(&reasons[0], &terms, 2);
    assert!(
        text.starts_with("page ← BoardController::show  L23  ← \"Board\""),
        "{text}"
    );
    // a render-hely string-egyezése nélkül (szűkített tényekben sincs) új, string-súlyú egyezés
    let mut hits = Vec::new();
    matcher.page_hits(
        "app/Http/Controllers/UserController.php",
        &inertia,
        &mut hits,
    );
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!((hits[0].term, hits[0].kind), (1, Kind::StringLit));
    // a page-fájl: `Users/Index` → fájlnév-egyezés (a `Board.vue`-é már a meglévő fájlnév-egyezés)
    let page_rel = "resources/js/Pages/Users/Index.vue";
    let page_graph = graph(page_rel);
    let mut hits = matcher.file_hits(page_rel, &page_graph, true);
    assert!(
        !hits
            .iter()
            .any(|hit| hit.term == 1 && hit.kind == Kind::FileName),
        "{hits:?}"
    );
    matcher.page_hits(page_rel, &inertia, &mut hits);
    assert!(
        hits.iter()
            .any(|hit| hit.term == 1 && hit.kind == Kind::FileName),
        "{hits:?}"
    );
    let board_rel = "resources/js/Pages/Board.vue";
    let board = graph(board_rel);
    let mut hits = matcher.file_hits(board_rel, &board, true);
    let count = hits.len();
    assert!(
        hits.iter()
            .any(|hit| hit.term == 0 && hit.kind == Kind::FileName),
        "{hits:?}"
    );
    matcher.page_hits(board_rel, &inertia, &mut hits);
    assert_eq!(hits.len(), count, "{hits:?}");
}

/// A hívószám csak azonos nyelvcsaládból számít: a Vue `setLocale()`-ját nem „hívja” a PHP `setLocale`.
#[test]
fn caller_counts_stay_within_the_language_family() {
    let vue = graph("resources/js/Pages/Home.vue");
    let mut vue_caller = graph("resources/js/Pages/Menu.vue");
    vue_caller.calls.push(call("Menu", "pick", 4, "setLocale"));
    let mut php = graph("app/Http/Middleware/SetLocale.php");
    php.calls.push(call("SetLocale", "handle", 9, "setLocale"));
    php.calls
        .push(call("AppServiceProvider", "boot", 7, "setLocale"));
    let counts = CallerCounts::build([&vue, &vue_caller, &php]);
    let js = counts.of(Some("Home"), "setLocale", "resources/js/Pages/Home.vue");
    assert_eq!(js.count, 1, "{js:?}");
    assert_eq!(js.sample, ["Menu::pick"]);
    let on_php = counts.of(None, "setLocale", "app/Services/Locale.php");
    assert_eq!(on_php.count, 2, "{on_php:?}");
}

/// A route-akció (csak az útvonal hivatkozza) nem kap hívót a más osztályok azonos nevű metódusának hívásaiból:
/// a `$this->index()` a saját osztályé, az ismeretlen fogadójú `$x->index()` csak találgatás.
fn same_name_scenario() -> (FileGraph, FileGraph, FileGraph, FileGraph) {
    let mut post = graph("app/Http/Controllers/PostController.php");
    post.containers.push(container("PostController", 3, 20));
    post.methods
        .push(method(Some("PostController"), "index", 5, 9));
    let mut a = graph("app/Http/Controllers/A.php");
    a.containers.push(container("A", 3, 30));
    a.methods.push(method(Some("A"), "index", 5, 9));
    let mut this_call = call("A", "run", 12, "index");
    this_call.on = Some("this".into());
    a.calls.push(this_call);
    let mut b = graph("app/Http/Controllers/B.php");
    b.containers.push(container("B", 3, 30));
    b.methods.push(method(Some("B"), "index", 5, 9));
    let mut self_call = call("B", "run", 12, "index");
    self_call.on = Some("self".into());
    b.calls.push(self_call);
    let mut page = graph("app/Page.php");
    page.containers.push(container("Page", 3, 30));
    page.calls.push(call("Page", "show", 8, "$x->index"));
    (post, a, b, page)
}

#[test]
fn same_named_methods_split_sure_and_guessed_callers() {
    let (post, a, b, page) = same_name_scenario();
    let counts = CallerCounts::build([&post, &a, &b, &page]);
    let file = "app/Http/Controllers/PostController.php";
    let route_action = counts.of(Some("PostController"), "index", file);
    assert_eq!(route_action.count, 0, "{route_action:?}");
    assert_eq!(route_action.guessed, 1, "{route_action:?}");
    // az A saját `$this->index()` hívója biztos, a `$x->index()` csak találgatás
    let own = counts.of(Some("A"), "index", "app/Http/Controllers/A.php");
    assert_eq!(own.count, 1, "{own:?}");
    assert_eq!(own.sample, ["A::run"]);
    assert_eq!(own.guessed, 1, "{own:?}");
}

#[test]
fn a_uniquely_named_method_called_on_an_unknown_receiver_stays_sure() {
    let mut svc = graph("app/Services/RefundService.php");
    svc.containers.push(container("RefundService", 3, 30));
    svc.methods
        .push(method(Some("RefundService"), "processRefund", 5, 9));
    let mut page = graph("app/Page.php");
    page.calls
        .push(call("Page", "show", 8, "$x->processRefund"));
    let counts = CallerCounts::build([&svc, &page]);
    let found = counts.of(Some("RefundService"), "processRefund", &svc.file);
    assert_eq!(found.count, 1, "{found:?}");
    assert_eq!(found.guessed, 0, "{found:?}");
}

#[test]
fn the_locate_line_shows_name_only_callers_marked() {
    let (post, a, b, page) = same_name_scenario();
    let terms = Term::parse_all(&["index"]);
    let callers = CallerCounts::build([&post, &a, &b, &page]);
    let matcher = Matcher::new(&terms, &callers);
    let hits = matcher.file_hits("app/Http/Controllers/PostController.php", &post, true);
    let lines: Vec<String> = group(&hits)
        .iter()
        .map(|reason| super::reasons::describe(reason, &terms, 2))
        .collect();
    let expected = crate::t!("callers: 0 · +1 name-only ?", "hívók: 0 · +1 csak név ?");
    assert!(
        lines.iter().any(|line| line.contains(expected)),
        "{lines:?}"
    );
}

fn raws(terms: &[Term]) -> Vec<&str> {
    terms.iter().map(|t| t.raw.as_str()).collect()
}

#[test]
fn a_sentence_phrase_splits_into_content_words() {
    let phrase = Term::new("where are blueprint routes registered on the application").unwrap();
    assert_eq!(phrase.kind, TermKind::Phrase);
    assert!(!phrase.quoted);
    let (split, dropped) = phrase.split_into_words();
    assert_eq!(dropped, ["where", "are", "on", "the"]);
    assert_eq!(
        raws(&split),
        ["blueprint", "routes", "registered", "application"]
    );
    assert!(split.iter().all(|t| t.kind == TermKind::Name));
    // only noise words: nothing is lost
    let (noise, dropped) = Term::new("where is it").unwrap().split_into_words();
    assert_eq!(raws(&noise), ["where", "is", "it"]);
    assert!(dropped.is_empty());
    // Hungarian filler words
    let (hu, dropped) = Term::new("hol küldjük ki a jelszó-visszaállító levelet")
        .unwrap()
        .split_into_words();
    assert_eq!(raws(&hu), ["küldjük", "jelszó-visszaállító", "levelet"]);
    assert_eq!(dropped, ["hol", "ki", "a"]);
}

#[test]
fn stopwords_are_dropped_and_reported() {
    let terms = Term::parse_all(&["the", "blueprint", "for", "routes", "From"]);
    let (kept, dropped) = drop_stopwords(terms);
    assert_eq!(raws(&kept), ["blueprint", "routes"]);
    assert_eq!(dropped, ["the", "for", "From"]);
}

#[test]
fn a_lone_stopword_is_still_searched() {
    let (kept, dropped) = drop_stopwords(Term::parse_all(&["for"]));
    assert_eq!(raws(&kept), ["for"]);
    assert!(dropped.is_empty());
    let (kept, dropped) = drop_stopwords(Term::parse_all(&["the", "where"]));
    assert_eq!(kept.len(), 2);
    assert!(dropped.is_empty());
}

#[test]
fn an_explicitly_quoted_phrase_is_kept() {
    let whole = Term::parse_all(&["\"delete the song\""]);
    assert_eq!(whole.len(), 1);
    assert_eq!(whole[0].kind, TermKind::Phrase);
    assert!(whole[0].quoted);
    assert_eq!(whole[0].raw, "delete the song");
    // a quoted segment inside a sentence stays a phrase; the rest becomes words
    let mixed = Term::parse_all(&["find \"Sign in now\" button"]);
    assert_eq!(raws(&mixed), ["find", "Sign in now", "button"]);
    assert_eq!(mixed[1].kind, TermKind::Phrase);
    assert!(mixed[1].quoted);
    assert_eq!(mixed[0].kind, TermKind::Name);
}

#[test]
fn translation_files_rank_below_code_with_a_name_hit() {
    // Hungarian words match only the catalogue; the mailer class matches one term by name part
    let lang = FileMatch::new(
        "lang/hu/passwords.php".into(),
        vec![
            hit(0, Kind::StringLit),
            hit(1, Kind::StringLit),
            hit(2, Kind::StringLit),
            hit(3, Kind::StringLit),
        ],
    )
    .unwrap();
    let json = FileMatch::new(
        "resources/lang/hu.json".into(),
        vec![hit(0, Kind::Definition), hit(1, Kind::Definition)],
    )
    .unwrap();
    let mailer = FileMatch::new(
        "app/Mail/ResetPasswordMail.php".into(),
        vec![hit(4, Kind::NamePart)],
    )
    .unwrap();
    let ranked = rank(vec![lang, json, mailer], super::rank::is_test_path);
    assert_eq!(ranked[0].path, "app/Mail/ResetPasswordMail.php");
}

#[test]
fn translation_paths_are_recognized() {
    use super::rank::is_translation_path;
    for path in [
        "lang/hu/passwords.php",
        "resources/lang/hu.json",
        "resources/js/locales/en.json",
        "src/i18n/strings/menu.json",
        "locale/hu/messages.po",
        "app/messages.en.yml",
    ] {
        assert!(is_translation_path(path), "{path}");
    }
    for path in [
        "app/Mail/ResetPasswordMail.php",
        "package.json",
        "src/langs.rs",
    ] {
        assert!(!is_translation_path(path), "{path}");
    }
}

fn kinds_of(hits: &[Hit], term: usize) -> Vec<Kind> {
    hits.iter()
        .filter(|h| h.term == term)
        .map(|h| h.kind)
        .collect()
}

#[test]
fn consecutive_terms_forming_an_identifier_are_a_whole_match() {
    let terms = Term::parse_all(&["work", "order", "status", "change"]);
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let matcher = Matcher::new(&terms, &callers);
    // `WorkOrder` (névtérrel is) és a `WorkOrder.php` fájlnév: a `work` + `order` sorban összefűzve a teljes név
    let mut model = graph("app/Models/WorkOrder.php");
    model
        .containers
        .push(container("App\\Models\\WorkOrder", 16, 65));
    let model_hits = matcher.file_hits("app/Models/WorkOrder.php", &model, true);
    for term in 0..2 {
        assert_eq!(
            kinds_of(&model_hits, term),
            [Kind::Whole, Kind::Whole],
            "{model_hits:?}"
        );
    }
    // a `WorkOrderController` szavait a két kifejezés nem fedi le teljesen: marad név-részlet
    let controller_path = "app/Http/Controllers/WorkOrderController.php";
    let mut controller = graph(controller_path);
    controller
        .containers
        .push(container("WorkOrderController", 20, 147));
    let controller_hits = matcher.file_hits(controller_path, &controller, true);
    assert_eq!(
        kinds_of(&controller_hits, 0),
        [Kind::NamePart, Kind::NamePart],
        "{controller_hits:?}"
    );
    // metódusnál (többes számmal is) definíció-szint, nem `Whole`
    let mut client = graph("app/Models/Client.php");
    client.containers.push(container("Client", 10, 60));
    client
        .methods
        .push(method(Some("Client"), "workOrders", 40, 43));
    client.strings.push(string(23, "status"));
    let client_hits = matcher.file_hits("app/Models/Client.php", &client, true);
    for term in 0..2 {
        assert_eq!(
            kinds_of(&client_hits, term),
            [Kind::Definition],
            "{client_hits:?}"
        );
    }
    // a rangsorban a teljes név elöl: a modell a több kifejezésre (részben stringgel) illő fájlok előtt
    let files: Vec<FileMatch> = [
        ("app/Models/Client.php", client_hits),
        (controller_path, controller_hits),
        ("app/Models/WorkOrder.php", model_hits),
    ]
    .into_iter()
    .map(|(path, hits)| {
        let multi = matcher.multi_terms(&hits);
        FileMatch::new(path.into(), hits).unwrap().with_multi(multi)
    })
    .collect();
    let ranked = rank(files, super::rank::is_test_path);
    let order: Vec<&str> = ranked.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        order,
        [
            "app/Models/WorkOrder.php",
            "app/Models/Client.php",
            controller_path,
        ]
    );
    // a címke a pontos tárolóé (a fájlnévé „fájlnév”)
    let labels: Vec<String> = group(&ranked[0].hits)
        .iter()
        .map(|reason| super::reasons::describe(reason, &terms, 2))
        .collect();
    let exact_class = crate::t!("(exact class)", "(pontos class)");
    assert!(
        labels
            .iter()
            .any(|l| l.contains("← \"work\", \"order\"") && l.contains(exact_class)),
        "{labels:?}"
    );
}

#[test]
fn joined_terms_need_order_adjacency_and_full_coverage() {
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let mut action = graph("app/Actions/CancelEventRegistration.php");
    action
        .containers
        .push(container("CancelEventRegistration", 19, 48));
    let file_hits = |inputs: &[&str]| {
        let terms = Term::parse_all(inputs);
        let matcher = Matcher::new(&terms, &callers);
        matcher.file_hits("app/Actions/CancelEventRegistration.php", &action, true)
    };
    // három kifejezés sorban: mind `Whole` (fájlnév + osztály)
    let hits = file_hits(&["cancel", "event", "registration"]);
    for term in 0..3 {
        assert_eq!(
            kinds_of(&hits, term),
            [Kind::Whole, Kind::Whole],
            "{hits:?}"
        );
    }
    // egy több szavas név is összefűzhető a szomszédjával (többes számmal is), előtte más kifejezés állhat
    let hits = file_hits(&["refund", "cancel_event", "registrations"]);
    assert!(kinds_of(&hits, 0).is_empty(), "{hits:?}");
    assert_eq!(kinds_of(&hits, 1), [Kind::Whole, Kind::Whole], "{hits:?}");
    assert_eq!(kinds_of(&hits, 2), [Kind::Whole, Kind::Whole], "{hits:?}");
    // rossz sorrend, közbeékelt kifejezés vagy hiányzó szó: csak név-részlet
    let partial: [&[&str]; 3] = [
        &["event", "cancel", "registration"],
        &["cancel", "refund", "event", "registration"],
        &["cancel", "event"],
    ];
    for inputs in partial {
        let hits = file_hits(inputs);
        assert!(
            !hits.is_empty() && hits.iter().all(|hit| hit.kind == Kind::NamePart),
            "{inputs:?}: {hits:?}"
        );
    }
}

#[test]
fn string_matches_start_on_a_word_boundary_and_skip_class_lists() {
    use super::matcher::{is_class_list, starts_a_word};
    let at =
        |original: &str, needle: &str| starts_a_word(original, &original.to_lowercase(), needle);
    for (value, needle) in [
        ("order", "order"),
        ("work_orders", "order"),
        ("/work-orders", "order"),
        ("orders.status", "status"),
        ("workOrder", "order"),
        ("HTTPServer", "server"),
        ("cancelled_at", "cancel"),
        ("a border, then an order", "order"),
        ("protected $fillable", "$fillable"),
    ] {
        assert!(at(value, needle), "{needle} in {value}");
    }
    for (value, needle) in [
        ("border", "order"),
        ("Border", "order"),
        ("reorder", "order"),
        ("border-landing-border-dark", "order"),
    ] {
        assert!(!at(value, needle), "{needle} in {value}");
    }
    for value in [
        "w-full rounded-[4px] border border-landing-border-dark bg-white",
        "order-2 md:order-1",
        "flex items-center gap-2",
    ] {
        assert!(is_class_list(value), "{value}");
    }
    for value in [
        "order",
        "work order status",
        "Order status changed",
        "The work-order is first-class.",
        "Y-m-d H:i:s",
        "work-order",
    ] {
        assert!(!is_class_list(value), "{value}");
    }
    // a matcherben: a `border` és az osztálylista nem találat, a szóhatáron álló igen
    let terms = Term::parse_all(&["order"]);
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let matcher = Matcher::new(&terms, &callers);
    let mut view = graph("resources/js/pages/Dashboard.vue");
    view.strings.push(string(1, "w-full rounded-[4px] border"));
    view.strings.push(string(2, "border"));
    view.strings.push(string(3, "order-2 md:order-1"));
    view.strings.push(string(4, "work_orders"));
    view.strings.push(string(5, "Order status changed"));
    let hits = matcher.file_hits("resources/js/pages/Dashboard.vue", &view, true);
    let lines: Vec<u32> = hits
        .iter()
        .filter_map(|hit| match &hit.symbol {
            Symbol::Str { line, .. } => Some(*line),
            _ => None,
        })
        .collect();
    assert_eq!(lines, [4, 5], "{hits:?}");
}

#[test]
fn a_word_part_in_a_string_is_the_weakest_match() {
    use super::matcher::word_match;
    let at = |original: &str, needle: &str| word_match(original, &original.to_lowercase(), needle);
    // egész szó, camelCase-határ, ragozott alak: teljes string-egyezés
    for (value, needle) in [
        ("unread", "unread"),
        ("chat_unread_count", "unread"),
        ("unreadCount", "unread"),
        ("work_orders", "order"),
        ("cancelled_at", "cancel"),
        ("loading data", "load"),
        ("unread2", "unread"),
        ("the unreadable, then unread", "unread"),
    ] {
        assert_eq!(at(value, needle), Some(true), "{needle} in {value}");
    }
    // csak egy hosszabb szó eleje
    for (value, needle) in [
        ("unreadable image at ${…}", "unread"),
        ("ordering", "orde"),
        ("cancellation", "cancel"),
    ] {
        assert_eq!(at(value, needle), Some(false), "{needle} in {value}");
    }
    assert_eq!(at("border", "order"), None);
    // a matcherben: a szórészlet `StringPart`, a rangsorban a string-egyezés alatt
    let terms = Term::parse_all(&["unread"]);
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let matcher = Matcher::new(&terms, &callers);
    let mut image = graph("app/ImagePreparation.kt");
    image.strings.push(string(5, "unreadable image at ${…}"));
    let mut store = graph("app/Prefs.kt");
    store.strings.push(string(3, "unread_count"));
    let image_hits = matcher.file_hits("app/ImagePreparation.kt", &image, true);
    let store_hits = matcher.file_hits("app/Prefs.kt", &store, true);
    assert_eq!(
        image_hits.iter().map(|h| h.kind).collect::<Vec<_>>(),
        [Kind::StringPart]
    );
    assert_eq!(
        store_hits.iter().map(|h| h.kind).collect::<Vec<_>>(),
        [Kind::StringLit]
    );
    assert!(score(&image_hits) < score(&store_hits));
}

#[test]
fn a_test_file_stays_behind_the_source_it_tests() {
    // a teszt egy mindkét kifejezést egyesítő nevet visel (pontos szint), a forrás ugyanarra a két kifejezésre
    // gyengébb fajtával illik: a forrás mégis elöl, a teszt pontszáma a forrásé alatt
    let source = FileMatch::new(
        "app/src/main/java/x/ChatListStore.kt".into(),
        vec![hit(0, Kind::NamePart), hit(1, Kind::StringLit)],
    )
    .unwrap();
    let test = FileMatch::new(
        "app/src/test/java/x/ChatListStoreTest.kt".into(),
        vec![
            hit(0, Kind::NamePart),
            hit(1, Kind::NamePart),
            hit(1, Kind::StringLit),
        ],
    )
    .unwrap()
    .with_multi(2);
    let other = FileMatch::new(
        "app/src/main/java/x/Other.kt".into(),
        vec![hit(0, Kind::NamePart)],
    )
    .unwrap();
    let ranked = rank(vec![test, other, source], super::rank::is_test_path);
    let order: Vec<&str> = ranked.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        order[..2],
        [
            "app/src/main/java/x/ChatListStore.kt",
            "app/src/test/java/x/ChatListStoreTest.kt"
        ],
        "{ranked:?}"
    );
    assert!(ranked[1].score < ranked[0].score, "{ranked:?}");
    // ha a teszt egy olyan kifejezésre is illik, amelyre a forrás nem, a sorrend a régi marad
    let source = FileMatch::new("src/store.ts".into(), vec![hit(0, Kind::NamePart)]).unwrap();
    let spec = FileMatch::new(
        "src/store.spec.ts".into(),
        vec![hit(0, Kind::NamePart), hit(1, Kind::NamePart)],
    )
    .unwrap()
    .with_multi(2);
    let ranked = rank(vec![source, spec], super::rank::is_test_path);
    assert_eq!(ranked[0].path, "src/store.spec.ts", "{ranked:?}");
}

#[test]
fn wayfinder_generated_paths_are_recognised() {
    use super::rank::is_wayfinder_generated;
    assert!(is_wayfinder_generated(
        "resources/js/actions/App/Http/Controllers/X.ts"
    ));
    assert!(is_wayfinder_generated(
        "resources\\js\\routes\\clients\\index.ts"
    ));
    assert!(is_wayfinder_generated("resources/js/wayfinder/index.ts"));
    assert!(!is_wayfinder_generated("resources/js/pages/Clients.vue"));
    assert!(!is_wayfinder_generated("routes/web.php"));
}

/// Egy pontos metódus-definíció egyezése (a hívók nélkül).
fn method_hit(term: usize, container: &str, name: &str, line: u32) -> Hit {
    Hit {
        term,
        kind: Kind::Definition,
        symbol: Symbol::Method {
            container: Some(container.into()),
            name: name.into(),
            line,
            end: line + 5,
            callable: true,
            callers: Callers::default(),
            sep: ".",
        },
    }
}

/// Egy hívás egyezése: a `caller` függvény a `line` soron hívja a `target` célt.
fn call_hit(term: usize, caller: &str, target: &str, line: u32) -> Hit {
    Hit {
        term,
        kind: Kind::Call,
        symbol: Symbol::Call {
            caller: Some(caller.into()),
            target: target.into(),
            line,
        },
    }
}

/// A string-sor megnevezi a tartalmazó függvényt; modulszinten (`__module__`) nincs függvény.
#[test]
fn a_string_row_names_its_enclosing_function() {
    let mut checks = graph("sklearn/utils/estimator_checks.py");
    let mut inside = string(96, "SimpleImputer");
    inside.caller = Some("_yield_non_meta_checks".into());
    let mut top = string(448, "PAPERLESS_TASK_WORKERS");
    top.caller = Some("__module__".into());
    checks.strings.push(inside);
    checks.strings.push(top);
    let terms = Term::parse_all(&["SimpleImputer", "PAPERLESS_TASK_WORKERS"]);
    let callers = CallerCounts::build([&checks]);
    let matcher = Matcher::new(&terms, &callers);
    let hits = matcher.file_hits("sklearn/utils/estimator_checks.py", &checks, true);
    let lines: Vec<String> = group(&hits)
        .iter()
        .map(|reason| super::reasons::describe(reason, &terms, 2))
        .collect();
    let within = crate::t!(
        "L96 in _yield_non_meta_checks()",
        "L96 itt: _yield_non_meta_checks()"
    );
    assert_eq!(
        lines,
        [
            format!("'SimpleImputer'  {within}  ← \"SimpleImputer\" (string)"),
            "'PAPERLESS_TASK_WORKERS'  L448  ← \"PAPERLESS_TASK_WORKERS\" (string)".to_owned(),
        ]
    );
}

/// Ugyanaz a string több függvényben: függvényenként a sorai, a modulszintű sor a végén.
#[test]
fn a_string_in_several_functions_lists_each_function() {
    let at = |line: u32, caller: Option<&str>| Hit {
        term: 0,
        kind: Kind::StringLit,
        symbol: Symbol::Str {
            value: "status".into(),
            line,
            caller: caller.map(Into::into),
        },
    };
    let hits = [
        at(2, None),
        at(5, Some("load")),
        at(9, Some("save")),
        at(7, Some("load")),
        at(12, Some("save")),
    ];
    let terms = Term::parse_all(&["status"]);
    let reasons = group(&hits);
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert_eq!(reasons[0].lines, [2, 5, 7, 9, 12]);
    let text = super::reasons::describe(&reasons[0], &terms, 2);
    let expected = crate::t!(
        "'status'  L5, L7 in load(), L2 +2  ←",
        "'status'  L5, L7 itt: load(), L2 +2  ←"
    );
    assert!(text.starts_with(expected), "{text}");
}

/// A sorkeret a rang szerint: az első fájl 8 sor és minden pontos definíció, a ★★ csak az új kifejezést lefedő
/// sorok, a ★ egy sor.
#[test]
fn the_row_budget_follows_the_rank() {
    // 10 pontos definíció + 4 hívás ugyanarra a kifejezésre, és egy string a másikra
    let mut hits: Vec<Hit> = (0..10)
        .map(|i| method_hit(0, &format!("Index{i}"), &format!("get_loc{i}"), 10 + i))
        .collect();
    hits.extend((0..4).map(|i| call_hit(0, &format!("caller{i}"), "get_loc0", 100 + i)));
    hits.push(hit(1, Kind::StringLit));
    let top = pick(group(&hits), Budget::of(true, "★★★"));
    let exact = top
        .iter()
        .filter(|reason| matches!(reason.symbol, Symbol::Method { .. }))
        .count();
    assert_eq!(exact, 10, "{top:?}");
    assert!(top.iter().any(|reason| reason.terms == [1]), "{top:?}");
    assert_eq!(top.len(), 11, "{top:?}");
    // a többi ★★★ fájl: 3 sor, feltöltve
    assert_eq!(pick(group(&hits), Budget::of(false, "★★★")).len(), 3);
    // ★★: csak az új kifejezést lefedő sorok (kifejezésenként egy)
    let mid = pick(group(&hits), Budget::of(false, "★★"));
    assert_eq!(mid.len(), 2, "{mid:?}");
    assert!(mid.iter().any(|reason| reason.terms == [1]), "{mid:?}");
    // ★: egyetlen sor
    assert_eq!(pick(group(&hits), Budget::of(false, "★")).len(), 1);
    // kevés sornál az első fájl kerete feltöltődik a gyengébb sorokkal
    let few = [
        method_hit(0, "Index", "get_loc", 10),
        call_hit(0, "a", "get_loc", 20),
        call_hit(0, "b", "get_loc", 30),
    ];
    assert_eq!(pick(group(&few), Budget::of(true, "★★★")).len(), 3);
    assert_eq!(pick(group(&few), Budget::of(false, "★★")).len(), 1);
}

/// A hátrébb álló fájlban az azonos nevű pontos definíciók egy sorba vonódnak (`also in:`); az első fájlban nem.
#[test]
fn same_named_definitions_collapse_outside_the_top_file() {
    let hits = [
        method_hit(0, "RackGroup", "clean", 68),
        method_hit(0, "Rack", "clean", 204),
        method_hit(0, "Device", "clean", 300),
        method_hit(0, "Cable", "clean", 400),
    ];
    let terms = Term::parse_all(&["clean"]);
    let low = pick(group(&hits), Budget::of(false, "★"));
    assert_eq!(low.len(), 1, "{low:?}");
    assert_eq!(low[0].also, ["Rack", "Device", "Cable"]);
    let text = super::reasons::describe(&low[0], &terms, 2);
    let also = crate::t!(" · also in: Rack, Device +1", " · még itt: Rack, Device +1");
    assert!(
        text.starts_with("RackGroup.clean()  L68-73") && text.ends_with(also),
        "{text}"
    );
    let top = pick(group(&hits), Budget::of(true, "★★★"));
    assert_eq!(top.len(), 4, "{top:?}");
    assert!(top.iter().all(|reason| reason.also.is_empty()), "{top:?}");
}

/// A hívás-sor hívó függvényenként külön sor (nem a cél szerint összevonva); ami a keretből kiszorul, `+N callers`.
#[test]
fn call_rows_are_per_calling_function() {
    let hits = [
        call_hit(0, "cohen_kappa_score", "confusion_matrix", 353),
        call_hit(0, "matthews_corrcoef", "confusion_matrix", 535),
        call_hit(0, "matthews_corrcoef", "confusion_matrix", 540),
        call_hit(0, "balanced_accuracy_score", "confusion_matrix", 1433),
    ];
    let terms = Term::parse_all(&["confusion_matrix"]);
    let reasons = group(&hits);
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert_eq!(reasons[1].lines, [535, 540]);
    let lines: Vec<String> = reasons
        .iter()
        .map(|reason| super::reasons::describe(reason, &terms, 2))
        .collect();
    let calls = crate::t!("calls confusion_matrix", "hívja: confusion_matrix");
    assert!(
        lines[0].starts_with(&format!("cohen_kappa_score()  L353  {calls}")),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with(&format!("matthews_corrcoef()  L535, L540  {calls}")),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with(&format!("balanced_accuracy_score()  L1433  {calls}")),
        "{lines:?}"
    );
    // két sor fér: a harmadik hívó a második soron `+1 callers`
    let budget = Budget {
        rows: 2,
        fill: true,
        top: false,
    };
    let picked = pick(reasons, budget);
    assert_eq!(picked.len(), 2, "{picked:?}");
    assert_eq!(picked[0].more_callers, 0);
    assert_eq!(picked[1].more_callers, 1);
    let text = super::reasons::describe(&picked[1], &terms, 2);
    let more = crate::t!("  +1 callers  ←", "  +1 hívó  ←");
    assert!(text.contains(more), "{text}");
}

/// A `classification.py` a `confusion_matrix` definíciójával, saját hívás nélkül.
fn metrics_module() -> FileGraph {
    let mut lib = graph("sklearn/metrics/classification.py");
    lib.methods.push(method(
        Some("classification.py"),
        "confusion_matrix",
        10,
        20,
    ));
    lib
}

/// A hívók mintája: elöl a definíció fájljának hívói (a modul nevű tároló nélkül), utána a többi fájléi; a
/// tesztből hívók csak megszámolva.
#[test]
fn the_caller_sample_puts_the_own_file_first_and_counts_tests() {
    let mut lib = metrics_module();
    lib.calls.push(call(
        "classification.py",
        "cohen_kappa_score",
        30,
        "confusion_matrix",
    ));
    let mut test = graph("sklearn/metrics/tests/test_classification.py");
    test.calls.push(call(
        "test_classification.py",
        "test_cm",
        5,
        "confusion_matrix",
    ));
    let mut example = graph("examples/plot.py");
    example
        .calls
        .push(call("plot.py", "main", 3, "confusion_matrix"));
    let counts = CallerCounts::build([&test, &example, &lib]);
    let found = counts.of(Some("classification.py"), "confusion_matrix", &lib.file);
    assert_eq!(
        found,
        Callers {
            count: 3,
            sample: vec!["cohen_kappa_score".into(), "plot.py::main".into()],
            tests: 1,
            guessed: 0,
            uncalled: false,
        }
    );
    let terms = Term::parse_all(&["confusion_matrix"]);
    let matcher = Matcher::new(&terms, &counts);
    let hits = matcher.file_hits("sklearn/metrics/classification.py", &lib, true);
    let lines = |names: usize| -> Vec<String> {
        group(&hits)
            .iter()
            .map(|reason| super::reasons::describe(reason, &terms, names))
            .collect()
    };
    let all = crate::t!(
        "callers: 3 (cohen_kappa_score, plot.py::main +1 tests)",
        "hívók: 3 (cohen_kappa_score, plot.py::main +1 teszt)"
    );
    let five = lines(5);
    assert!(five.iter().any(|line| line.contains(all)), "{five:?}");
    let one = crate::t!(
        "callers: 3 (cohen_kappa_score, … +1 tests)",
        "hívók: 3 (cohen_kappa_score, … +1 teszt)"
    );
    let single = lines(1);
    assert!(single.iter().any(|line| line.contains(one)), "{single:?}");
    // csak tesztből hívott definíció: nincs név a mintában (a sorban `tests`)
    let bare = metrics_module();
    let only = CallerCounts::build([&test, &bare]);
    let found = only.of(Some("classification.py"), "confusion_matrix", &bare.file);
    assert_eq!((found.count, found.tests), (1, 1), "{found:?}");
    assert!(found.sample.is_empty(), "{found:?}");
    let matcher = Matcher::new(&terms, &only);
    let hits = matcher.file_hits("sklearn/metrics/classification.py", &bare, true);
    let rows: Vec<String> = group(&hits)
        .iter()
        .map(|reason| super::reasons::describe(reason, &terms, 2))
        .collect();
    let tests_only = crate::t!("callers: 1 (tests)", "hívók: 1 (tesztek)");
    assert!(
        rows.iter().any(|line| line.contains(tests_only)),
        "{rows:?}"
    );
}

/// A túl általános kifejezés (`clean`: 41 fájl definiálja) csak ott számít, ahol a fájl a pontosabb kifejezésre
/// (`DynamicGroup`) is illik: a csak `clean`-t definiáló fájlok a lista végére kerülnek, a pontos szintről is.
#[test]
fn an_over_general_term_counts_only_next_to_a_specific_one() {
    let mut files = vec![
        FileMatch::new(
            "nautobot/extras/models/groups.py".into(),
            vec![
                symbol_hit(0, Kind::Definition, "DynamicGroup"),
                method_hit(1, "DynamicGroup", "clean", 622),
            ],
        )
        .unwrap(),
        FileMatch::new(
            "nautobot/docs/guide.py".into(),
            vec![hit(0, Kind::StringLit)],
        )
        .unwrap(),
    ];
    for n in 0..40 {
        files.push(
            FileMatch::new(
                format!("nautobot/dcim/models/m{n}.py"),
                vec![method_hit(1, "Model", "clean", 10)],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(ranked[0].path, "nautobot/extras/models/groups.py");
    assert_eq!(ranked[1].path, "nautobot/docs/guide.py", "{ranked:?}");
    assert!(!ranked[0].demoted && !ranked[1].demoted, "{ranked:?}");
    assert!(ranked[2..].iter().all(|file| file.demoted), "{ranked:?}");
    assert!(ranked[2].score < ranked[1].score, "{ranked:?}");

    // csupa általános kifejezésnél (nincs pontosabb) nincs visszasorolás
    let files: Vec<FileMatch> = (0..40)
        .map(|n| {
            FileMatch::new(
                format!("app/models/m{n}.py"),
                vec![method_hit(0, "Model", "clean", 10)],
            )
            .unwrap()
        })
        .collect();
    let ranked = rank(files, super::rank::is_test_path);
    assert!(ranked.iter().all(|file| !file.demoted), "{ranked:?}");

    // a sok fájlban említett, de kevés fájlban definiált kifejezés pontosnak számít
    let mut files = vec![
        FileMatch::new(
            "pandas/core/indexes/multi.py".into(),
            vec![symbol_hit(0, Kind::Definition, "MultiIndex")],
        )
        .unwrap(),
    ];
    for n in 0..40 {
        files.push(
            FileMatch::new(
                format!("pandas/core/f{n}.py"),
                vec![hit(0, Kind::StringLit)],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(ranked[0].path, "pandas/core/indexes/multi.py");
    assert!(ranked.iter().all(|file| !file.demoted), "{ranked:?}");
}

/// A csak szövegben előforduló ritka szó nem horgony: az általános kifejezés pontos definíciói (`read_csv` sok IO
/// modulban) nem kerülnek egy tesztfájl szöveges találata mögé (modin-3438: a `test_io.py` lett az első).
#[test]
fn a_rare_term_found_only_in_strings_does_not_demote_exact_definitions() {
    let mut files = vec![
        FileMatch::new(
            "modin/pandas/test/test_io.py".into(),
            vec![hit(0, Kind::NamePart), hit(1, Kind::StringLit)],
        )
        .unwrap(),
    ];
    for n in 0..35 {
        files.push(
            FileMatch::new(
                format!("modin/engines/e{n}/io.py"),
                vec![method_hit(0, "BaseIO", "read_csv", 126)],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert!(ranked.iter().all(|file| !file.demoted), "{ranked:?}");
    assert_ne!(ranked[0].path, "modin/pandas/test/test_io.py", "{ranked:?}");
}

/// Az út egy mappájának neve gyengébb fájlnév-egyezés (`path`): kódfájlnál, ha a fájlnév maga nem illik.
#[test]
fn a_directory_name_is_a_weaker_file_name_match() {
    let rel = "serverless/apis/recommend/opensearch/article_analyze.py";
    let file = graph(rel);
    let terms = Term::parse_all(&["OpenSearch", "article", "recommendation", "api"]);
    let callers = CallerCounts::build([&file]);
    let matcher = Matcher::new(&terms, &callers);
    let hits = matcher.file_hits(rel, &file, true);
    assert_eq!(kinds_of(&hits, 0), [Kind::PathPart], "{hits:?}");
    // a fájlnévre illő kifejezés nem kap mappa-egyezést; a `recommendation` nem a `recommend` mappa
    assert_eq!(kinds_of(&hits, 1), [Kind::NamePart], "{hits:?}");
    assert!(kinds_of(&hits, 2).is_empty(), "{hits:?}");
    // többes szám tűréssel (`api` ~ `apis`)
    assert_eq!(kinds_of(&hits, 3), [Kind::PathPart], "{hits:?}");
    let dir = hits.iter().find(|hit| hit.term == 0).unwrap();
    assert_eq!(
        dir.symbol,
        Symbol::Dir {
            name: "opensearch".into()
        }
    );
    let reasons = group(std::slice::from_ref(dir));
    let text = super::reasons::describe(&reasons[0], &terms, 2);
    let expected = format!(
        "{}  ← \"OpenSearch\" ({})",
        crate::t!("dir opensearch/", "mappa opensearch/"),
        crate::t!("path", "útvonal")
    );
    assert_eq!(text, expected);
    // dokumentumnál nincs mappa-egyezés
    let doc = matcher.file_hits("docs/opensearch/setup.md", &file, false);
    assert!(doc.is_empty(), "{doc:?}");
    // a mappa-egyezés gyengébb a fájlnévnél, és nem emel a pontos szintre
    let by_dir = FileMatch::new("a/opensearch/x.py".into(), vec![dir.clone()]).unwrap();
    let by_name = FileMatch::new(
        "b/opensearch.py".into(),
        vec![Hit {
            term: 0,
            kind: Kind::FileName,
            symbol: Symbol::File,
        }],
    )
    .unwrap();
    assert!(by_dir.score < by_name.score);
    let ranked = rank(vec![by_dir, by_name], super::rank::is_test_path);
    assert_eq!(ranked[0].path, "b/opensearch.py");
}

/// A fogalom saját modulja: a fájl / osztály neve a kifejezés + szerep-utótag (`RoleName`), a fogalom mappájában
/// a mappa külön egyezés; a hosszabb név és a nem szerep-utótag marad név-részlet.
#[test]
fn a_term_plus_role_suffix_name_is_a_role_match() {
    let terms = Term::parse_all(&["refund"]);
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let matcher = Matcher::new(&terms, &callers);
    let rel = "app/Refunds/RefundService.php";
    let mut service = graph(rel);
    service.containers.push(container("RefundService", 5, 20));
    let hits = matcher.file_hits(rel, &service, true);
    assert_eq!(
        kinds_of(&hits, 0),
        [Kind::RoleName, Kind::PathPart, Kind::RoleName],
        "{hits:?}"
    );
    let reasons = group(&hits);
    let text = super::reasons::describe(&reasons[0], &terms, 2);
    let expected = format!(
        "{}  ~ \"refund\" ({})",
        crate::t!("file name", "fájlnév"),
        crate::t!("name + role", "név + szerep")
    );
    assert_eq!(text, expected);
    // többes számmal és snake_case-ben is; a fogalom mappáján kívül nincs mappa-egyezés
    for rel in [
        "app/Http/Controllers/RefundsController.php",
        "src/refund_repository.py",
    ] {
        let hits = matcher.file_hits(rel, &graph(rel), true);
        assert_eq!(kinds_of(&hits, 0), [Kind::RoleName], "{rel}: {hits:?}");
    }
    for rel in [
        "app/Providers/RefundEventServiceProvider.php",
        "app/Mail/RefundApprovedMail.php",
        "app/Jobs/RefundJob.php",
    ] {
        let hits = matcher.file_hits(rel, &graph(rel), true);
        assert_eq!(kinds_of(&hits, 0), [Kind::NamePart], "{rel}: {hits:?}");
    }
}

fn file_hit(term: usize, kind: Kind) -> Hit {
    Hit {
        term,
        kind,
        symbol: Symbol::File,
    }
}

/// A szerep-nevű fájl a fogalom mappájában (`Refunds/RefundService.php`) a többi szerep-név, a mappa-egyezés és a
/// név-részlet előtt; a széles körben illő kifejezésnél a szerep-név nem emel a pontos szintre.
#[test]
fn a_role_file_in_the_term_directory_ranks_above_name_parts() {
    let dir = Hit {
        term: 0,
        kind: Kind::PathPart,
        symbol: Symbol::Dir {
            name: "Refunds".into(),
        },
    };
    let service = || {
        FileMatch::new(
            "app/Refunds/RefundService.php".into(),
            vec![file_hit(0, Kind::RoleName), dir.clone()],
        )
        .unwrap()
    };
    let files = vec![
        FileMatch::new(
            "app/Refunds/Mail/RefundApprovedMail.php".into(),
            vec![file_hit(0, Kind::NamePart)],
        )
        .unwrap(),
        FileMatch::new(
            "resources/js/Pages/Refunds/Create.vue".into(),
            vec![dir.clone()],
        )
        .unwrap(),
        FileMatch::new(
            "app/Http/Controllers/RefundController.php".into(),
            vec![file_hit(0, Kind::RoleName)],
        )
        .unwrap(),
        service(),
    ];
    let ranked = rank(files, super::rank::is_test_path);
    let order: Vec<&str> = ranked.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        order,
        [
            "app/Refunds/RefundService.php",
            "app/Http/Controllers/RefundController.php",
            "resources/js/Pages/Refunds/Create.vue",
            "app/Refunds/Mail/RefundApprovedMail.php",
        ]
    );
    // minden fájl illik a kifejezésre (széles): a pontos definíció (tesztfájlban, kisebb pontszámmal is) elöl
    // marad, a szerep-fájl a többi élén
    let mut files = vec![
        service(),
        FileMatch::new(
            "tests/Unit/RefundTest.php".into(),
            vec![symbol_hit(0, Kind::Definition, "Refund")],
        )
        .unwrap(),
    ];
    for n in 0..12 {
        files.push(
            FileMatch::new(
                format!("app/Other/Refund{n}Thing.php"),
                vec![file_hit(0, Kind::NamePart)],
            )
            .unwrap(),
        );
    }
    let ranked = rank(files, super::rank::is_test_path);
    assert_eq!(ranked[0].path, "tests/Unit/RefundTest.php", "{ranked:?}");
    assert_eq!(
        ranked[1].path, "app/Refunds/RefundService.php",
        "{ranked:?}"
    );
}

/// A hívó-index tudja, hogy senki sem hívja: sima osztály metódusa `callers: 0` jelzést kap; a belépési pont
/// (horog-név, `…Job` osztály, interfészt megvalósító osztály, tesztfájl) nem.
#[test]
fn a_method_nobody_calls_is_marked_uncalled_unless_it_is_an_entry_point() {
    let mut pay = graph("app/Services/PaymentService.php");
    pay.containers.push(container("PaymentService", 3, 40));
    pay.methods
        .push(method(Some("PaymentService"), "refund", 28, 31));
    pay.methods
        .push(method(Some("PaymentService"), "handle", 33, 35));
    let mut job = graph("app/Jobs/RefundJob.php");
    job.containers.push(container("RefundJob", 3, 20));
    job.methods.push(method(Some("RefundJob"), "refund", 5, 9));
    let mut gateway = graph("app/Payments/CardGateway.php");
    let mut card = container("CardGateway", 3, 20);
    card.implements = Some(vec!["PaymentGateway".into()]);
    gateway.containers.push(card);
    gateway
        .methods
        .push(method(Some("CardGateway"), "refund", 5, 9));
    let terms = Term::parse_all(&["refund", "handle"]);
    let counts = CallerCounts::build([&pay, &job, &gateway]);
    let found = counts.of(Some("PaymentService"), "refund", &pay.file);
    assert!(found.uncalled && found.count == 0, "{found:?}");
    let matcher = Matcher::new(&terms, &counts);
    let uncalled = |rel: &str, graph: &FileGraph| -> Vec<bool> {
        matcher
            .file_hits(rel, graph, true)
            .iter()
            .filter_map(|hit| match &hit.symbol {
                Symbol::Method { callers, .. } => Some(callers.uncalled),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        uncalled("app/Services/PaymentService.php", &pay),
        [true, false]
    );
    assert_eq!(uncalled("app/Jobs/RefundJob.php", &job), [false]);
    assert_eq!(uncalled("app/Payments/CardGateway.php", &gateway), [false]);
    assert_eq!(
        uncalled("tests/Feature/PaymentService.php", &pay),
        [false, false]
    );
    let hits = matcher.file_hits("app/Services/PaymentService.php", &pay, true);
    let lines: Vec<String> = group(&hits)
        .iter()
        .map(|reason| super::reasons::describe(reason, &terms, 2))
        .collect();
    let zero = crate::t!(
        "PaymentService::refund()  L28-31  callers: 0  ← \"refund\"",
        "PaymentService::refund()  L28-31  hívók: 0  ← \"refund\""
    );
    assert!(lines.iter().any(|line| line.starts_with(zero)), "{lines:?}");
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("PaymentService::handle()  L33-35  ← \"handle\"")),
        "{lines:?}"
    );
    // egy hívóval már nem hívatlan
    let mut page = graph("app/Http/Controllers/PayController.php");
    page.calls
        .push(call("PayController", "store", 8, "PaymentService::refund"));
    let called = CallerCounts::build([&pay, &page]);
    let found = called.of(Some("PaymentService"), "refund", &pay.file);
    assert_eq!((found.count, found.uncalled), (1, false), "{found:?}");
}

/// Egy hívatlan pontos metódus-definíció egyezése.
fn uncalled_hit(term: usize, container: &str, name: &str) -> Hit {
    let mut hit = method_hit(term, container, name, 10);
    if let Symbol::Method { callers, .. } = &mut hit.symbol {
        callers.uncalled = true;
    }
    hit
}

/// A hívatlan pontos metódus (valószínűleg holt kód) a kifejezés élő erős egyezései mögé kerül, de a név-részlet
/// elé; ha a kifejezésnek nincs más erős egyezése, elöl marad.
#[test]
fn an_uncalled_exact_method_ranks_below_live_matches_of_the_term() {
    let dead = || {
        FileMatch::new(
            "app/Services/PaymentService.php".into(),
            vec![uncalled_hit(0, "PaymentService", "refund")],
        )
        .unwrap()
    };
    let part = || {
        FileMatch::new(
            "app/Mail/RefundApprovedMail.php".into(),
            vec![file_hit(0, Kind::NamePart)],
        )
        .unwrap()
    };
    let role = FileMatch::new(
        "app/Refunds/RefundService.php".into(),
        vec![file_hit(0, Kind::RoleName)],
    )
    .unwrap();
    let ranked = rank(vec![part(), dead(), role], super::rank::is_test_path);
    let order: Vec<&str> = ranked.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        order,
        [
            "app/Refunds/RefundService.php",
            "app/Services/PaymentService.php",
            "app/Mail/RefundApprovedMail.php",
        ]
    );
    let ranked = rank(vec![part(), dead()], super::rank::is_test_path);
    assert_eq!(
        ranked[0].path, "app/Services/PaymentService.php",
        "{ranked:?}"
    );
}

/// A túl általános kifejezés gyenge sorai (név-részlet, string, hívás) nem viszik el a keretet, ha a fájlnak van
/// pontosabb kifejezésre illő sora; az általános kifejezés pontos definíciója megmarad.
#[test]
fn weak_rows_of_an_over_general_term_leave_the_budget_to_specific_rows() {
    // 0: pontos kifejezés, 1: túl általános
    let hits = [
        method_hit(0, "OrderService", "cancel", 48),
        file_hit(1, Kind::NamePart),
        hit(1, Kind::StringLit),
        call_hit(1, "place", "Order", 27),
        symbol_hit(1, Kind::Definition, "Order"),
    ];
    let top = Budget::of(true, "★★★");
    let picked = pick_specific(group(&hits), top, &[1]);
    assert_eq!(picked.len(), 2, "{picked:?}");
    assert!(
        picked.iter().all(|reason| reason.kind == Kind::Definition),
        "{picked:?}"
    );
    // általános kifejezés megadása nélkül a gyenge sorok is megjelennek
    assert!(pick(group(&hits), top).len() > 2);
    // a csak általános kifejezésre illő fájl sorai változatlanok
    let only = [file_hit(1, Kind::NamePart), hit(1, Kind::StringLit)];
    assert_eq!(pick_specific(group(&only), top, &[1]).len(), 2);
}

/// Egy `App` névterű osztály egy metódussal (`def`, L5-8) és annak hívásaival (`App\X::y` alakban).
fn service(path: &str, name: &str, def: &str, calls: &[&str]) -> (String, FileGraph) {
    let mut builder = crate::model::FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(container(name, 1, 20));
    builder.method(method(Some(name), def, 5, 8));
    for &target in calls {
        let short = target.rsplit("::").next().unwrap_or(target);
        builder.call(
            Call::new("method_call", short, "external_call")
                .at(6)
                .within(Some(name.to_owned()), Some(def.to_owned()))
                .resolved(Some(target.to_owned())),
        );
    }
    (path.to_owned(), builder.build())
}

/// A kifejezés-pontosság nélküli rangsor-elem (a `rank` utáni állapot: pontszám, pontos szint).
fn ranked_file(path: &str, hits: Vec<Hit>, score: u64) -> FileMatch {
    let mut file = FileMatch::new(path.to_owned(), hits).expect("hits");
    file.score = score;
    file.exact = true;
    file
}

/// `cancel stock refund`: a `stock`-ra szerep-névvel illő `StockService` a gráfban a `cancel` pontos metódusának
/// hívottja — a gráf-közelség korlátos pontot és indoklás-sort ad neki, így megelőzi a csak `refund`-ra illő fájlt.
#[test]
fn a_file_graph_close_to_another_term_is_lifted_with_a_reason() {
    let files = [
        service(
            "app/OrderService.php",
            "OrderService",
            "cancel",
            &["App\\StockService::release"],
        ),
        service("app/StockService.php", "StockService", "release", &[]),
        service("app/RefundService.php", "RefundService", "refund", &[]),
    ];
    let graph =
        crate::algo::CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)));
    let cancel = Hit {
        term: 0,
        kind: Kind::Definition,
        symbol: Symbol::Method {
            container: Some("OrderService".into()),
            name: "cancel".into(),
            line: 5,
            end: 8,
            callable: true,
            callers: Callers::default(),
            sep: "::",
        },
    };
    let role = |term: usize| Hit {
        term,
        kind: Kind::RoleName,
        symbol: Symbol::File,
    };
    let ranked = || {
        vec![
            ranked_file("app/OrderService.php", vec![cancel.clone()], 5000),
            ranked_file("app/RefundService.php", vec![role(2)], 2500),
            ranked_file("app/StockService.php", vec![role(1)], 2400),
        ]
    };
    let rel = |path: &str| path.to_owned();
    // egy kifejezésnél a rangsor változatlan
    let single = super::near::lift(ranked(), &graph, &rel, 1);
    assert_eq!(single, ranked());
    let lifted = super::near::lift(ranked(), &graph, &rel, 3);
    let paths: Vec<&str> = lifted.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "app/OrderService.php",
            "app/StockService.php",
            "app/RefundService.php"
        ]
    );
    let stock = &lifted[1];
    assert!(stock.score > 2500 && stock.score <= 2400 + 700, "{stock:?}");
    let near = stock
        .hits
        .iter()
        .find(|hit| hit.kind == Kind::Graph)
        .expect("graph hit");
    assert_eq!(near.term, 0);
    // a gráf-közelség nem szöveges találat
    assert_eq!(stock.terms(), [1]);
    let terms = Term::parse_all(&["cancel", "stock", "refund"]);
    let text = super::reasons::describe(&group(std::slice::from_ref(near))[0], &terms, 2);
    assert!(
        text.starts_with("StockService::release()  L5-8  ~ \"cancel\" ("),
        "{text}"
    );
    assert!(text.contains("OrderService::cancel"), "{text}");
    // a csak magában álló (gráf-kapcsolat nélküli) fájl nem kap pontot
    assert_eq!(lifted[2].score, 2500);
}
/// A git-történet (`cochange`) szerint a legjobb fájllal együtt változó fájl azonos szöveges pontszámnál előbbre kerül
/// (holtverseny), indoklás-sorral; a kikapcsolt (nincs tábla) rangsor változatlan.
#[test]
fn a_co_change_partner_of_the_top_file_wins_a_tie_with_a_reason() {
    use crate::cochange::{CoChange, Partner};
    let files = [
        service("app/OrderService.php", "OrderService", "cancel", &[]),
        service("app/AlphaService.php", "AlphaService", "alpha", &[]),
        service("app/BetaService.php", "BetaService", "beta", &[]),
        service("app/GammaService.php", "GammaService", "gamma", &[]),
    ];
    let graph =
        crate::algo::CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)));
    let cancel = Hit {
        term: 0,
        kind: Kind::Definition,
        symbol: Symbol::Method {
            container: Some("OrderService".into()),
            name: "cancel".into(),
            line: 5,
            end: 8,
            callable: true,
            callers: Callers::default(),
            sep: "::",
        },
    };
    let role = Hit {
        term: 1,
        kind: Kind::RoleName,
        symbol: Symbol::File,
    };
    let ranked = || {
        vec![
            ranked_file("app/OrderService.php", vec![cancel.clone()], 5000),
            ranked_file("app/AlphaService.php", vec![role.clone()], 2000),
            ranked_file("app/BetaService.php", vec![role.clone()], 2000),
            ranked_file("app/GammaService.php", vec![role.clone()], 2000),
        ]
    };
    let rel = |path: &str| path.to_owned();
    let paths = |ranked: &[FileMatch]| -> Vec<String> {
        ranked.iter().map(|file| file.path.clone()).collect()
    };
    // együtt-változás nélkül a holtverseny az út szerint dől el
    let plain_order = paths(&super::near::lift_with(ranked(), &graph, &rel, 2, None));
    assert_eq!(
        plain_order,
        [
            "app/OrderService.php",
            "app/AlphaService.php",
            "app/BetaService.php",
            "app/GammaService.php"
        ]
    );
    let table = CoChange::from_pairs(&[(
        "app/OrderService.php".to_owned(),
        vec![Partner {
            path: "app/GammaService.php".to_owned(),
            together: 7,
            of: 8,
            conf: 0.9,
        }],
    )]);
    let lifted = super::near::lift_with(ranked(), &graph, &rel, 2, Some(&table));
    assert_eq!(
        paths(&lifted)[..2],
        ["app/OrderService.php", "app/GammaService.php"]
    );
    // a pontszám érintetlen, az indoklás a gráf-fajtájú sor
    let gamma = &lifted[1];
    assert_eq!(gamma.score, 2000);
    let hit = gamma
        .hits
        .iter()
        .find(|hit| hit.kind == Kind::Graph)
        .expect("co-change reason");
    assert_eq!(gamma.terms(), [1]);
    let terms = Term::parse_all(&["cancel", "stock"]);
    let text = super::reasons::describe(&group(std::slice::from_ref(hit))[0], &terms, 2);
    assert!(
        text.starts_with("co-change with app/OrderService.php  ~ \"cancel\" ("),
        "{text}"
    );
    // egy gyenge társ (a NEAR_MIN alatt) nem számít
    let weak = CoChange::from_pairs(&[(
        "app/OrderService.php".to_owned(),
        vec![Partner {
            path: "app/GammaService.php".to_owned(),
            together: 3,
            of: 20,
            conf: 0.1,
        }],
    )]);
    let kept = super::near::lift_with(ranked(), &graph, &rel, 2, Some(&weak));
    assert_eq!(paths(&kept), plain_order);
}

#[test]
fn a_glob_or_a_name_with_an_extension_matches_file_names() {
    let callers = CallerCounts::build(std::iter::empty::<&FileGraph>());
    let files = [
        "src/charts/BarSamples.js",
        "src/charts/LineSamples.js",
        "src/charts/PieSamples.js",
        "src/charts/Other.js",
        "src/charts/Samples.js",
    ];
    let matching = |input: &str| -> Vec<&str> {
        let terms = Term::parse_all(&[input]);
        let matcher = Matcher::new(&terms, &callers);
        files
            .iter()
            .copied()
            .filter(|rel| !matcher.file_hits(rel, &graph(rel), true).is_empty())
            .collect()
    };
    // glob: `/` nélkül a fájlnévre, `?` egy karakter, `**` mappákon át
    assert_eq!(matching("*Samples.js").len(), 4);
    assert_eq!(matching("Bar*.js"), ["src/charts/BarSamples.js"]);
    assert_eq!(matching("?ie*.js"), ["src/charts/PieSamples.js"]);
    assert_eq!(matching("src/**/Other.*"), ["src/charts/Other.js"]);
    assert_eq!(matching("src/*/Other.js"), ["src/charts/Other.js"]);
    assert!(matching("*.vue").is_empty());
    // `Név.kiterjesztés`: a pontos fájlnév elöl (FileName), a törzs közönséges kifejezésként is keres
    let terms = Term::parse_all(&["Samples.js"]);
    let matcher = Matcher::new(&terms, &callers);
    let exact = matcher.file_hits(files[4], &graph(files[4]), true);
    assert_eq!(kinds_of(&exact, 0), [Kind::FileName], "{exact:?}");
    let part = matcher.file_hits(files[0], &graph(files[0]), true);
    assert_eq!(kinds_of(&part, 0), [Kind::NamePart], "{part:?}");
    assert_eq!(matching("Samples.js").len(), 4);
    assert!(Term::new("Samples.js").unwrap().is_plain());
    assert_eq!(Term::new("*.vue").unwrap().kind, TermKind::Glob);
}
