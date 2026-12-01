//! JS / TS / Vue modul-szintű konstansok: a használóik (`callers <fájl>::<NÉV>`, `--const`) megtalálhatók.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use callgraph::cli::{CliArgs, build_command};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("callgraph-jsconst-{}-{n}-{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }

    fn run(&self, args: Vec<String>) -> String {
        let command = build_command(CliArgs::parse(args).unwrap()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
        String::from_utf8(out).unwrap().replace('\\', "/")
    }

    /// `callers <fájl>::<név>` a projektben.
    fn callers(&self, file: &str, name: &str) -> String {
        self.run(vec![
            "callers".into(),
            format!("{}::{name}", self.0.join(file).display()),
            "--project".into(),
            self.0.to_string_lossy().into_owned(),
        ])
    }

    /// `show --const <név> <mappa>` a projektben.
    fn constants(&self, name: &str) -> String {
        self.run(vec![
            "show".into(),
            "--project".into(),
            self.0.to_string_lossy().into_owned(),
            "--const".into(),
            name.into(),
            self.0.to_string_lossy().into_owned(),
        ])
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const A_JS: &str = "export const LIMIT = 10;\nexport function first() { return LIMIT + 1; }\nexport const second = () => LIMIT * 2;\nfunction shadow(LIMIT) { return LIMIT; }\n";
const B_JS: &str = "import { LIMIT } from './a.js';\nexport function third() { return LIMIT; }\n";
const C_TS: &str = "export const MAX_ITEMS: number = 5;\nexport type Max = typeof MAX_ITEMS;\nexport function within(n: number): boolean { return n <= MAX_ITEMS; }\nexport function typed(x: typeof MAX_ITEMS): void {}\n";
const CARD_VUE: &str = "<script setup>\nconst MAX = 3\nfunction go() { return MAX }\n</script>\n<template><div /></template>\n";

#[test]
fn callers_of_a_js_constant_are_the_functions_reading_it() {
    let project = TempDir::new();
    project.write("a.js", A_JS);
    project.write("b.js", B_JS);
    let out = project.callers("a.js", "LIMIT");
    assert!(out.starts_with("a.js  a::LIMIT()  L1-1  [const"), "{out}");
    let certain = out.split_once("(?)").map_or(out.as_str(), |(c, _)| c);
    assert!(certain.contains("  a.js  a::first()  L2-2\n"), "{out}");
    assert!(certain.contains("  a.js  a::second()  L3-3\n"), "{out}");
    // a másik fájl importált használata is biztos hívó; az árnyékoló paraméter nem
    assert!(certain.contains("  b.js  b::third()  L2-2\n"), "{out}");
    assert!(!out.contains("shadow"), "{out}");
}

#[test]
fn the_const_search_lists_the_uses_not_only_the_definition() {
    let project = TempDir::new();
    project.write("a.js", A_JS);
    project.write("b.js", B_JS);
    let out = project.constants("LIMIT");
    assert!(out.contains("[definition] = 10"), "{out}");
    assert!(out.contains("a::first"), "{out}");
    assert!(out.contains("a::second"), "{out}");
    assert!(out.contains("b::third"), "{out}");
    assert!(!out.contains("shadow"), "{out}");
}

#[test]
fn a_ts_constant_is_not_read_in_type_positions() {
    let project = TempDir::new();
    project.write("c.ts", C_TS);
    let out = project.callers("c.ts", "MAX_ITEMS");
    assert!(out.contains("  c.ts  c::within()  L3-3\n"), "{out}");
    assert!(!out.contains("c::typed()"), "{out}");
    let consts = project.constants("MAX_ITEMS");
    assert!(consts.contains("c::within"), "{consts}");
    assert!(!consts.contains("c::typed"), "{consts}");
}

#[test]
fn a_camel_case_literal_constant_has_callers_and_a_const_entry() {
    let project = TempDir::new();
    project.write(
        "cfg.js",
        "export const config = { timeout: 5 };\nexport function wait() { return config.timeout; }\n",
    );
    project.write(
        "use.js",
        "import { config } from './cfg.js';\nexport function other() { return config; }\n",
    );
    let out = project.callers("cfg.js", "config");
    assert!(out.contains("  cfg.js  cfg::wait()  L2-2\n"), "{out}");
    assert!(out.contains("  use.js  use::other()  L2-2\n"), "{out}");
    let consts = project.constants("config");
    assert!(consts.contains("[definition] = {"), "{consts}");
    assert!(consts.contains("cfg::wait"), "{consts}");
}

#[test]
fn a_vue_script_setup_constant_has_callers() {
    let project = TempDir::new();
    project.write("Card.vue", CARD_VUE);
    let out = project.callers("Card.vue", "MAX");
    assert!(out.contains("  Card.vue  Card::go()  L3-3\n"), "{out}");
}
