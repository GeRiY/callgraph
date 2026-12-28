//! A formázók kétnyelvű szövegei: angol alapból, magyar a `Lang::Hu`-val (byte-ra a korábbi szöveg),
//! a kimenet szerkezete (sorok száma) nyelvtől független.

use super::FormatterRegistry;
use crate::core::SourceFile;
use crate::i18n::Lang;
use crate::lang::LanguageRegistry;
use crate::query::{OutputLimit, QueryResult};

const CLASS: &str = "<?php\nnamespace App;\n\nclass Shop\n{\n    public const LIMIT = 5;\n    public int $count = 0;\n\n    public function run(int $x): int\n    {\n        if ($x > 1) {\n            return strlen('a');\n        }\n        return 0;\n    }\n}\n";
const SCRIPT: &str = "<?php\nif ($a) {\n    echo strlen('x');\n}\n";

fn row(path: &str, text: &str) -> QueryResult {
    let language = LanguageRegistry::with_defaults();
    let php = language.for_path(std::path::Path::new(path)).unwrap();
    let graph = php
        .analyze(&SourceFile::new(path, text.as_bytes().to_vec(), None))
        .unwrap()
        .graph;
    QueryResult::new(graph, None)
}

fn render(lang: Lang, name: &str, rows: &[QueryResult]) -> String {
    FormatterRegistry::with_defaults()
        .in_lang(lang)
        .render_with(name, rows, None, Some("no-such-needle"))
        .unwrap()
}

/// Mindkét nyelven renderel, ellenőrzi az azonos sorszámot, és visszaadja a két szöveget.
fn both(name: &str, rows: &[QueryResult]) -> (String, String) {
    let (en, hu) = (render(Lang::En, name, rows), render(Lang::Hu, name, rows));
    assert_eq!(
        en.lines().count(),
        hu.lines().count(),
        "{name}:\n{en}\n{hu}"
    );
    (en, hu)
}

#[test]
fn api_labels_follow_the_language() {
    let (en, hu) = both("api", &[row("src/Shop.php", CLASS)]);
    assert!(en.contains("  public constants (1):\n"), "{en}");
    assert!(en.contains("  public properties (1):\n"), "{en}");
    assert!(en.contains("  public API (1):\n"), "{en}");
    assert!(!en.contains("💡") && !en.contains("---"), "{en}");
    assert!(hu.contains("  publikus konstansok (1):\n"), "{hu}");
    assert!(hu.contains("  publikus property-k (1):\n"), "{hu}");
    assert!(hu.contains("  publikus felület (1):\n"), "{hu}");
    assert!(!hu.contains("💡") && !hu.contains("---"), "{hu}");
}

#[test]
fn stats_labels_follow_the_language() {
    let (en, hu) = both("stats", &[row("src/Shop.php", CLASS)]);
    for label in [
        "containers: 1 (class)",
        "properties: 1",
        "constants: 1",
        "methods: 1",
    ] {
        assert!(en.contains(label), "{label}: {en}");
    }
    assert!(
        en.contains("total calls: ") && en.contains("by category:\n"),
        "{en}"
    );
    for label in [
        "containerek: 1 (class)",
        "property-k: 1",
        "konstansok: 1",
        "metódusok: 1",
    ] {
        assert!(hu.contains(label), "{label}: {hu}");
    }
    assert!(
        hu.contains("hívások összesen: ") && hu.contains("kategória szerint:\n"),
        "{hu}"
    );
}

#[test]
fn summary_and_coverage_follow_the_language() {
    let rows = [row("src/Shop.php", CLASS), row("src/run.php", SCRIPT)];
    let (en, hu) = both("summary", &rows);
    assert!(en.contains("Shop.php  class Shop  (1 method)\n"), "{en}");
    assert!(en.contains("run.php  procedural ("), "{en}");
    assert!(hu.contains("Shop.php  class Shop  (1 metódus)\n"), "{hu}");
    assert!(hu.contains("run.php  procedurális ("), "{hu}");
    let (en, hu) = both("coverage", &rows);
    assert!(
        en.starts_with("coverage: 0/1 (0%)\n\npublic methods WITHOUT a docblock:\n"),
        "{en}"
    );
    assert!(
        hu.starts_with("lefedettség: 0/1 (0%)\n\ndocblock NÉLKÜLI publikus metódusok:\n"),
        "{hu}"
    );
}

