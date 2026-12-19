use callgraph::query::{OutputLimit, SelectorSet};
use std::path::PathBuf;

#[test]
fn selector_rejects_mixed_arguments() {
    let args = vec![PathBuf::from("a.php::one"), PathBuf::from("b.php")];
    assert!(SelectorSet::parse(&args).is_err());
}

#[test]
fn selector_groups_methods_by_file() {
    let args = vec![PathBuf::from("a.php::one"), PathBuf::from("a.php::two")];
    let selectors = SelectorSet::parse(&args).unwrap();
    assert_eq!(
        selectors
            .methods_for(std::path::Path::new("a.php"))
            .unwrap(),
        ["one", "two"]
    );
}

#[test]
fn output_limit_can_be_overridden() {
    let limited = OutputLimit::from_env(false).with_value(Some(1));
    assert!(
        limited
            .method_index("a\nb".into(), "index".into())
            .starts_with('⚠')
    );
}

#[test]
fn bare_method_selector_finds_the_object_literal_method() {
    let dir = std::env::temp_dir().join(format!("callgraph-objsel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("store.ts"),
        "export const store = {\n  fetch() {\n    return 1\n  },\n  save: () => 2,\n}\n",
    )
    .unwrap();
    let engine = callgraph::query::QueryEngine::new(Some(&dir), None);
    let pick = |sel: &str| {
        engine
            .query(&SelectorSet::parse(&[PathBuf::from(sel)]).unwrap())
            .map(|rows| rows[0].methods.clone().unwrap())
    };
    // a pont nélküli név az `obj.name` metódusra is illeszkedik, a teljes név továbbra is működik
    assert_eq!(pick("store.ts::fetch").unwrap(), ["store.fetch"]);
    assert_eq!(pick("store.ts::store.save").unwrap(), ["store.save"]);
    assert!(pick("store.ts::missing").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn partly_missing_method_selection_keeps_the_found_ones_and_warns() {
    let dir = std::env::temp_dir().join(format!("callgraph-partsel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.ts"),
        "export function alpha() {\n  return 1\n}\nexport function beta() {\n  return 2\n}\n",
    )
    .unwrap();
    let engine = callgraph::query::QueryEngine::new(Some(&dir), None);
    let parse = |sels: &[&str]| {
        SelectorSet::parse(&sels.iter().map(PathBuf::from).collect::<Vec<_>>()).unwrap()
    };
    // one of three is missing: the two existing ones come back and a single warning line names the missing one
    let rows = engine
        .query(&parse(&["a.ts::alpha", "a.ts::gamma", "a.ts::beta"]))
        .unwrap();
    assert_eq!(rows[0].methods.clone().unwrap(), ["alpha", "beta"]);
    let warnings = engine.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("⚠ no such method: gamma (in a.ts)")
            || warnings[0].starts_with("⚠ nincs ilyen metódus: gamma"),
        "{warnings:?}"
    );
    // nothing found: still an error, no warning
    let engine = callgraph::query::QueryEngine::new(Some(&dir), None);
    assert!(
        engine
            .query(&parse(&["a.ts::gamma", "a.ts::delta"]))
            .is_err()
    );
    assert!(engine.warnings().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_container_name_selects_the_span_of_each_of_its_blocks() {
    let dir = std::env::temp_dir().join(format!("callgraph-containersel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.rs"),
        "struct Shop {\n    n: u32,\n}\n\nimpl Shop {\n    fn a(&self) {}\n}\n\nimpl Shop {\n    fn b(&self) {}\n}\n",
    )
    .unwrap();
    let engine = callgraph::query::QueryEngine::new(Some(&dir), None);
    let rows = engine
        .query(&SelectorSet::parse(&[PathBuf::from("a.rs::Shop")]).unwrap())
        .unwrap();
    // a típusnév a struct tartományát adja (nem „nincs ilyen metódus”); az `impl` blokkok egy konténerbe olvadnak
    let mut spans: Vec<(u32, Option<u32>)> = rows[0]
        .graph
        .methods
        .iter()
        .filter(|m| m.name == "Shop")
        .map(|m| (m.line, m.end_line))
        .collect();
    spans.sort();
    assert_eq!(spans, [(1, Some(3))]);
    assert_eq!(rows[0].methods.clone().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn outline_hides_std_calls_unless_the_engine_is_asked_or_the_rows_are_filtered() {
    use callgraph::i18n::Lang;
    use callgraph::query::format::FormatterRegistry;
    use callgraph::query::{QueryEngine, QueryResult};
    let dir = std::env::temp_dir().join(format!("callgraph-stdcalls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("shop.php"),
        "<?php\nclass Shop\n{\n    public function run(array $xs): int\n    {\n        $this->log();\n        return count($xs) + strlen('a');\n    }\n\n    private function log(): void\n    {\n    }\n}\n",
    )
    .unwrap();
    let selectors = SelectorSet::parse(&[PathBuf::from("shop.php")]).unwrap();
    let render = |format: &str, rows: &[QueryResult]| {
        FormatterRegistry::with_defaults()
            .in_lang(Lang::En)
            .render_with(format, rows, None, None)
            .unwrap()
    };
    // alapból: a beépített hívások (`count`, `strlen`) helyett egy záró sor; a projekt hívása megmarad
    let rows = QueryEngine::new(Some(&dir), None)
        .query(&selectors)
        .unwrap();
    let outline = render("outline", &rows);
    assert!(!outline.contains("native_php"), "{outline}");
    assert!(outline.contains("log"), "{outline}");
    assert!(outline.ends_with("(+2 std: count, strlen)\n"), "{outline}");
    // a gépi formátum változatlan: a json-ban minden hívás benne van
    let json = render("json", &rows);
    assert!(
        json.contains("strlen") && json.contains("native_php"),
        "{json}"
    );
    // `--full` (with_std_calls): minden hívás kiírva, záró sor nélkül
    let rows = QueryEngine::new(Some(&dir), None)
        .with_std_calls(true)
        .query(&selectors)
        .unwrap();
    let outline = render("outline", &rows);
    assert!(
        outline.contains("    native_php count, strlen\n"),
        "{outline}"
    );
    assert!(!outline.contains("std calls"), "{outline}");
    // szűrt sorok (`--category`): a kért kategória nem maradhat el
    let rows = QueryEngine::new(Some(&dir), None)
        .query_filtered(&selectors, None, Some(&["native_php".to_owned()]))
        .unwrap();
    let outline = render("outline", &rows);
    assert!(
        outline.contains("    native_php count, strlen\n"),
        "{outline}"
    );
    assert!(!outline.contains("std calls"), "{outline}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closure_addresses_select_just_the_closure_node() {
    let dir = std::env::temp_dir().join(format!("callgraph-closuresel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.php"),
        "<?php\nclass A\n{\n    public function run($items)\n    {\n        return array_map(function ($x) {\n            return strlen($x);\n        }, $items);\n    }\n}\n",
    )
    .unwrap();
    let engine = callgraph::query::QueryEngine::new(Some(&dir), None);
    let pick = |sel: &str| {
        engine
            .query(&SelectorSet::parse(&[PathBuf::from(sel)]).unwrap())
            .map(|rows| rows[0].methods.clone().unwrap())
    };
    // a rövid cím, a befoglalóval és az osztállyal minősített cím is a csomópont teljes nevére oldódik
    assert_eq!(pick("a.php::{closure@6}").unwrap(), ["run.{closure@6}"]);
    assert_eq!(pick("a.php::run.{closure@6}").unwrap(), ["run.{closure@6}"]);
    assert_eq!(pick("a.php::A::{closure@6}").unwrap(), ["run.{closure@6}"]);
    assert!(pick("a.php::{closure@7}").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
