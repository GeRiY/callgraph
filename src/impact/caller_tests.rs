//! The callers of a changed symbol on a small Rust project: the call form filters the name-only (`?`) matches, and
//! they are dropped when the symbol has a certain caller.

use std::path::PathBuf;

use super::diff::{FileDiff, Status};
use super::{SymbolReport, analyse};
use crate::analysis::Analyzer;

/// A temporary project (removed on drop); the graph store lives inside it.
struct TempProject(PathBuf);

impl TempProject {
    fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-impact-callers-{}-{n}-{id}",
            std::process::id()
        ));
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    /// The symbol reports of a one-line change at `line` of `path`.
    fn changed(&self, path: &str, line: u32) -> Vec<SymbolReport> {
        let diff = FileDiff {
            path: path.to_owned(),
            old_path: None,
            status: Status::Modified,
            binary: false,
            added: vec![(line, line)],
            removed_after: Vec::new(),
        };
        let (reports, unmapped) = analyse(&self.0, &Analyzer::with_defaults(), &[diff], 1).unwrap();
        assert!(unmapped.is_empty(), "{unmapped:?}");
        reports.into_iter().flat_map(|file| file.symbols).collect()
    }

    /// `(caller, uncertain)` of the one symbol changed at `line` of `src/help.rs`.
    fn callers_at(&self, line: u32) -> Vec<(String, bool)> {
        let symbols = self.changed("src/help.rs", line);
        assert_eq!(symbols.len(), 1);
        symbols[0]
            .callers
            .iter()
            .map(|caller| (caller.who(), caller.uncertain))
            .collect()
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const HELP: &str = "pub struct Help;\n\nimpl Help {\n    pub fn text() -> String {\n        String::new()\n    }\n\n    pub fn blank() -> String {\n        String::new()\n    }\n\n    pub fn title(&self) -> String {\n        String::new()\n    }\n\n    pub fn only(&self) -> String {\n        String::new()\n    }\n}\n";

const PAGE: &str = "use crate::help::Help;\n\npub fn label(label: &Unknown) -> String {\n    label.inner.text()\n}\n\npub fn show() -> String {\n    Help::text()\n}\n\npub fn empty(x: &Unknown) -> String {\n    x.inner.blank()\n}\n\npub fn head(h: &Help) -> usize {\n    h.title().len()\n}\n\npub fn guess(other: &Unknown) -> usize {\n    other.inner.title().len()\n}\n\npub fn maybe(x: &Unknown) -> String {\n    x.inner.only()\n}\n";

fn project() -> TempProject {
    TempProject::new(&[
        (
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "mod help;\nmod page;\n"),
        ("src/help.rs", HELP),
        ("src/page.rs", PAGE),
    ])
}

#[test]
fn a_dot_call_is_not_a_caller_of_an_associated_function_without_self() {
    let project = project();
    // `Help::text()` has no `self`: `label.inner.text()` (another type's method) is not its caller
    assert_eq!(project.callers_at(5), [("page::show".to_owned(), false)]);
    // no certain caller either: the name-only fallback does not bring the dot-call back
    assert!(project.callers_at(9).is_empty());
}

#[test]
fn name_only_callers_are_dropped_when_a_certain_caller_exists() {
    let project = project();
    // `Help::title(&self)`: `h.title()` is certain, so `other.inner.title()` (`?`) is left out
    assert_eq!(project.callers_at(13), [("page::head".to_owned(), false)]);
    // `Help::only(&self)` has only a name-only caller: it stays, marked uncertain
    assert_eq!(project.callers_at(17), [("page::maybe".to_owned(), true)]);
}

/// A Rust project with `target()`, a chain of `links` functions above it and one `#[test]` calling the top.
fn chain(links: usize) -> TempProject {
    let mut chain = "pub fn target() {}\n".to_owned();
    for n in 1..=links {
        let below = if n == 1 {
            "target".to_owned()
        } else {
            format!("c{}", n - 1)
        };
        chain.push_str(&format!("fn c{n}() {{\n    {below}();\n}}\n"));
    }
    let top = if links == 0 {
        "target".to_owned()
    } else {
        format!("c{links}")
    };
    chain.push_str(&format!(
        "#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn deep() {{\n        {top}();\n    }}\n}}\n"
    ));
    TempProject::new(&[
        (
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "mod chain;\n"),
        ("src/chain.rs", chain.as_str()),
    ])
}

#[test]
fn a_test_chain_longer_than_the_hop_limit_is_reported_truncated() {
    let long = chain(super::test_reach::MAX_HOPS as usize + 2).changed("src/chain.rs", 1);
    assert_eq!(long.len(), 1);
    assert!(!long[0].traversal.complete());
    assert!(long[0].traversal.reasons.contains(&"max_hops"));
    let short = chain(1).changed("src/chain.rs", 1);
    assert!(short[0].traversal.complete(), "{:?}", short[0].traversal);
    assert!(short[0].tests.iter().any(|test| test.name == "deep"));
}

#[test]
fn a_file_with_a_syntax_error_is_marked() {
    let project = TempProject::new(&[("src/broken.rs", "pub fn a() {\n    let x = ;\n")]);
    let diff = FileDiff {
        path: "src/broken.rs".to_owned(),
        old_path: None,
        status: Status::Modified,
        binary: false,
        added: vec![(1, 1)],
        removed_after: Vec::new(),
    };
    let (reports, _) = analyse(&project.0, &Analyzer::with_defaults(), &[diff], 1).unwrap();
    assert!(reports[0].syntax_error.is_some());
}

#[test]
fn php_symbols_carry_their_namespace_in_the_fqn_and_the_id() {
    let repository = |space: &str| {
        format!(
            "<?php\nnamespace App\\{space};\n\nclass Repository\n{{\n    public function find($id)\n    {{\n        return $id;\n    }}\n}}\n"
        )
    };
    let project = TempProject::new(&[
        ("app/Booking/Repository.php", repository("Booking").as_str()),
        ("app/Billing/Repository.php", repository("Billing").as_str()),
        (
            "app/Http/Service.php",
            "<?php\nnamespace App\\Http;\n\nuse App\\Billing\\Repository;\n\nclass Service\n{\n    public function run(Repository $r)\n    {\n        return $r->find(1);\n    }\n}\n",
        ),
    ]);
    let booking = project.changed("app/Booking/Repository.php", 8);
    assert_eq!(booking[0].fqn, "App\\Booking\\Repository::find");
    let billing = project.changed("app/Billing/Repository.php", 8);
    assert_eq!(billing[0].fqn, "App\\Billing\\Repository::find");
    assert_eq!(billing[0].callers.len(), 1);
    assert_eq!(billing[0].callers[0].fqn, "App\\Http\\Service::run");
    assert_eq!(
        super::symbol_id("app/Billing/Repository.php", &billing[0].fqn),
        "app/Billing/Repository.php#App\\Billing\\Repository::find"
    );
}

const RESOURCES: &str = "<?php\nnamespace App\\Booking;\n\nfinal class BookingResources\n{\n    public static function appointmentService(AppointmentRepository $repository): AppointmentService\n    {\n        return new AppointmentService($repository);\n    }\n}\n";

const COMPOSITION: &str = "<?php\nnamespace App\\Booking;\n\nfinal class Composition\n{\n    public static function build($resources)\n    {\n        $resources->factory(AppointmentService::class, BookingResources::appointmentService(...));\n    }\n}\n";

const COMPOSITION_TEST: &str = "<?php\nnamespace Tests\\Booking;\n\nuse App\\Booking\\Composition;\nuse PHPUnit\\Framework\\TestCase;\n\nclass CompositionTest extends TestCase\n{\n    public function test_builds_the_resources()\n    {\n        Composition::build(new \\stdClass());\n    }\n}\n";

#[test]
fn a_php_first_class_callable_reference_reaches_the_test_via_reference() {
    let project = TempProject::new(&[
        ("app/Booking/BookingResources.php", RESOURCES),
        ("app/Booking/Composition.php", COMPOSITION),
        ("tests/Booking/CompositionTest.php", COMPOSITION_TEST),
    ]);
    let symbols = project.changed("app/Booking/BookingResources.php", 8);
    assert_eq!(symbols.len(), 1);
    let symbol = &symbols[0];
    // a kompozíciós hely a metódus hivatkozója (nem hívás)
    assert_eq!(symbol.callers.len(), 1, "{:?}", symbol.callers);
    assert_eq!(symbol.callers[0].who(), "Composition::build");
    assert!(symbol.callers[0].reference);
    // a teszt a hivatkozáson át érhető el
    let test = symbol
        .tests
        .iter()
        .find(|test| test.name == "test_builds_the_resources")
        .unwrap_or_else(|| panic!("{:?}", symbol.tests));
    assert!(test.reference, "{test:?}");
}

const WIRING: &str = "<?php\nnamespace App\\Booking;\n\nclass Wiring\n{\n    public function build()\n    {\n        $a = self::helper(...);\n        $b = $this->other(...);\n        self::plain();\n        return [$a, $b];\n    }\n\n    public static function helper() { return 1; }\n\n    public function other() { return 2; }\n\n    public static function plain() { return 3; }\n}\n";

#[test]
fn self_and_this_references_resolve_and_a_plain_call_has_no_via() {
    let project = TempProject::new(&[("app/Booking/Wiring.php", WIRING)]);
    let referenced = |line: u32| {
        let symbols = project.changed("app/Booking/Wiring.php", line);
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].callers.len(), 1, "{:?}", symbols[0].callers);
        assert_eq!(symbols[0].callers[0].who(), "Wiring::build");
        symbols[0].callers[0].reference
    };
    assert!(referenced(14), "self::helper(...)");
    assert!(referenced(16), "$this->other(...)");
    assert!(!referenced(18), "self::plain() is a real call");
}
#[test]
fn a_test_attribute_method_is_a_runnable_test_with_its_attributes() {
    let project = TempProject::new(&[
        (
            "app/AppointmentService.php",
            "<?php\nnamespace App;\n\nclass AppointmentService\n{\n    public function cancel($id)\n    {\n        return $id;\n    }\n}\n",
        ),
        (
            "tests/AppointmentTest.php",
            "<?php\nnamespace Tests;\n\nuse App\\AppointmentService;\nuse PHPUnit\\Framework\\Attributes\\Test;\n\nfinal class AppointmentTest\n{\n    #[Test]\n    public function cancellation(AppointmentService $service)\n    {\n        $service->cancel(1);\n    }\n}\n",
        ),
    ]);
    let symbols = project.changed("app/AppointmentService.php", 8);
    assert_eq!(symbols.len(), 1);
    let test = symbols[0]
        .tests
        .iter()
        .find(|test| test.name == "cancellation")
        .expect("the #[Test] method reaches the changed method");
    assert_eq!(test.attributes[0].name, "Test");
    assert_eq!(
        test.attributes[0].fqn,
        "PHPUnit\\Framework\\Attributes\\Test"
    );
    // the JSON entry of a test carries the attributes; a plain caller / symbol has no key
    let json = super::render::caller_json(test);
    assert_eq!(
        json["attributes"][0]["fqn"],
        "PHPUnit\\Framework\\Attributes\\Test"
    );
    assert!(
        super::render::symbol_json("app/AppointmentService.php", &symbols[0])
            .get("attributes")
            .is_none()
    );
}