#[test]
fn summary_shows_the_folder_for_multi_file_output() {
    let en = render(
        Lang::En,
        "summary",
        &[
            row("Chat/Shop.php", CLASS),
            row("Chat/run.php", SCRIPT),
            row("Admin/Shop.php", CLASS),
        ],
    );
    // azonos mappájú sorok fejléc alatt, az egyedül álló sor teljes úttal
    assert!(
        en.starts_with("Chat/\n  Shop.php  class Shop  (1 method)\n  run.php  procedural ("),
        "{en}"
    );
    assert!(
        en.contains("\nAdmin/Shop.php  class Shop  (1 method)\n"),
        "{en}"
    );
    // egy fájl: változatlan, csak a fájlnév
    let one = render(Lang::En, "summary", &[row("Chat/Shop.php", CLASS)]);
    assert_eq!(one, "Shop.php  class Shop  (1 method)\n");
}

#[test]
fn procedural_outline_follows_the_language() {
    // alapból a beépített hívás (`strlen`) elmarad: a „hívások sorrendben” lista helyett egy záró sor
    let (en, hu) = both("outline", &[row("src/run.php", SCRIPT)]);
    assert!(
        en.contains("(procedural file — no class/interface/trait)\n"),
        "{en}"
    );
    assert!(en.contains("  conditionals:\n"), "{en}");
    assert!(!en.contains("calls in order"), "{en}");
    assert!(en.contains("(+1 std: strlen)"), "{en}");
    // kevés (≤ 3) név: a záró sor meg is nevezi
    assert!(en.ends_with("(+1 std: strlen)\n"), "{en}");
    assert!(hu.ends_with("(+1 std: strlen)\n"), "{hu}");
    // `--full` (a sor `std_calls` jelzője): a teljes procedurális nézet
    let mut full = row("src/run.php", SCRIPT);
    full.std_calls = true;
    let (en, hu) = both("outline", &[full]);
    assert!(
        en.contains("(procedural file — no class/interface/trait)\n"),
        "{en}"
    );
    assert!(en.contains("  native_php strlen\n"), "{en}");
    assert!(!en.contains("std calls"), "{en}");
    assert!(
        en.contains("  conditionals:\n") && en.contains("  branches: L"),
        "{en}"
    );
    assert!(en.contains("  calls in order:\n"), "{en}");
    assert!(
        hu.contains("(procedurális fájl — nincs class/interface/trait)\n"),
        "{hu}"
    );
    assert!(
        hu.contains("  elágazások:\n") && hu.contains("  ágak: L"),
        "{hu}"
    );
    assert!(hu.contains("  hívások sorrendben:\n"), "{hu}");
}

#[test]
fn empty_results_follow_the_language() {
    let rows = [row("src/Shop.php", CLASS)];
    assert_eq!(
        both("const", &rows),
        ("(no matches)\n".into(), "(nincs találat)\n".into())
    );
    // a `--strings` nulla találatánál a „nincs találat” után az illesztési szabály és a következő lépés is áll
    let (en, hu) = both("strings", &rows);
    assert!(en.starts_with("(no matches)\n💡 "), "{en}");
    assert!(en.contains("case-insensitive substring"), "{en}");
    assert!(hu.starts_with("(nincs találat)\n💡 "), "{hu}");
    assert!(hu.contains("kis-/nagybetű-független részlete"), "{hu}");
    let script = [row("src/plain.php", "<?php\necho 1;\n")];
    let (en, hu) = both("flow", &script);
    assert!(
        en.starts_with("(no if/match/switch branches in the selected part"),
        "{en}"
    );
    assert!(
        hu.starts_with("(nincs if/match/switch elágazás a kiválasztott részben"),
        "{hu}"
    );
    let (en, hu) = both("method-index", &rows);
    assert!(en.contains("  run()  L9-15  [public]  calls: "), "{en}");
    assert!(hu.contains("  run()  L9-15  [public]  hívás: "), "{hu}");
}

