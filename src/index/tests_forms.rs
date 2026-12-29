//! A hívás alakja a hívó-indexben: a csak név szerinti (`?::név`) illesztés nem köt tag-hívást szabad vagy `self`
//! nélküli függvényhez; az UFCS (`Type::m(x)`) megmarad; biztos hívó mellett a bizonytalanok kérésre kimaradnak.

use super::{CallerIndex, Uncertain};
use crate::lang::rs::RustBackend;
use crate::model::FileGraph;

fn graph_of(path: &str, text: &str) -> FileGraph {
    RustBackend::with_defaults()
        .analyze_source(path, text.as_bytes())
        .graph
}

const HELP: &str = r#"pub struct Help;

impl Help {
    pub fn text() -> String {
        String::new()
    }

    pub fn title(&self) -> String {
        String::new()
    }

    pub fn only(&self) -> String {
        String::new()
    }
}

pub fn rank(files: Vec<u8>) -> Vec<u8> {
    files
}
"#;

const PAGE: &str = r#"use crate::help::Help;

pub fn label(label: &Unknown) -> String {
    label.inner.text()
}

pub fn show() -> String {
    Help::text()
}

pub fn head(h: &Help) -> usize {
    h.title().len()
}

pub fn guess(other: &Unknown) -> usize {
    other.inner.title().len()
}

pub fn maybe(x: &Unknown) -> String {
    x.inner.only()
}

pub fn ufcs(h: &Help) -> String {
    Help::only(h)
}

pub fn order(x: &Unknown) -> u8 {
    x.role.rank()
}

pub fn sorted(files: Vec<u8>) -> Vec<u8> {
    crate::help::rank(files)
}
"#;

fn index() -> CallerIndex {
    let help = graph_of("/p/src/help.rs", HELP);
    let page = graph_of("/p/src/page.rs", PAGE);
    CallerIndex::build([("/p/src/help.rs", &help), ("/p/src/page.rs", &page)])
}

/// A minta 1. szintű hívói: (hívó, bizonytalan-e), név szerint rendezve.
fn callers(index: &CallerIndex, pattern: &str, uncertain: Uncertain) -> Vec<(String, bool)> {
    let mut found: Vec<(String, bool)> = index
        .callers_filtered(pattern, 1, false, uncertain)
        .unwrap()
        .into_iter()
        .map(|row| (row.caller, row.guessed))
        .collect();
    found.sort();
    found
}

fn names(rows: &[(&str, bool)]) -> Vec<(String, bool)> {
    rows.iter()
        .map(|(name, guessed)| ((*name).to_owned(), *guessed))
        .collect()
}

#[test]
fn a_dot_call_does_not_match_a_free_function_by_name() {
    let index = index();
    // `x.role.rank()` (`?::rank`) nem a `help::rank` szabad függvény hívása; a modul-úton át írt hívás az
    assert_eq!(
        callers(&index, "help::rank$", Uncertain::Keep),
        names(&[("sorted", false)])
    );
    assert!(index.name_only_callers("rank").is_empty());
}

#[test]
fn a_dot_call_does_not_match_an_associated_function_without_self() {
    let index = index();
    // `label.inner.text()` más típus metódusa: a `self` nélküli `Help::text()` hívója csak a `Help::text()` hívás
    assert_eq!(
        callers(&index, "Help::text$", Uncertain::Keep),
        names(&[("show", false)])
    );
    let anchor = r"(?-i)(^|\W)Help::text$";
    assert!(
        index
            .name_matches(anchor, "text", "/p/src/help.rs")
            .is_empty()
    );
}

#[test]
fn an_instance_method_keeps_the_name_only_match_and_the_ufcs_call() {
    let index = index();
    // `Help::only(h)` (UFCS) biztos hívó; `x.inner.only()` név szerint, bizonytalanként illeszkedik
    assert_eq!(
        callers(&index, "Help::only$", Uncertain::Keep),
        names(&[("maybe", true), ("ufcs", false)])
    );
    let matched = index.name_matches(r"(?-i)(^|\W)Help::only$", "only", "/p/src/help.rs");
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].caller, "maybe");
    assert!(matched[0].guessed);
    assert_eq!(matched[0].level, 1);
}

#[test]
fn uncertain_callers_are_dropped_on_request() {
    let index = index();
    // van biztos hívó (`h.title()`): a `?` pótlék kimarad
    assert_eq!(
        callers(&index, "Help::title$", Uncertain::Keep),
        names(&[("guess", true), ("head", false)])
    );
    assert_eq!(
        callers(&index, "Help::title$", Uncertain::UnlessCertain),
        names(&[("head", false)])
    );
    assert_eq!(
        callers(&index, "Help::title$", Uncertain::Drop),
        names(&[("head", false)])
    );
}

#[test]
fn without_a_certain_caller_the_uncertain_ones_stay_unless_dropped() {
    let help = graph_of("/p/src/help.rs", HELP);
    let page = graph_of(
        "/p/src/page.rs",
        "pub fn maybe(x: &Unknown) -> String {\n    x.inner.only()\n}\n",
    );
    let index = CallerIndex::build([("/p/src/help.rs", &help), ("/p/src/page.rs", &page)]);
    assert_eq!(
        callers(&index, "Help::only$", Uncertain::UnlessCertain),
        names(&[("maybe", true)])
    );
    assert!(callers(&index, "Help::only$", Uncertain::Drop).is_empty());
}

#[test]
fn an_unknown_definition_keeps_the_old_behaviour() {
    let index = index();
    // a mintára nem illeszkedik ismert definíció: nincs adat, a név szerinti egyezés marad
    assert_eq!(
        callers(&index, "Gone::title$", Uncertain::Keep),
        names(&[("guess", true)])
    );
}