const APPOINTMENTS: &str = "<?php\nnamespace App\\Booking;\n\nclass AppointmentService\n{\n    public function cancel(int $id): bool\n    {\n        return true;\n    }\n\n    public function book(int $id): bool\n    {\n        return false;\n    }\n}\n";

const PEST_TESTS: &str = "<?php\nuse App\\Booking\\AppointmentService;\n\ntest('cancellation', function (AppointmentService $service): void {\n    expect($service->cancel(42))->toBeTrue();\n});\n\ntest('booking', function (AppointmentService $service): void {\n    expect($service->book(1))->toBeFalse();\n});\n";

const FACTORY_CLASS: &str = "<?php\nnamespace App\\Booking;\n\nclass BookingResources\n{\n    public function register(Resources $resources): void\n    {\n        $resources->factory(AppointmentService::class,\n            fn (AppointmentRepository $repository): AppointmentService => new AppointmentService($repository));\n    }\n}\n";

#[test]
fn impact_on_a_service_method_reaches_only_the_pest_test_that_calls_it() {
    let project = TempProject::new(&[
        ("app/Booking/AppointmentService.php", APPOINTMENTS),
        ("tests/Feature/CancelTest.php", PEST_TESTS),
    ]);
    let symbols = project.changed("app/Booking/AppointmentService.php", 8);
    assert_eq!(symbols.len(), 1);
    let tests: Vec<String> = symbols[0].tests.iter().map(|t| t.who()).collect();
    assert_eq!(tests, ["test('cancellation')"], "{:?}", symbols[0].tests);
    assert_eq!(symbols[0].tests[0].name, "{closure@4}");
    assert_eq!(symbols[0].tests[0].fqn, "{closure@4}");
}