#[test]
fn unknown_format_error_follows_the_language() {
    let error = |lang| {
        FormatterRegistry::with_defaults()
            .in_lang(lang)
            .render("nope", &[])
            .unwrap_err()
            .to_string()
    };
    assert!(error(Lang::En).contains("Unknown format: nope ("));
    assert!(error(Lang::Hu).contains("Ismeretlen formátum: nope ("));
}

#[test]
fn output_limit_notices_follow_the_language() {
    let limit = |lang| {
        OutputLimit::from_env(false)
            .with_value(Some(1))
            .with_lang(lang)
    };
    let index = |lang: Lang| limit(lang).method_index("a\nb".into(), "IDX".into());
    assert!(index(Lang::En).starts_with(
        "⚠ --format outline output would be 2 lines — showing the method index instead."
    ));
    assert!(
        index(Lang::Hu)
            .starts_with("⚠ A --format outline kimenete 2 sor lenne — helyette metódus-index.")
    );
    let summary = |lang: Lang| limit(lang).directory_summary("a\nb".into(), "S".into(), "api", 3);
    assert!(summary(Lang::En).starts_with(
        "⚠ --format api output would be 2 lines (3 files) — showing the summary instead."
    ));
    assert!(
        summary(Lang::Hu)
            .starts_with("⚠ A --format api kimenete 2 sor lenne (3 fájl) — helyette summary.")
    );
    assert!(summary(Lang::En).ends_with("\n\nS") && summary(Lang::Hu).ends_with("\n\nS"));
}

const PAY: &str = "<?php\nnamespace App;\n\nuse GuzzleHttp\\Client;\nuse Illuminate\\Support\\Facades\\Http;\n\nclass Pay\n{\n    public function charge(): void\n    {\n        $client = new Client();\n        $client->request('GET', '/');\n        Http::get('/x');\n        strlen('x');\n    }\n}\n";

/// Csomagtérkép a `/p` gyökérre: guzzle és laravel (lockkal), saját `App\` névtér.
fn pay_packages() -> std::sync::Arc<crate::packages::Packages> {
    use crate::packages::{Ecosystem, EcosystemPackages, Package, Packages, ProjectPackages};
    let package = |name: &str, version: &str, namespace: &str| Package {
        name: name.to_owned(),
        ecosystem: Ecosystem::Php,
        declared: Some("*".to_owned()),
        installed: Some(version.to_owned()),
        dev: false,
        namespaces: vec![namespace.to_owned()],
        auto_discovered: false,
        plugin: false,
    };
    let part = EcosystemPackages {
        root: "/p".into(),
        ecosystem: Ecosystem::Php,
        name: None,
        packages: vec![
            package("guzzlehttp/guzzle", "7.9.2", "GuzzleHttp\\"),
            package("laravel/framework", "11.31.0", "Illuminate\\"),
        ],
        installed_only: Vec::new(),
        own_namespaces: vec!["App\\".to_owned()],
        lock: Some("composer.lock".to_owned()),
    };
    std::sync::Arc::new(Packages::from_map(ProjectPackages {
        root: "/p".into(),
        parts: vec![part],
    }))
}

#[test]
fn outline_labels_package_calls_but_not_the_framework_itself() {
    let plain = row("/p/app/Pay.php", PAY);
    let mut labelled = row("/p/app/Pay.php", PAY);
    labelled.packages = Some(pay_packages());
    let before = render(Lang::En, "outline", std::slice::from_ref(&plain));
    let after = render(Lang::En, "outline", std::slice::from_ref(&labelled));
    assert!(!before.contains("guzzle: "), "{before}");
    assert!(
        after
            .lines()
            .any(|line| line.contains("guzzle: ") && line.contains("Client::request")),
        "{after}"
    );
    // a `framework_use` sor már mondja, hogy framework: a `laravel:` címke elmarad
    assert!(!after.contains("laravel: "), "{after}");
    // a címkén kívül a kimenet ugyanaz (nincs új sor, fejléc)
    assert_eq!(
        before.lines().count() + 1,
        after.lines().count(),
        "{before}\n{after}"
    );
}