#[test]
fn definition_callers_split_certain_and_uncertain() {
    let help = graph_of("/p/src/help.rs", HELP);
    let page = graph_of("/p/src/page.rs", PAGE);
    let index = CallerIndex::build([("/p/src/help.rs", &help), ("/p/src/page.rs", &page)]);
    let of = |name: &str| {
        let method = help.methods.iter().find(|m| m.name == name).unwrap();
        let found = index
            .definition_callers("/p/src/help.rs", &help, method, 1)
            .unwrap();
        let who = |rows: &[super::CallerRow]| -> Vec<String> {
            rows.iter().map(|row| row.caller.clone()).collect()
        };
        (who(&found.certain), who(&found.uncertain))
    };
    assert_eq!(
        of("only"),
        (vec!["ufcs".to_owned()], vec!["maybe".to_owned()])
    );
    assert_eq!(
        of("title"),
        (vec!["head".to_owned()], vec!["guess".to_owned()])
    );
    assert_eq!(of("text"), (vec!["show".to_owned()], Vec::new()));
    assert_eq!(of("rank"), (vec!["sorted".to_owned()], Vec::new()));
}

/// Idegen típus builder-lánca (`Command::new(..).arg(..).args(..)`) és típusos lokális nem jelölt: csak a
/// típus nélküli fogadó (`x.args()`) marad név szerinti, bizonytalan hívó.
#[test]
fn a_known_external_receiver_is_not_a_name_only_candidate() {
    let own = graph_of(
        "/p/src/call.rs",
        "pub struct Call;\n\nimpl Call {\n    pub fn args(&self) -> u8 {\n        1\n    }\n}\n",
    );
    let user = graph_of(
        "/p/src/user.rs",
        "use std::process::Command;\n\n\
         pub fn chain() {\n    Command::new(\"x\").arg(\"y\").args([\"z\"]);\n}\n\n\
         pub fn local() {\n    let mut c = Command::new(\"x\");\n    c.args([\"z\"]);\n}\n\n\
         pub fn unknown() {\n    make().args();\n}\n",
    );
    let index = CallerIndex::build([("/p/src/call.rs", &own), ("/p/src/user.rs", &user)]);
    let method = own.methods.iter().find(|m| m.name == "args").unwrap();
    let found = index
        .definition_callers("/p/src/call.rs", &own, method, 1)
        .unwrap();
    let who: Vec<&str> = found.uncertain.iter().map(|r| r.caller.as_str()).collect();
    assert_eq!(who, ["unknown"], "{who:?}");
}

#[test]
fn a_php_receiver_typed_as_another_class_is_not_a_name_only_caller() {
    use crate::lang::php::PhpBackend;
    let php = |path: &str, text: &str| {
        PhpBackend::with_defaults()
            .analyze_source(path, text.as_bytes())
            .graph
    };
    let job = php(
        "/p/app/Jobs/ScrobbleJob.php",
        "<?php\nnamespace App\\Jobs;\nclass ScrobbleJob {\n    public function handle() {}\n}\n",
    );
    let scanner = php(
        "/p/app/Scanner.php",
        "<?php\nnamespace App;\nuse App\\Handlers\\FileHandler;\nclass Scanner {\n    public function __construct(private FileHandler $fileHandler) {}\n    public function run($p, $job) {\n        $this->fileHandler->handle($p);\n        $job->handle();\n    }\n}\n",
    );
    let index = CallerIndex::build([
        ("/p/app/Jobs/ScrobbleJob.php", &job),
        ("/p/app/Scanner.php", &scanner),
    ]);
    let kin = ["app\\jobs\\scrobblejob".to_owned()];
    let rows = index.name_matches_of(
        r"(?-i)(^|\W)ScrobbleJob::handle$",
        "handle",
        "/p/app/Jobs/ScrobbleJob.php",
        &kin,
    );
    // a `$this->fileHandler` típusa ismert (`FileHandler`), a `$job` ismeretlen: csak az utóbbi sor jelölt
    let lines: Vec<u32> = rows.iter().map(|row| row.line).collect();
    assert_eq!(lines, vec![8], "{rows:?}");
}

#[test]
fn a_php_call_on_a_collection_chain_is_not_a_name_only_caller() {
    use crate::lang::php::PhpBackend;
    let php = |path: &str, text: &str| {
        PhpBackend::with_defaults()
            .analyze_source(path, text.as_bytes())
            .graph
    };
    let resource = php(
        "/p/app/SongResource.php",
        "<?php\nnamespace App;\nclass SongResource {\n    public function toArray($r) {}\n}\n",
    );
    let user = php(
        "/p/app/Helper.php",
        "<?php\nnamespace App;\nclass Helper {\n    public function ids($songs) {\n        return $songs->pluck('id')->toArray();\n    }\n    public function other($x) {\n        return $x->toArray();\n    }\n}\n",
    );
    let index = CallerIndex::build([
        ("/p/app/SongResource.php", &resource),
        ("/p/app/Helper.php", &user),
    ]);
    let rows = index.name_matches_of(
        r"(?-i)(^|\W)SongResource::toArray$",
        "toArray",
        "/p/app/SongResource.php",
        &[],
    );
    // a `->pluck(…)->toArray()` gyűjteményen hívott; a `$x->toArray()` ismeretlen fogadójú: csak az utóbbi jelölt
    let lines: Vec<u32> = rows.iter().map(|row| row.line).collect();
    assert_eq!(lines, vec![8], "{rows:?}");
}