#[test]
fn a_changed_line_inside_a_pest_closure_is_that_test() {
    let project = TempProject::new(&[
        ("app/Booking/AppointmentService.php", APPOINTMENTS),
        ("tests/Feature/CancelTest.php", PEST_TESTS),
    ]);
    let symbols = project.changed("tests/Feature/CancelTest.php", 9);
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].touched.label(), "test('booking')");
    assert!(
        symbols[0]
            .tests
            .iter()
            .any(|t| t.who() == "test('booking')"),
        "{:?}",
        symbols[0].tests
    );
}

#[test]
fn a_changed_line_inside_a_closure_is_the_closure_called_through_its_method() {
    let project = TempProject::new(&[("app/Booking/BookingResources.php", FACTORY_CLASS)]);
    let symbols = project.changed("app/Booking/BookingResources.php", 9);
    assert_eq!(symbols.len(), 1);
    let symbol = &symbols[0];
    assert_eq!(
        symbol.touched.label(),
        "BookingResources::register.{closure@9}()"
    );
    assert_eq!(
        symbol.fqn,
        "App\\Booking\\BookingResources::register.{closure@9}"
    );
    // a befoglaló metódus a hivatkozója (a closure le van írva, nem hívva)
    assert_eq!(symbol.callers.len(), 1, "{:?}", symbol.callers);
    assert_eq!(symbol.callers[0].who(), "BookingResources::register");
    assert!(symbol.callers[0].reference);
}