#[test]
fn outline_without_a_matching_package_is_unchanged() {
    use crate::packages::{Ecosystem, EcosystemPackages, Packages, ProjectPackages};
    let plain = row("/p/app/Pay.php", PAY);
    let mut other = row("/p/app/Pay.php", PAY);
    // csak egy Node-rész: a PHP-hívások egyike sem kap csomagot
    other.packages = Some(std::sync::Arc::new(Packages::from_map(ProjectPackages {
        root: "/p".into(),
        parts: vec![EcosystemPackages {
            root: "/p".into(),
            ecosystem: Ecosystem::Node,
            name: None,
            packages: Vec::new(),
            installed_only: Vec::new(),
            own_namespaces: Vec::new(),
            lock: None,
        }],
    })));
    for format in ["outline", "json"] {
        assert_eq!(
            render(Lang::En, format, std::slice::from_ref(&plain)),
            render(Lang::En, format, std::slice::from_ref(&other)),
            "{format}"
        );
    }
}

#[test]
fn json_calls_carry_the_full_package_name_and_version() {
    let mut labelled = row("/p/app/Pay.php", PAY);
    labelled.packages = Some(pay_packages());
    let text = render(Lang::En, "json", std::slice::from_ref(&labelled));
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let calls = json[0]["calls"].as_array().unwrap();
    let package_of = |resolved: &str| {
        let call = calls
            .iter()
            .find(|call| call["resolved"] == resolved)
            .unwrap_or_else(|| panic!("{resolved}: {text}"));
        // a verzió nem ismétlődik hívásonként: a fájl `packages` táblájában van, egyszer
        assert!(call.get("package_version").is_none(), "{call}");
        let name = call["package"].clone();
        let version = json[0]["packages"][name.as_str().unwrap_or_default()].clone();
        (name, version)
    };
    assert_eq!(
        package_of("GuzzleHttp\\Client::request"),
        (
            serde_json::json!("guzzlehttp/guzzle"),
            serde_json::json!("7.9.2")
        )
    );
    assert_eq!(
        package_of("Illuminate\\Support\\Facades\\Http::get"),
        (
            serde_json::json!("laravel/framework"),
            serde_json::json!("11.31.0")
        )
    );
    // a saját kód és a natív függvény: nincs `package` kulcs
    let strlen = calls
        .iter()
        .find(|call| call["target"] == "strlen")
        .unwrap();
    assert!(strlen.get("package").is_none(), "{strlen}");
    // csomagtérkép nélkül egy hívásnak sincs `package` kulcsa
    let plain = render(Lang::En, "json", &[row("/p/app/Pay.php", PAY)]);
    assert!(!plain.contains("\"package\""), "{plain}");
}

const BOARD: &str = "<?php\nnamespace App\\Http\\Controllers;\n\nuse Inertia\\Inertia;\n\nclass BoardController\n{\n    public function show()\n    {\n        return Inertia::render('Board', ['title' => 'x']);\n    }\n\n    public function gone()\n    {\n        return inertia('Gone');\n    }\n}\n";

/// Inertia-kötések a `/p` gyökérre: `resources/js/Pages`, a `Board.vue` létezik, két render-hely.
fn board_inertia() -> std::sync::Arc<crate::packages::Inertia> {
    std::sync::Arc::new(crate::packages::Inertia::fixture(
        std::path::Path::new("/p"),
        "resources/js/Pages",
        &["resources/js/Pages/Board.vue"],
        &[
            (
                "app/Http/Controllers/BoardController.php",
                "BoardController",
                "show",
                10,
                "Board",
            ),
            (
                "app/Http/Controllers/BoardEditor.php",
                "BoardEditor",
                "edit",
                31,
                "Board",
            ),
        ],
    ))
}

#[test]
fn outline_links_inertia_render_calls_to_their_page_file() {
    let plain = row("/p/app/Http/Controllers/BoardController.php", BOARD);
    let mut linked = row("/p/app/Http/Controllers/BoardController.php", BOARD);
    linked.inertia = Some(board_inertia());
    let before = render(Lang::En, "outline", std::slice::from_ref(&plain));
    let (after, hu) = both("outline", std::slice::from_ref(&linked));
    assert!(!before.contains(" → "), "{before}");
    assert!(
        after
            .lines()
            .any(|line| line.contains("Inertia::render → Pages/Board.vue")),
        "{after}"
    );
    assert!(
        after
            .lines()
            .any(|line| line.contains("inertia → Pages/Gone.vue (missing)")),
        "{after}"
    );
    assert!(hu.contains("inertia → Pages/Gone.vue (hiányzik)"), "{hu}");
    // csak a hívás-sorok kapnak nyilat: a sorok száma ugyanaz, a PHP-fájlnak nincs `rendered by:` sora
    assert_eq!(before.lines().count(), after.lines().count(), "{after}");
    assert!(!after.contains("rendered by:"), "{after}");
}

#[test]
fn json_render_calls_carry_the_inertia_page() {
    let mut linked = row("/p/app/Http/Controllers/BoardController.php", BOARD);
    linked.inertia = Some(board_inertia());
    let text = render(Lang::En, "json", std::slice::from_ref(&linked));
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let calls = json[0]["calls"].as_array().unwrap();
    let render_call = calls
        .iter()
        .find(|call| call["resolved"] == "Inertia\\Inertia::render")
        .unwrap_or_else(|| panic!("{text}"));
    assert_eq!(
        render_call["inertia_page"],
        serde_json::json!("resources/js/Pages/Board.vue")
    );
    assert!(
        render_call.get("inertia_page_missing").is_none(),
        "{render_call}"
    );
    let helper = calls
        .iter()
        .find(|call| call["target"] == "inertia")
        .unwrap_or_else(|| panic!("{text}"));
    assert_eq!(
        helper["inertia_page"],
        serde_json::json!("resources/js/Pages/Gone.vue")
    );
    assert_eq!(helper["inertia_page_missing"], serde_json::json!(true));
    assert_eq!(text.matches("\"inertia_page\"").count(), 2, "{text}");
}

#[test]
fn outline_and_json_without_inertia_are_unchanged() {
    // egy Inertia-projekt render-hívás nélküli fájlja: a kötésekkel is a régi kimenet
    let plain = row("/p/app/Pay.php", PAY);
    let mut linked = row("/p/app/Pay.php", PAY);
    linked.inertia = Some(board_inertia());
    for format in ["outline", "json"] {
        assert_eq!(
            render(Lang::En, format, std::slice::from_ref(&plain)),
            render(Lang::En, format, std::slice::from_ref(&linked)),
            "{format}"
        );
    }
}

#[test]
fn page_outline_has_one_rendered_by_line() {
    let language = LanguageRegistry::with_defaults();
    let path = "/p/resources/js/Pages/Board.vue";
    let vue = language.for_path(std::path::Path::new(path)).unwrap();
    let text = "<script setup>\ndefineProps({ title: String })\n</script>\n<template><h1>{{ title }}</h1></template>\n";
    let graph = vue
        .analyze(&SourceFile::new(path, text.as_bytes().to_vec(), None))
        .unwrap()
        .graph;
    let plain = QueryResult::new(graph.clone(), None);
    let mut linked = QueryResult::new(graph, None);
    linked.inertia = Some(board_inertia());
    let before = render(Lang::En, "outline", std::slice::from_ref(&plain));
    let (after, hu) = both("outline", std::slice::from_ref(&linked));
    assert_eq!(before.lines().count() + 1, after.lines().count(), "{after}");
    let mut lines = after.lines();
    assert!(lines.next().unwrap().starts_with("FILE  "), "{after}");
    assert_eq!(
        lines.next(),
        Some("rendered by: BoardController::show L10 (+1)"),
        "{after}"
    );
    assert!(
        hu.contains("renderelő: BoardController::show L10 (+1)"),
        "{hu}"
    );
}

#[test]
fn php_outline_lists_top_level_functions() {
    // procedurális fájl: a `functions (N):` szakasz a fejléc után, soronként `név()  Lx-y`
    let script = "<?php\nfunction a(int $x): int\n{\n    return $x;\n}\nfunction b() {}\na(1);\n";
    let en = render(Lang::En, "outline", &[row("src/fn.php", script)]);
    assert!(
        en.contains("(procedural file — no class/interface/trait)\n  functions (2):\n    a()  L2-5\n    b()  L6-6\n"),
        "{en}"
    );
    // hívás nélküli, csak függvényes fájl is listázza őket
    let only = render(
        Lang::En,
        "outline",
        &[row("src/only.php", "<?php\nfunction a() {}\n")],
    );
    assert!(only.contains("  functions (1):\n    a()  L2-2\n"), "{only}");
    // osztályos fájl: az osztály után
    let mixed = "<?php\nfunction helper() {}\nclass A { function m() {} }\n";
    let en = render(Lang::En, "outline", &[row("src/mixed.php", mixed)]);
    assert!(
        en.contains("class A  L3-3\n  m()  L3-3\n  functions (1):\n    helper()  L2-2\n"),
        "{en}"
    );
    // függvény nélküli fájlnál nincs szakasz
    let en = render(Lang::En, "outline", &[row("src/run.php", SCRIPT)]);
    assert!(!en.contains("functions ("), "{en}");
}