const ALPHA_TEST: &str = "<?php\nnamespace Tests;\n\nuse PHPUnit\\Framework\\TestCase;\n\nclass AlphaTest extends TestCase\n{\n    protected function setUp(): void\n    {\n        parent::setUp();\n    }\n\n    public function test_one(): void\n    {\n    }\n\n    public function test_two(): void\n    {\n    }\n}\n";
const BETA_TEST: &str = "<?php\nnamespace Tests;\n\nuse PHPUnit\\Framework\\TestCase;\n\nclass BetaTest extends TestCase\n{\n    protected function setUp(): void\n    {\n        parent::setUp();\n    }\n\n    public function test_other(): void\n    {\n    }\n}\n";

#[test]
fn a_test_class_setup_has_only_the_tests_of_its_own_class() {
    let project = TempProject::new(&[
        ("tests/AlphaTest.php", ALPHA_TEST),
        ("tests/BetaTest.php", BETA_TEST),
    ]);
    let symbols = project.changed("tests/AlphaTest.php", 10);
    assert_eq!(symbols.len(), 1);
    let mut names: Vec<&str> = symbols[0].tests.iter().map(|t| t.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["test_one", "test_two"], "{:?}", symbols[0].tests);
    assert!(
        symbols[0]
            .tests
            .iter()
            .all(|t| t.file == "tests/AlphaTest.php" && !t.uncertain)
    );
}

#[test]
fn a_component_is_linked_to_its_own_spec_file() {
    let project = TempProject::new(&[
        (
            "resources/js/Foo.vue",
            "<template><div /></template>\n<script>\nexport default {\n  setup() {\n    return {}\n  },\n}\n</script>\n",
        ),
        ("resources/js/Foo.spec.ts", "import Foo from './Foo.vue'\n"),
    ]);
    let symbols = project.changed("resources/js/Foo.vue", 5);
    assert!(!symbols.is_empty());
    for symbol in &symbols {
        assert!(
            symbol
                .tests
                .iter()
                .any(|t| t.file == "resources/js/Foo.spec.ts" && !t.uncertain),
            "{:?}",
            symbol.tests
        );
    }
}