/// Egy osztály `count` darab `build<NNN>` metódussal, mind a `normalize`-t hívja; a `special` sorszámú a
/// `rebuild`-et is.
fn numbered_class(count: usize, special: usize) -> String {
    let mut text = String::from(
        "<?php\nnamespace App;\n\nclass Report\n{\n    public function normalize(array $out): array\n    {\n        return $out;\n    }\n",
    );
    for n in 1..=count {
        let extra = if n == special {
            "        $this->rebuild($rows);\n"
        } else {
            ""
        };
        text.push_str(&format!(
            "    public function build{n:03}(array $rows): array\n    {{\n{extra}        return $this->normalize($rows);\n    }}\n"
        ));
    }
    text.push_str(
        "    public function rebuild(array $rows): array\n    {\n        return $rows;\n    }\n}\n",
    );
    text
}

#[test]
fn outline_collapses_numbered_siblings_with_the_same_calls() {
    let rows = [row("src/Report.php", &numbered_class(7, 3))];
    let (en, hu) = both("outline", &rows);
    // hat egyforma egy sorban (a közös hívás-listával egyszer), az eltérő a saját helyén, a saját hívásaival
    assert!(
        en.contains(concat!(
            "  normalize()  L6-9\n",
            "  build001…007()  L10-38  (6 alike; 003 differ; --full expands)\n",
            "    internal_helper normalize\n",
            "  build003()  L18-22\n",
            "    internal_helper normalize, rebuild\n",
            "  rebuild()  L39-42\n",
        )),
        "{en}"
    );
    assert!(!en.contains("build002()"), "{en}");
    assert!(
        hu.contains("  build001…007()  L10-38  (6 egyforma; 003 eltér; --full kibontja)\n"),
        "{hu}"
    );
    // `--full`: minden tag külön
    let mut full = row("src/Report.php", &numbered_class(7, 3));
    full.std_calls = true;
    let expanded = render(Lang::En, "outline", std::slice::from_ref(&full));
    assert!(expanded.contains("  build002()  L14-17\n"), "{expanded}");
    assert!(!expanded.contains("alike"), "{expanded}");
    // a kijelölt metódusok sem vonódnak össze
    let mut picked = row("src/Report.php", &numbered_class(7, 3));
    picked.methods = Some((1..=7).map(|n| format!("build{n:03}")).collect());
    let chosen = render(Lang::En, "outline", std::slice::from_ref(&picked));
    assert!(chosen.contains("  build002()  L14-17\n"), "{chosen}");
    assert!(!chosen.contains("alike"), "{chosen}");
}

#[test]
fn outline_keeps_a_short_numbered_run_apart() {
    // négy egyforma kevés az összevonáshoz
    let en = render(
        Lang::En,
        "outline",
        &[row("src/Report.php", &numbered_class(4, 0))],
    );
    assert!(en.contains("  build001()  L10-13\n"), "{en}");
    assert!(en.contains("  build004()  L22-25\n"), "{en}");
    assert!(!en.contains("alike"), "{en}");
}

#[test]
fn php_targets_are_shortened_only_when_the_short_name_is_unambiguous_in_the_file() {
    let graph_of = |path: &str| {
        let mut builder = crate::model::FileGraphBuilder::new(path);
        builder.namespace_if_unset(Some("App\\Services".to_owned()));
        builder.import("Order".to_owned(), "App\\Models\\Order".to_owned());
        builder.import("Helper".to_owned(), "Vendor\\Tool".to_owned());
        builder.build()
    };
    let php = graph_of("/p/app/Services/Billing.php");
    let short = |target: &str| super::short_php_target(&php, target).map(str::to_owned);
    // importált osztály és a fájl saját névtere: rövid név
    assert_eq!(
        short("App\\Models\\Order::save").as_deref(),
        Some("Order::save")
    );
    assert_eq!(
        short("\\App\\Models\\Order::save").as_deref(),
        Some("Order::save")
    );
    assert_eq!(short("App\\Models\\Order").as_deref(), Some("Order"));
    assert_eq!(
        short("App\\Services\\Ledger::post").as_deref(),
        Some("Ledger::post")
    );
    // a rövid nevet más import viseli, álnéven importált, al-névtér, nincs névtér: a teljes név marad
    assert_eq!(short("Other\\Order::save"), None);
    assert_eq!(short("Vendor\\Tool::work"), None);
    assert_eq!(short("App\\Services\\Sub\\Deep::run"), None);
    assert_eq!(short("Order::save"), None);
    assert_eq!(short("save"), None);
    // nem PHP-fájl: nincs rövidítés
    let ts = graph_of("/p/src/billing.ts");
    assert_eq!(
        super::short_php_target(&ts, "App\\Models\\Order::save"),
        None
    );
}

#[test]
fn outline_lists_imported_and_same_namespace_targets_by_short_name() {
    let text = "<?php\nnamespace App\\Services;\n\nuse App\\Models\\Order;\n\nclass Billing\n{\n    private Ledger $ledger;\n\n    public function run(Order $order): void\n    {\n        $order->save();\n        $this->ledger->post();\n    }\n}\n";
    let en = render(
        Lang::En,
        "outline",
        &[row("/p/app/Services/Billing.php", text)],
    );
    assert!(en.contains("NS:App\\Services"), "{en}");
    assert!(en.contains("Order::save"), "{en}");
    assert!(en.contains("Ledger::post"), "{en}");
    assert!(!en.contains("App\\Models\\Order::save"), "{en}");
    assert!(!en.contains("App\\Services\\Ledger::post"), "{en}");
    // a gépi kimenetben a teljes név marad
    let json = render(
        Lang::En,
        "json",
        &[row("/p/app/Services/Billing.php", text)],
    );
    assert!(json.contains("App\\\\Models\\\\Order::save"), "{json}");
}

/// Egy `Samples` osztály egy metódusában a megadott literálok (soronként egy).
fn samples_row(values: &[String]) -> QueryResult {
    let mut text = String::from("<?php\nclass Samples\n{\n    public function run()\n    {\n");
    for (n, value) in values.iter().enumerate() {
        text.push_str(&format!("        $a{n} = '{value}';\n"));
    }
    text.push_str("    }\n}\n");
    row("a.php", &text)
}

fn strings_en(rows: &[QueryResult], filter: &str, limit: Option<usize>) -> String {
    use super::Formatter;
    super::strings::Strings {
        filter: filter.into(),
        limit,
        skip_tests: false,
    }
    .format(rows, Lang::En)
}

#[test]
fn strings_collapse_digit_variants_into_one_line() {
    let values: Vec<String> = (1..=600).map(|n| format!("Sample label {n}")).collect();
    let out = strings_en(&[samples_row(&values)], "label", None);
    assert!(out.contains("L6-L605 ×600 \"Sample label #\""), "{out}");
    assert!(out.lines().count() <= 3, "{out}");
}

#[test]
fn strings_are_capped_per_file_and_the_limit_overrides_the_default() {
    // számjegy nélküli, különböző értékek: nincs mit összevonni
    let values: Vec<String> = (0..60u8)
        .map(|n| {
            format!(
                "word {}{}",
                (b'a' + n / 26) as char,
                (b'a' + n % 26) as char
            )
        })
        .collect();
    let rows = [samples_row(&values)];
    let out = strings_en(&rows, "word", None);
    assert_eq!(
        out.lines().filter(|l| l.starts_with("  L")).count(),
        40,
        "{out}"
    );
    assert!(
        out.contains("… 20 more in this file (narrow the pattern, or full=true)"),
        "{out}"
    );
    let out = strings_en(&rows, "word", Some(10));
    assert_eq!(
        out.lines().filter(|l| l.starts_with("  L")).count(),
        10,
        "{out}"
    );
    assert!(out.contains("… 50 more in this file"), "{out}");
}
