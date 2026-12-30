//! A `modify` tesztjei: az értelmező, a behúzás, az őrök, és a teljes folyamat memóriabeli fájlrendszeren (minden
//! címzés és művelet, több fájl, verzió, szintaxis-őr, próba / diff, undo, sorvég / BOM, és egy véletlenszerű
//! alkalmaz → visszavon tulajdonság-teszt). A szövegeket nyelvfüggetlen részekre ellenőrizzük (sorszám, kód).

use std::cell::Cell;
use std::path::Path;

use super::dsl::{self, Action, Addr, Subst};
use super::guard::{self, overlaps};
use super::indent;
use super::{Modifier, ModifyRequest};
use crate::generate::error::Kind;
use crate::generate::fs::Env;
use crate::generate::testing::{FixedClock, MemFs, ROOT};

const PAY: &str = "<?php

namespace App;

use App\\Models\\Order;

class Pay
{
    private string $currency = 'EUR';

    /**
     * Charge it.
     */
    public function charge(Order $order): void
    {
        $amount = $order->total;
        $this->gateway->send($amount, 'EUR');
    }

    public function refund(Order $order): void
    {
        $this->gateway->refund($order->id);
    }
}
";

fn lines(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_owned).collect()
}

fn line_of(text: &str, n: usize) -> String {
    text.split('\n').nth(n - 1).unwrap_or_default().to_owned()
}

struct Fixture {
    fs: MemFs,
    clock: FixedClock,
}

impl Fixture {
    fn new(files: &[(&str, &str)]) -> Self {
        Self {
            fs: MemFs::with(files),
            clock: FixedClock(Cell::new(1_000)),
        }
    }

    fn pay() -> Self {
        Self::new(&[("app/Pay.php", PAY)])
    }

    fn env(&self) -> Env<'_> {
        Env {
            root: Path::new(ROOT),
            fs: &self.fs,
            clock: &self.clock,
        }
    }

    fn request(&self, file: Option<&str>, edits: &str) -> ModifyRequest {
        ModifyRequest {
            file: file.map(str::to_owned),
            edits: edits.to_owned(),
            ..ModifyRequest::default()
        }
    }

    /// Végrehajtja a kérést; az óra lép, hogy a mentések neve különbözzön.
    fn run_request(
        &self,
        request: &ModifyRequest,
    ) -> Result<Vec<String>, crate::generate::GenError> {
        self.clock.0.set(self.clock.0.get() + 1);
        Modifier::new(self.env()).run(request)
    }

    fn run(&self, file: &str, edits: &str) -> Vec<String> {
        self.run_request(&self.request(Some(file), edits))
            .unwrap_or_else(|e| panic!("{e}"))
    }

    fn fail(&self, file: &str, edits: &str) -> crate::generate::GenError {
        match self.run_request(&self.request(Some(file), edits)) {
            Ok(out) => panic!("expected an error, got {out:?}"),
            Err(e) => e,
        }
    }

    fn get(&self, rel: &str) -> String {
        self.fs.get(rel).unwrap()
    }

    fn undo(&self) {
        self.clock.0.set(self.clock.0.get() + 1);
        crate::generate::undo(self.env(), None).unwrap();
    }
}

// ───────────────────────────── értelmező ─────────────────────────────

fn parse_one(text: &str) -> Vec<dsl::Edit> {
    let files = dsl::parse(text, Some("a.php")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(files.len(), 1);
    files.into_iter().next().unwrap().edits
}

fn parse_err(text: &str) -> String {
    dsl::parse(text, Some("a.php")).unwrap_err().0
}

#[test]
fn an_inline_replace_is_one_edit() {
    let edits = parse_one("@@ 42 = $a = 1;");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].addr, Addr::Lines(42, 42));
    assert_eq!(edits[0].action, Action::Replace(vec!["$a = 1;".to_owned()]));
    assert_eq!(edits[0].input_line, 1);
}

#[test]
fn multi_line_content_runs_until_the_next_command() {
    let edits = parse_one("@@ 3-4 =\n  one\n\n  two\n@@ 9 -\n");
    assert_eq!(
        edits[0].action,
        Action::Replace(vec!["  one".into(), String::new(), "  two".into()])
    );
    assert_eq!(edits[1].addr, Addr::Lines(9, 9));
    assert_eq!(edits[1].action, Action::Delete);
    assert_eq!(edits[1].input_line, 5);
}

#[test]
fn trailing_blank_content_lines_are_dropped_but_inner_ones_stay() {
    let edits = parse_one("@@ 1 >\na\n\nb\n\n\n");
    assert_eq!(
        edits[0].action,
        Action::After(vec!["a".into(), String::new(), "b".into()])
    );
}

#[test]
fn an_escaped_marker_is_content() {
    let edits = parse_one("@@ 1 >\n\\@@ not a command\n\\x stays");
    assert_eq!(
        edits[0].action,
        Action::After(vec!["@@ not a command".into(), "\\x stays".into()])
    );
}

/// Geri jelentése (4–5. pont): az egysoros szöveg után jövő sorok az adott szerkesztés folytatásai, akkor is, ha a
/// hívásban más szerkesztés is van; a behúzott `@@` sor is parancs.
#[test]
fn inline_text_continues_until_the_next_command() {
    let edits = parse_one("@@ 2 > first\nsecond\n@@ 4 = one\ntwo\n@@ 9 -");
    assert_eq!(
        edits[0].action,
        Action::After(vec!["first".into(), "second".into()])
    );
    assert_eq!(
        edits[1].action,
        Action::Replace(vec!["one".into(), "two".into()])
    );
    assert_eq!(edits[2].action, Action::Delete);
    let indented = parse_one("  @@ 2 > a\n    @@ 3 -");
    assert_eq!(indented.len(), 2);
    assert_eq!(indented[0].action, Action::After(vec!["a".into()]));
}

#[test]
fn several_multi_line_edits_in_one_call_are_applied() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ 16 > $a = 1;\n$b = 2;\n@@ 22 =\n$this->gateway->refund($order->id);\n$this->log($order);",
    );
    let text = f.get("app/Pay.php");
    assert!(
        text.contains("        $a = 1;\n        $b = 2;\n"),
        "{text}"
    );
    assert!(
        text.contains("        $this->gateway->refund($order->id);\n        $this->log($order);\n"),
        "{text}"
    );
}

#[test]
fn crlf_input_is_accepted() {
    let edits = parse_one("@@ 2 =\r\nnew\r\n@@ 5 -\r\n");
    assert_eq!(edits[0].action, Action::Replace(vec!["new".into()]));
    assert_eq!(edits[1].action, Action::Delete);
}

#[test]
fn every_operation_parses() {
    let edits = parse_one(
        "@@ 1 = x\n@@ 2 > y\n@@ 3 < z\n@@ 4 -\n@@ 5 s/a/b/\n@@ 6 s|x/y|z|g\n@@ 7 s/a/b/ s/c/d/g",
    );
    assert_eq!(edits[0].action, Action::Replace(vec!["x".into()]));
    assert_eq!(edits[1].action, Action::After(vec!["y".into()]));
    assert_eq!(edits[2].action, Action::Before(vec!["z".into()]));
    assert_eq!(edits[3].action, Action::Delete);
    let s = |old: &str, new: &str, all| Subst {
        old: old.into(),
        new: new.into(),
        all,
    };
    assert_eq!(edits[4].action, Action::Subst(vec![s("a", "b", false)]));
    assert_eq!(edits[5].action, Action::Subst(vec![s("x/y", "z", true)]));
    assert_eq!(
        edits[6].action,
        Action::Subst(vec![s("a", "b", false), s("c", "d", true)])
    );
}

#[test]
fn a_substitution_may_replace_with_nothing_and_keep_spaces() {
    let edits = parse_one("@@ 1 s/ , 'EUR'//");
    assert_eq!(
        edits[0].action,
        Action::Subst(vec![Subst {
            old: " , 'EUR'".into(),
            new: String::new(),
            all: false
        }])
    );
}

#[test]
fn every_address_form_parses() {
    let addr = |text: &str| parse_one(&format!("@@ {text} > x"))[0].addr.clone();
    assert_eq!(addr("0"), Addr::Start);
    assert_eq!(addr("$"), Addr::End);
    assert_eq!(addr("7"), Addr::Lines(7, 7));
    assert_eq!(addr("7-9"), Addr::Lines(7, 9));
    assert_eq!(addr("charge"), Addr::Method("charge".into()));
    assert_eq!(addr("Pay::charge"), Addr::Method("Pay::charge".into()));
    assert_eq!(addr("charge{}"), Addr::Body("charge".into()));
    assert_eq!(addr("charge:3"), Addr::MethodLines("charge".into(), 3, 3));
    assert_eq!(
        addr("Pay::charge:2-4"),
        Addr::MethodLines("Pay::charge".into(), 2, 4)
    );
    assert_eq!(addr("Pay$"), Addr::ClassEnd("Pay".into()));
}

#[test]
fn bad_ranges_and_mismatched_operations_are_errors() {
    for text in ["@@ 5-3 = x", "@@ 0-2 = x", "@@ charge:0 = x", "@@ 1x = y"] {
        assert!(parse_err(text).contains("L1"), "{text}");
    }
    for text in ["@@ 0 = x", "@@ $ -", "@@ Pay$ s/a/b/"] {
        assert!(parse_err(text).contains("L1"), "{text}");
    }
}

#[test]
fn malformed_substitutions_are_errors() {
    assert!(parse_err("@@ 1 s/a/b").contains("L1"));
    assert!(parse_err("@@ 1 s//b/").contains("L1"));
    assert!(parse_err("@@ 1 s/a/b/ x").contains("L1"));
}

#[test]
fn unknown_operations_and_missing_addresses_are_errors() {
    assert!(parse_err("@@ 1 ~ x").contains("L1"));
    assert!(parse_err("@@").contains("L1"));
    assert!(parse_err("@@ 1 = a\n@@ what? = b").contains("L2"));
}

#[test]
fn a_stray_line_is_an_error_but_blank_lines_are_not() {
    assert!(parse_err("hello").contains("L1"));
    assert!(parse_err("@@ 1 -\nstray").contains("L2"));
    assert_eq!(parse_one("\n@@ 1 -\n\n").len(), 1);
}

#[test]
fn no_edits_and_no_file_are_errors() {
    assert!(dsl::parse("", Some("a.php")).is_err());
    assert!(dsl::parse("\n\n", Some("a.php")).is_err());
    assert!(dsl::parse("@@ 1 = x", None).is_err());
}

#[test]
fn file_headers_split_the_edits_and_carry_the_revision() {
    let files = dsl::parse(
        "@@ file a.php@7F3A\n@@ 1 = x\n@@ file src/b.ts\n@@ 2 -\n@@ 3 -",
        None,
    )
    .unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(
        (files[0].path.as_str(), files[0].rev.as_deref()),
        ("a.php", Some("7f3a"))
    );
    assert_eq!(
        (files[1].path.as_str(), files[1].rev.as_deref()),
        ("src/b.ts", None)
    );
    assert_eq!(files[1].edits.len(), 2);
}

#[test]
fn a_header_replaces_the_unused_default_file_and_keeps_its_revision() {
    let files = dsl::parse("@@ file b.php\n@@ 1 -", Some("a.php@abcd")).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(
        (files[0].path.as_str(), files[0].rev.as_deref()),
        ("b.php", None)
    );
    let files = dsl::parse("@@ file a.php\n@@ 1 -", Some("a.php@abcd")).unwrap();
    assert_eq!(files[0].rev.as_deref(), Some("abcd"));
}

#[test]
fn the_same_file_twice_is_an_error() {
    assert!(dsl::parse("@@ file a.php\n@@ 1 -\n@@ file a.php\n@@ 2 -", None).is_err());
}

#[test]
fn revisions_need_four_to_sixty_four_hex_digits() {
    assert_eq!(
        dsl::split_rev("a.php@7f3a"),
        ("a.php".into(), Some("7f3a".into()))
    );
    assert_eq!(dsl::split_rev("a.php@7f3"), ("a.php@7f3".into(), None));
    assert_eq!(dsl::split_rev("a.php@zzzz"), ("a.php@zzzz".into(), None));
    assert_eq!(
        dsl::split_rev("@scope/pkg.ts"),
        ("@scope/pkg.ts".into(), None)
    );
}

// ───────────────────────────── behúzás ─────────────────────────────

#[test]
fn the_indent_unit_is_detected() {
    assert_eq!(indent::unit(&lines("a\n    b\n        c")), "    ");
    assert_eq!(indent::unit(&lines("a\n  b\n    c")), "  ");
    assert_eq!(indent::unit(&lines("a\n\tb\n\t\tc")), "\t");
    assert_eq!(indent::unit(&lines("a\nb")), "    ");
}

#[test]
fn reindent_keeps_relative_indentation_and_empty_lines() {
    let content = lines("    if (x) {\n        y();\n\n    }");
    assert_eq!(
        indent::reindent(&content, "\t"),
        lines("\tif (x) {\n\t    y();\n\n\t}")
    );
    assert_eq!(
        indent::reindent(&lines("a\n  b"), "  "),
        lines("  a\n    b")
    );
}

#[test]
fn block_openers_are_recognised() {
    assert!(indent::opens_block("if (x) {"));
    assert!(indent::opens_block("def f(a):"));
    assert!(indent::opens_block("foo(  // comment"));
    assert!(!indent::opens_block("x = 1;"));
    assert!(!indent::opens_block("}"));
}

// ───────────────────────────── őrök ─────────────────────────────

#[test]
fn overlap_rules() {
    assert!(overlaps((2, 5), (4, 6)));
    assert!(overlaps((2, 5), (3, 3)));
    assert!(!overlaps((2, 5), (5, 5)));
    assert!(!overlaps((2, 5), (2, 2)));
    assert!(!overlaps((2, 5), (5, 8)));
    assert!(!overlaps((3, 3), (3, 3)));
}

#[test]
fn the_revision_is_four_hex_digits_of_the_content() {
    let rev = guard::revision("abc");
    assert_eq!(rev.len(), 4);
    assert!(rev.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(rev, guard::revision("abd"));
}

// ───────────────────────────── sor-címek ─────────────────────────────

#[test]
fn a_line_replace_takes_the_line_indentation() {
    let f = Fixture::pay();
    let out = f.run("app/Pay.php", "@@ 16 = $amount = $order->total * 2;");
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 16), "        $amount = $order->total * 2;");
    assert_eq!(text.lines().count(), PAY.lines().count());
    assert!(
        out.iter()
            .any(|l| l.contains("16|        $amount = $order->total * 2;")),
        "{out:?}"
    );
}

#[test]
fn a_substitution_changes_only_the_matched_text() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 17 s/'EUR'/$this->currency/");
    let text = f.get("app/Pay.php");
    assert_eq!(
        line_of(&text, 17),
        "        $this->gateway->send($amount, $this->currency);"
    );
    assert_eq!(line_of(&text, 9), "    private string $currency = 'EUR';");
}

#[test]
fn a_missing_substitution_text_fails_and_shows_the_line() {
    let f = Fixture::pay();
    let e = f.fail("app/Pay.php", "@@ 16 s/'USD'/x/");
    assert_eq!(e.kind(), Kind::Changed);
    assert!(
        e.to_string()
            .contains("16|        $amount = $order->total;"),
        "{e}"
    );
    assert_eq!(f.get("app/Pay.php"), PAY);
}

#[test]
fn an_ambiguous_substitution_needs_g() {
    let f = Fixture::pay();
    let e = f.fail("app/Pay.php", "@@ 9-17 s/'EUR'/'USD'/");
    assert_eq!(e.kind(), Kind::Changed);
    assert_eq!(f.get("app/Pay.php"), PAY);
    f.run("app/Pay.php", "@@ 9-17 s/'EUR'/'USD'/g");
    let text = f.get("app/Pay.php");
    assert_eq!(text.matches("'USD'").count(), 2);
    assert!(!text.contains("'EUR'"));
}

#[test]
fn several_substitutions_on_one_line_apply_in_order() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 17 s/send/charge/ s/'EUR'/'HUF'/");
    assert_eq!(
        line_of(&f.get("app/Pay.php"), 17),
        "        $this->gateway->charge($amount, 'HUF');"
    );
}

#[test]
fn insert_after_a_line_keeps_its_indentation() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 16 > $amount += 1;");
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 17), "        $amount += 1;");
    assert_eq!(
        line_of(&text, 18),
        "        $this->gateway->send($amount, 'EUR');"
    );
}

#[test]
fn insert_after_a_block_opener_goes_one_level_deeper() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 15 > $this->log('charge');");
    assert_eq!(
        line_of(&f.get("app/Pay.php"), 16),
        "        $this->log('charge');"
    );
}

#[test]
fn insert_before_a_line_takes_that_line_indentation() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 14 < #[Logged]");
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 14), "    #[Logged]");
    assert_eq!(
        line_of(&text, 15),
        "    public function charge(Order $order): void"
    );
}

#[test]
fn multi_line_content_keeps_its_relative_indentation() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ 16 >\nif ($amount <= 0) {\n    return;\n}",
    );
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 17), "        if ($amount <= 0) {");
    assert_eq!(line_of(&text, 18), "            return;");
    assert_eq!(line_of(&text, 19), "        }");
}

#[test]
fn a_line_range_delete_removes_exactly_those_lines() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 9-10 -");
    let text = f.get("app/Pay.php");
    assert_eq!(text.lines().count(), PAY.lines().count() - 2);
    assert_eq!(line_of(&text, 9), "    /**");
}

#[test]
fn an_empty_replace_deletes() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 9 =");
    assert!(!f.get("app/Pay.php").contains("private string $currency"));
}

#[test]
fn all_line_numbers_refer_to_the_file_as_read() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ 5 > use App\\Money;\n@@ 9-10 -\n@@ 16 >\n$a = 1;\n$b = 2;\n@@ 22 s/->id/->uuid/",
    );
    let text = f.get("app/Pay.php");
    assert!(text.contains("use App\\Models\\Order;\nuse App\\Money;\n"));
    assert!(!text.contains("private string"));
    assert!(text.contains("        $amount = $order->total;\n        $a = 1;\n        $b = 2;\n"));
    assert!(text.contains("refund($order->uuid);"));
}

#[test]
fn inserts_at_the_same_point_keep_the_input_order() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ 16 > $first = 1;\n@@ 16 > $second = 2;\n@@ 17 < $third = 3;",
    );
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 17), "        $first = 1;");
    assert_eq!(line_of(&text, 18), "        $second = 2;");
    assert_eq!(line_of(&text, 19), "        $third = 3;");
}

#[test]
fn an_insert_next_to_a_replaced_range_is_allowed() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 16 = $amount = 0;\n@@ 16 > $amount++;");
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 16), "        $amount = 0;");
    assert_eq!(line_of(&text, 17), "        $amount++;");
}

#[test]
fn overlapping_edits_are_rejected_and_nothing_is_written() {
    let f = Fixture::pay();
    let e = f.fail("app/Pay.php", "@@ 16-17 = x\n@@ 17 s/send/y/");
    assert!(
        e.to_string().contains("L1") && e.to_string().contains("L2"),
        "{e}"
    );
    assert_eq!(f.get("app/Pay.php"), PAY);
}

#[test]
fn an_insert_inside_a_replaced_range_is_rejected() {
    let f = Fixture::pay();
    f.fail("app/Pay.php", "@@ 15-18 -\n@@ 16 > x");
    assert_eq!(f.get("app/Pay.php"), PAY);
}

#[test]
fn a_line_past_the_end_is_an_error() {
    let f = Fixture::pay();
    let e = f.fail("app/Pay.php", "@@ 99 = x");
    assert_eq!(e.kind(), Kind::NotFound);
    assert!(e.to_string().contains("99"));
    // a záró újsor utáni üres elem nem sor
    f.fail("app/Pay.php", "@@ 25 = x");
    f.run("app/Pay.php", "@@ 24 = }");
}

// ───────────────────────────── fájl eleje / vége ─────────────────────────────

#[test]
fn start_and_end_inserts_keep_the_final_newline() {
    let f = Fixture::new(&[("notes.txt", "b\nc\n")]);
    f.run("notes.txt", "@@ 0 > a\n@@ $ > d");
    assert_eq!(f.get("notes.txt"), "a\nb\nc\nd\n");
}

#[test]
fn a_file_without_a_final_newline_stays_so() {
    let f = Fixture::new(&[("notes.txt", "a\nb")]);
    f.run("notes.txt", "@@ $ > c\n@@ 1 = A");
    assert_eq!(f.get("notes.txt"), "A\nb\nc");
}

#[test]
fn an_empty_file_can_be_filled() {
    let f = Fixture::new(&[("notes.txt", "")]);
    f.run("notes.txt", "@@ 0 >\nfirst\nsecond");
    assert_eq!(f.get("notes.txt"), "first\nsecond\n");
}

#[test]
fn crlf_line_endings_are_kept() {
    let f = Fixture::new(&[("w.txt", "a\r\nb\r\nc\r\n")]);
    f.run("w.txt", "@@ 2 = B\n@@ 3 > d");
    assert_eq!(f.get("w.txt"), "a\r\nB\r\nc\r\nd\r\n");
}

#[test]
fn a_byte_order_mark_is_kept() {
    let f = Fixture::new(&[("b.txt", "\u{feff}a\nb\n")]);
    f.run("b.txt", "@@ 1 = A");
    assert_eq!(f.get("b.txt"), "\u{feff}A\nb\n");
}

#[test]
fn tab_indented_files_get_tabs() {
    let f = Fixture::new(&[("t.conf", "a {\n\tb\n}\n")]);
    f.run("t.conf", "@@ 1 > x\n@@ 2 > y");
    assert_eq!(f.get("t.conf"), "a {\n\tx\n\tb\n\ty\n}\n");
}

// ───────────────────────────── metódus-címek ─────────────────────────────

#[test]
fn a_method_is_replaced_whole_with_its_indentation() {
    let f = Fixture::pay();
    let out = f.run(
        "app/Pay.php",
        "@@ refund =\npublic function refund(Order $order): void\n{\n    $this->gateway->refund($order->id, 'full');\n}",
    );
    let text = f.get("app/Pay.php");
    assert_eq!(
        line_of(&text, 20),
        "    public function refund(Order $order): void"
    );
    assert_eq!(
        line_of(&text, 22),
        "        $this->gateway->refund($order->id, 'full');"
    );
    assert_eq!(line_of(&text, 23), "    }");
    assert!(out.iter().any(|l| l.contains("Pay::refund()")), "{out:?}");
}

#[test]
fn a_method_body_is_replaced_inside_the_braces() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ charge{} =\n$this->gateway->send($order->total, $this->currency);",
    );
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 15), "    {");
    assert_eq!(
        line_of(&text, 16),
        "        $this->gateway->send($order->total, $this->currency);"
    );
    assert_eq!(line_of(&text, 17), "    }");
}

#[test]
fn a_method_body_can_take_an_insert_at_its_start_or_end() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ charge{} < $this->guard();\n@@ refund{} > $this->log();",
    );
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 16), "        $this->guard();");
    assert_eq!(line_of(&text, 24), "        $this->log();");
    assert_eq!(line_of(&text, 25), "    }");
}

#[test]
fn method_relative_lines_count_from_the_signature() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ charge:3 s/total/subtotal/\n@@ Pay::refund:3 s/id/uuid/",
    );
    let text = f.get("app/Pay.php");
    assert_eq!(line_of(&text, 16), "        $amount = $order->subtotal;");
    assert_eq!(
        line_of(&text, 22),
        "        $this->gateway->refund($order->uuid);"
    );
}

#[test]
fn method_relative_lines_past_the_method_are_an_error() {
    let f = Fixture::pay();
    let e = f.fail("app/Pay.php", "@@ refund:9 = x");
    assert_eq!(e.kind(), Kind::NotFound);
}

#[test]
fn deleting_a_method_takes_its_docblock_and_one_blank_line() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ charge -");
    let text = f.get("app/Pay.php");
    assert!(!text.contains("Charge it") && !text.contains("function charge"));
    assert!(
        text.contains("    private string $currency = 'EUR';\n\n    public function refund"),
        "{text}"
    );
}

#[test]
fn deleting_the_last_method_leaves_no_blank_line_before_the_brace() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ refund -");
    let text = f.get("app/Pay.php");
    assert!(
        text.ends_with("        $this->gateway->send($amount, 'EUR');\n    }\n}\n"),
        "{text}"
    );
}

#[test]
fn a_new_method_goes_after_another_with_a_blank_line() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ charge >\npublic function void(): void\n{\n}",
    );
    let text = f.get("app/Pay.php");
    assert!(
        text.contains(
            "    }\n\n    public function void(): void\n    {\n    }\n\n    public function refund"
        ),
        "{text}"
    );
}

#[test]
fn a_new_method_before_another_goes_above_its_docblock() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ charge <\npublic function first(): void {}",
    );
    let text = f.get("app/Pay.php");
    assert!(
        text.contains("    public function first(): void {}\n\n    /**\n     * Charge it."),
        "{text}"
    );
}

#[test]
fn a_member_goes_to_the_end_of_the_class() {
    let f = Fixture::pay();
    f.run(
        "app/Pay.php",
        "@@ Pay$ >\npublic function last(): void\n{\n}",
    );
    let text = f.get("app/Pay.php");
    assert!(
        text.ends_with("    }\n\n    public function last(): void\n    {\n    }\n}\n"),
        "{text}"
    );
}

#[test]
fn an_unknown_method_suggests_close_names() {
    let f = Fixture::pay();
    let e = f.fail("app/Pay.php", "@@ charg{} = x");
    assert_eq!(e.kind(), Kind::NotFound);
    assert!(e.to_string().contains("Pay::charge"), "{e}");
    let e = f.fail("app/Pay.php", "@@ Other::charge = x");
    assert_eq!(e.kind(), Kind::NotFound);
}

/// Rögzített hívó-lista (a projekt hívó-indexe helyett) és a kérdezett metódusok naplója.
struct StubCallers {
    rows: Vec<String>,
    asked: std::cell::RefCell<Vec<String>>,
}

impl super::CallerLookup for StubCallers {
    fn callers(&self, rel: &str, container: Option<&str>, name: &str) -> Vec<String> {
        self.asked
            .borrow_mut()
            .push(format!("{rel} {} {name}", container.unwrap_or("-")));
        self.rows.clone()
    }
}

#[test]
fn a_signature_change_lists_the_callers() {
    let f = Fixture::pay();
    let stub = StubCallers {
        rows: (1..=7).map(|i| format!("app/C{i}.php:{i}")).collect(),
        asked: Default::default(),
    };
    let out = Modifier::new(f.env())
        .with_callers(&stub)
        .run(&f.request(
            Some("app/Pay.php"),
            "@@ 14 s/Order $order/Order $order, string $currency/",
        ))
        .unwrap();
    let line = out
        .iter()
        .find(|l| l.contains("Pay::charge()") && l.contains("C1.php:1"))
        .unwrap_or_else(|| panic!("{out:?}"));
    assert!(line.contains("7"), "{line}");
    assert!(line.contains("app/C5.php:5 · +2"), "{line}");
    assert!(!line.contains("C6.php"), "{line}");
    assert_eq!(stub.asked.borrow().len(), 1);
    assert!(
        stub.asked.borrow()[0].ends_with(" charge"),
        "{:?}",
        stub.asked.borrow()
    );
}

#[test]
fn a_body_edit_does_not_look_for_callers() {
    let f = Fixture::pay();
    let stub = StubCallers {
        rows: vec!["app/C.php:1".to_owned()],
        asked: Default::default(),
    };
    let out = Modifier::new(f.env())
        .with_callers(&stub)
        .run(&f.request(Some("app/Pay.php"), "@@ charge{} = return;"))
        .unwrap();
    assert!(stub.asked.borrow().is_empty(), "{out:?}");
    assert!(!out.iter().any(|l| l.contains("C.php")), "{out:?}");
}

#[test]
fn an_ambiguous_method_name_lists_the_classes() {
    let src = "<?php\nclass A\n{\n    public function run(): void\n    {\n    }\n}\n\nclass B\n{\n    public function run(): void\n    {\n    }\n}\n";
    let f = Fixture::new(&[("x.php", src)]);
    let e = f.fail("x.php", "@@ run{} = x();");
    assert!(
        e.to_string().contains("A::run") && e.to_string().contains("B::run"),
        "{e}"
    );
    f.run("x.php", "@@ B::run{} = x();");
    assert_eq!(line_of(&f.get("x.php"), 13), "        x();");
    assert_eq!(line_of(&f.get("x.php"), 5), "    {");
}

#[test]
fn a_file_without_methods_rejects_method_addresses() {
    let f = Fixture::new(&[("n.txt", "a\n")]);
    let e = f.fail("n.txt", "@@ charge = x");
    assert_eq!(e.kind(), Kind::NotFound);
}

#[test]
fn python_bodies_are_the_indented_block() {
    let src = "class Cart:\n    def total(self):\n        s = 0\n        return s\n\n    def empty(self):\n        return True\n";
    let f = Fixture::new(&[("cart.py", src)]);
    f.run("cart.py", "@@ total{} =\nreturn sum(self.items)");
    assert_eq!(
        f.get("cart.py"),
        "class Cart:\n    def total(self):\n        return sum(self.items)\n\n    def empty(self):\n        return True\n"
    );
}

#[test]
fn typescript_methods_are_addressable() {
    let src = "export class Cart {\n  total(): number {\n    return 0;\n  }\n}\n";
    let f = Fixture::new(&[("cart.ts", src)]);
    f.run("cart.ts", "@@ total{} =\nreturn this.items.length;");
    assert_eq!(
        f.get("cart.ts"),
        "export class Cart {\n  total(): number {\n    return this.items.length;\n  }\n}\n"
    );
}

// ───────────────────────────── őrök a folyamatban ─────────────────────────────

/// A szintaxis-őr minden nyelven, amelynek az elemzője hibát jelez: a hibás szerkesztés nem íródik, a `--force` igen,
/// a helyes szerkesztés pedig átmegy.
#[test]
fn the_syntax_guard_works_in_every_language() {
    let cases: [(&str, &str, &str, &str); 6] = [
        (
            "cart.ts",
            "export class Cart {\n  total(): number {\n    return 0;\n  }\n}\n",
            "@@ 3 = return (;",
            "@@ 3 = return 1;",
        ),
        (
            "cart.py",
            "class Cart:\n    def total(self):\n        return 0\n",
            "@@ 3 = return (",
            "@@ 3 = return 1",
        ),
        (
            "cart.rs",
            "pub struct Cart;\n\nimpl Cart {\n    pub fn total(&self) -> u32 {\n        0\n    }\n}\n",
            "@@ 5 = 0 +",
            "@@ 5 = 1",
        ),
        (
            "cart.go",
            "package cart\n\nfunc Total() int {\n\treturn 0\n}\n",
            "@@ 4 = return (",
            "@@ 4 = return 1",
        ),
        (
            "config.json",
            "{\n  \"a\": 1,\n  \"b\": 2\n}\n",
            "@@ 2 = \"a\": 1,,",
            "@@ 2 = \"a\": 3,",
        ),
        (
            "app.js",
            "export function total() {\n  return 0;\n}\n",
            "@@ 2 = return 0 +;",
            "@@ 2 = return 1;",
        ),
    ];
    for (file, source, broken, fine) in cases {
        let f = Fixture::new(&[(file, source)]);
        let e = f.fail(file, broken);
        assert_eq!(e.kind(), Kind::Syntax, "{file}: {e}");
        assert_eq!(f.get(file), source, "{file}: nothing may be written");
        let forced = ModifyRequest {
            force: true,
            ..f.request(Some(file), broken)
        };
        f.run_request(&forced)
            .unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_ne!(f.get(file), source, "{file}: --force writes");
        let g = Fixture::new(&[(file, source)]);
        let out = g.run(file, fine);
        assert!(out[0].contains("syntax ok"), "{file}: {out:?}");
    }
}

#[test]
fn a_matching_revision_writes_and_a_stale_one_does_not() {
    let f = Fixture::pay();
    let rev = guard::revision(PAY);
    f.run(&format!("app/Pay.php@{rev}"), "@@ 16 s/total/sum/");
    assert!(f.get("app/Pay.php").contains("->sum;"));
    let changed = f.get("app/Pay.php");
    let e = f.fail(&format!("app/Pay.php@{rev}"), "@@ 17 s/send/post/");
    assert_eq!(e.kind(), Kind::Changed);
    assert!(e.to_string().contains(&guard::revision(&changed)), "{e}");
    assert_eq!(f.get("app/Pay.php"), changed);
}

#[test]
fn the_report_header_carries_the_new_revision() {
    let f = Fixture::pay();
    let out = f.run("app/Pay.php", "@@ 16 s/total/sum/");
    let rev = guard::revision(&f.get("app/Pay.php"));
    assert!(out[0].contains(&format!("app/Pay.php@{rev}")), "{out:?}");
    // a következő szerkesztés erre a verzióra hivatkozhat
    f.run(&format!("app/Pay.php@{rev}"), "@@ 17 s/send/post/");
}

#[test]
fn a_new_syntax_error_is_refused_unless_forced() {
    let f = Fixture::pay();
    let e = f.fail("app/Pay.php", "@@ 17 = $this->gateway->send($amount");
    assert_eq!(e.kind(), Kind::Syntax);
    assert_eq!(f.get("app/Pay.php"), PAY);
    let request = ModifyRequest {
        force: true,
        ..f.request(Some("app/Pay.php"), "@@ 17 = $this->gateway->send($amount")
    };
    f.run_request(&request).unwrap();
    assert!(f.get("app/Pay.php").contains("send($amount\n"));
}

#[test]
fn an_existing_syntax_error_does_not_block_other_edits() {
    let broken = PAY.replace("$amount = $order->total;", "$amount = $order->total");
    let f = Fixture::new(&[("app/Pay.php", &broken)]);
    f.run("app/Pay.php", "@@ 22 s/->id/->uuid/");
    assert!(f.get("app/Pay.php").contains("->uuid"));
}

#[test]
fn a_missing_file_is_not_found_and_a_path_outside_is_refused() {
    let f = Fixture::pay();
    assert_eq!(f.fail("app/None.php", "@@ 1 = x").kind(), Kind::NotFound);
    f.fail("../etc/passwd", "@@ 1 = x");
}

#[test]
fn an_unchanged_result_writes_nothing() {
    let f = Fixture::pay();
    let out = f.run("app/Pay.php", "@@ 16 s/total/total/");
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(!f.fs.has_backup_of("app/Pay.php"));
}

// ───────────────────────────── próba, diff, undo ─────────────────────────────

#[test]
fn dry_run_shows_but_does_not_write() {
    let f = Fixture::pay();
    let request = ModifyRequest {
        dry: true,
        ..f.request(Some("app/Pay.php"), "@@ 16 = $amount = 1;")
    };
    let out = f.run_request(&request).unwrap();
    assert_eq!(f.get("app/Pay.php"), PAY);
    assert!(
        out.iter().any(|l| l.contains("16|        $amount = 1;")),
        "{out:?}"
    );
    assert!(!f.fs.has_backup_of("app/Pay.php"));
}

#[test]
fn diff_shows_old_and_new_lines() {
    let f = Fixture::pay();
    let request = ModifyRequest {
        dry: true,
        diff: true,
        ..f.request(Some("app/Pay.php"), "@@ 16 = $amount = 1;\n@@ 22 -")
    };
    let out = f.run_request(&request).unwrap();
    assert!(
        out.contains(&"-16|        $amount = $order->total;".to_owned()),
        "{out:?}"
    );
    assert!(
        out.contains(&"+16|        $amount = 1;".to_owned()),
        "{out:?}"
    );
    assert!(
        out.contains(&"-22|        $this->gateway->refund($order->id);".to_owned()),
        "{out:?}"
    );
    assert_eq!(f.get("app/Pay.php"), PAY);
}

#[test]
fn undo_restores_the_file() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 16 = x();\n@@ refund -");
    assert_ne!(f.get("app/Pay.php"), PAY);
    f.undo();
    assert_eq!(f.get("app/Pay.php"), PAY);
}

#[test]
fn each_call_is_one_undo_step() {
    let f = Fixture::pay();
    f.run("app/Pay.php", "@@ 16 s/total/a/");
    let after_first = f.get("app/Pay.php");
    f.run("app/Pay.php", "@@ 17 s/send/b/");
    f.undo();
    assert_eq!(f.get("app/Pay.php"), after_first);
    f.undo();
    assert_eq!(f.get("app/Pay.php"), PAY);
}

// ───────────────────────────── több fájl ─────────────────────────────

#[test]
fn several_files_are_written_together_and_undone_together() {
    let f = Fixture::new(&[("app/Pay.php", PAY), ("notes.txt", "a\nb\n")]);
    let request = f.request(
        None,
        "@@ file app/Pay.php\n@@ 16 s/total/sum/\n@@ file notes.txt\n@@ 2 = B",
    );
    let out = f.run_request(&request).unwrap();
    assert!(f.get("app/Pay.php").contains("->sum;"));
    assert_eq!(f.get("notes.txt"), "a\nB\n");
    assert!(
        out.iter().filter(|l| l.contains('@')).count() >= 2,
        "{out:?}"
    );
    f.undo();
    assert_eq!(f.get("app/Pay.php"), PAY);
    assert_eq!(f.get("notes.txt"), "a\nb\n");
}

#[test]
fn an_error_in_any_file_writes_none_of_them() {
    let f = Fixture::new(&[("app/Pay.php", PAY), ("notes.txt", "a\nb\n")]);
    let request = f.request(
        None,
        "@@ file notes.txt\n@@ 2 = B\n@@ file app/Pay.php\n@@ 99 = x",
    );
    let e = f.run_request(&request).unwrap_err();
    assert!(e.to_string().starts_with("app/Pay.php"), "{e}");
    assert_eq!(f.get("notes.txt"), "a\nb\n");
    assert_eq!(f.get("app/Pay.php"), PAY);
}

#[test]
fn the_command_line_file_and_headers_mix() {
    let f = Fixture::new(&[("a.txt", "1\n"), ("b.txt", "2\n")]);
    f.run("a.txt", "@@ 1 = one\n@@ file b.txt\n@@ 1 = two");
    assert_eq!(f.get("a.txt"), "one\n");
    assert_eq!(f.get("b.txt"), "two\n");
}

// ───────────────────────────── fájl létrehozása ─────────────────────────────

#[test]
fn a_start_insert_creates_a_missing_file_and_undo_deletes_it() {
    let f = Fixture::new(&[("notes.txt", "a\n")]);
    let out = f.run("src/deep/x.rs", "@@ 0 >\npub fn a() {}\n");
    assert_eq!(f.get("src/deep/x.rs"), "pub fn a() {}\n");
    assert!(
        out[0].starts_with("created src/deep/x.rs@")
            && out[0].contains("1 lines")
            && out[0].contains("syntax ok"),
        "{out:?}"
    );
    f.undo();
    assert!(f.fs.get("src/deep/x.rs").is_none());
    assert_eq!(f.get("notes.txt"), "a\n");
}

#[test]
fn several_files_can_mix_a_create_and_an_edit() {
    let f = Fixture::new(&[("notes.txt", "a\nb\n")]);
    let request = f.request(
        None,
        "@@ file Cargo.toml\n@@ $ >\n[package]\nname = \"x\"\n@@ file notes.txt\n@@ 2 = B",
    );
    f.run_request(&request).unwrap();
    assert_eq!(f.get("Cargo.toml"), "[package]\nname = \"x\"\n");
    assert_eq!(f.get("notes.txt"), "a\nB\n");
    f.undo();
    assert!(f.fs.get("Cargo.toml").is_none());
    assert_eq!(f.get("notes.txt"), "a\nb\n");
}

#[test]
fn only_start_and_end_inserts_may_create_a_file() {
    let f = Fixture::new(&[("notes.txt", "a\n")]);
    for edits in ["@@ 1 = x", "@@ 1 s/a/b/", "@@ 1 > x", "@@ 0 > ok\n@@ 1 = x"] {
        let e = f.fail("new.txt", edits);
        assert_eq!(e.kind(), Kind::NotFound, "{edits}");
        assert!(e.to_string().contains("@@ 0 >"), "{e}");
        assert!(f.fs.get("new.txt").is_none(), "{edits}");
    }
}

#[test]
fn a_created_file_with_a_syntax_error_is_refused_unless_forced() {
    let f = Fixture::new(&[("notes.txt", "a\n")]);
    let e = f.fail("src/x.rs", "@@ 0 > pub fn (");
    assert_eq!(e.kind(), Kind::Syntax);
    assert!(f.fs.get("src/x.rs").is_none());
    let forced = ModifyRequest {
        force: true,
        ..f.request(Some("src/x.rs"), "@@ 0 > pub fn (")
    };
    f.run_request(&forced).unwrap();
    assert!(f.fs.get("src/x.rs").is_some());
}

// ───────────────────────────── tulajdonság-teszt ─────────────────────────────

/// Egyszerű, determinisztikus álvéletlen (LCG) — külső függőség nélkül.
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// A referencia-modell: a szerkesztések alulról felfelé, egyesével alkalmazva (beszúrás: a sor után).
fn reference(old: &[String], edits: &[(usize, usize, u8, Vec<String>)]) -> Vec<String> {
    let mut lines = old.to_vec();
    let mut sorted = edits.to_vec();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (start, end, kind, content) in sorted {
        match kind {
            0 => {
                lines.splice(start - 1..end, content);
            }
            1 => {
                lines.drain(start - 1..end);
            }
            _ => {
                lines.splice(end..end, content);
            }
        }
    }
    lines
}

#[test]
fn random_edits_match_the_reference_and_undo_restores_the_original() {
    let mut rng = Rng(42);
    for round in 0..120 {
        let count = 5 + rng.next(40);
        let original: Vec<String> = (0..count)
            .map(|i| format!("line {i} {}", rng.next(1000)))
            .collect();
        let text = format!("{}\n", original.join("\n"));
        let f = Fixture::new(&[("r.txt", &text)]);
        // nem átfedő tartományok: a sorokat szakaszokra bontjuk, mindegyikre legfeljebb egy szerkesztés
        let mut edits = Vec::new();
        let mut at = 1;
        while at <= count {
            let len = 1 + rng.next(3);
            let end = (at + len - 1).min(count);
            if rng.next(3) > 0 {
                let kind = rng.next(3) as u8;
                let content: Vec<String> = (0..1 + rng.next(3))
                    .map(|i| format!("new {round} {at} {i}"))
                    .collect();
                edits.push((at, end, kind, if kind == 1 { Vec::new() } else { content }));
            }
            at = end + 1;
        }
        if edits.is_empty() {
            continue;
        }
        let mut script = String::new();
        for (start, end, kind, content) in &edits {
            let op = match kind {
                0 => "=",
                1 => "-",
                _ => ">",
            };
            let addr = if kind == &2 {
                end.to_string()
            } else if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            };
            script.push_str(&format!("@@ {addr} {op}\n"));
            for line in content {
                script.push_str(line);
                script.push('\n');
            }
        }
        f.run("r.txt", &script);
        let result = reference(&original, &edits);
        let expected = if result.is_empty() {
            String::new()
        } else {
            format!("{}\n", result.join("\n"))
        };
        assert_eq!(f.get("r.txt"), expected, "round {round}\n{script}");
        f.undo();
        assert_eq!(f.get("r.txt"), text, "round {round} undo");
    }
}

/// A próba fejléce a mostani (változatlan) fájl verzióját adja: azt visszaadva a következő hívás ír.
#[test]
fn a_dry_run_reports_the_current_version_that_can_be_passed_back() {
    let f = Fixture::pay();
    let request = ModifyRequest {
        dry: true,
        ..f.request(Some("app/Pay.php"), "@@ 16 s/total/sum/")
    };
    let out = f.run_request(&request).unwrap();
    let rev = guard::revision(PAY);
    assert!(out[0].contains(&format!("app/Pay.php@{rev}")), "{out:?}");
    f.run(&format!("app/Pay.php@{rev}"), "@@ 16 s/total/sum/");
    assert!(f.get("app/Pay.php").contains("->sum;"));
}

// ───────────────────────────── automatikus import ─────────────────────────────

const COMPOSER: &str = r#"{"autoload":{"psr-4":{"App\\":"app/"}}}"#;
const MONEY: &str = "<?php\n\nnamespace App\\Support;\n\nclass Money\n{\n}\n";
const GATEWAY: &str = "<?php\n\nnamespace App;\n\nclass Gateway\n{\n}\n";

fn shop() -> Fixture {
    Fixture::new(&[
        ("composer.json", COMPOSER),
        ("app/Pay.php", PAY),
        ("app/Support/Money.php", MONEY),
        ("app/Gateway.php", GATEWAY),
    ])
}

#[test]
fn referenced_class_names_are_found_in_the_usual_places() {
    let names = super::imports::referenced(&lines(
        "$m = new Money(1);\nMoney::round($x);\nfunction f(Order $o, ?Currency $c, Tax ...$t): Receipt {}\n\
         if ($e instanceof Problem) {}\n} catch (Failure $e) {\nprivate readonly Clock $clock;\n\
         \\Fully\\Qualified::x(); self::y(); static::z(); $obj::w(); // Comment::x()\n$a->b::c;",
    ));
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "Clock", "Currency", "Failure", "Money", "Order", "Problem", "Receipt", "Tax"
        ]
    );
}

#[test]
fn a_project_class_used_in_new_code_is_imported() {
    let f = shop();
    let out = f.run("app/Pay.php", "@@ charge{} < Money::round($order->total);");
    let text = f.get("app/Pay.php");
    assert!(
        text.contains("use App\\Models\\Order;\nuse App\\Support\\Money;\n"),
        "{text}"
    );
    assert!(
        out[0].contains("+1 import") && out[0].contains("(Money)"),
        "{out:?}"
    );
    // a jelentés sorszáma az import-sorral eltolódott: a beszúrt sor a 17. (16 + 1)
    assert!(
        out.iter().any(|l| l.contains("17|        Money::round")),
        "{out:?}"
    );
    assert_eq!(line_of(&text, 17), "        Money::round($order->total);");
}

#[test]
fn same_namespace_and_already_imported_classes_get_no_import() {
    let f = shop();
    let out = f.run(
        "app/Pay.php",
        "@@ charge{} < $g = new Gateway();\n@@ refund{} < $o = new Order();",
    );
    let text = f.get("app/Pay.php");
    assert!(!text.contains("use App\\Gateway;"), "{text}");
    assert_eq!(text.matches("use App\\Models\\Order;").count(), 1, "{text}");
    assert!(!out[0].contains("import"), "{out:?}");
}

#[test]
fn a_global_class_gets_a_plain_use_line() {
    let f = shop();
    f.run(
        "app/Pay.php",
        "@@ refund{} < throw new RuntimeException('no');",
    );
    assert!(f.get("app/Pay.php").contains("use RuntimeException;\n"));
}

#[test]
fn an_ambiguous_name_is_reported_not_guessed() {
    let f = Fixture::new(&[
        ("composer.json", COMPOSER),
        ("app/Pay.php", PAY),
        (
            "app/Http/Result.php",
            "<?php\n\nnamespace App\\Http;\n\nclass Result\n{\n}\n",
        ),
        (
            "app/Api/Result.php",
            "<?php\n\nnamespace App\\Api;\n\nclass Result\n{\n}\n",
        ),
    ]);
    let out = f.run("app/Pay.php", "@@ refund{} < return new Result();");
    assert!(!f.get("app/Pay.php").contains("use App\\Http\\Result;"));
    assert!(!f.get("app/Pay.php").contains("use App\\Api\\Result;"));
    assert!(
        out.iter()
            .any(|l| l.contains("App\\Api\\Result") && l.contains("App\\Http\\Result")),
        "{out:?}"
    );
}

#[test]
fn imports_can_be_turned_off_and_other_files_are_untouched() {
    let f = shop();
    let request = ModifyRequest {
        no_imports: true,
        ..f.request(Some("app/Pay.php"), "@@ charge{} < Money::round(1);")
    };
    f.run_request(&request).unwrap();
    assert!(!f.get("app/Pay.php").contains("use App\\Support\\Money;"));
    // nem PHP fájl: nincs import
    let g = Fixture::new(&[
        ("composer.json", COMPOSER),
        ("app/Support/Money.php", MONEY),
        ("notes.txt", "a\n"),
    ]);
    g.run("notes.txt", "@@ 1 = new Money()");
    assert_eq!(g.get("notes.txt"), "new Money()\n");
}

#[test]
fn a_substitution_on_a_long_body_shows_only_the_changed_lines() {
    let src = "<?php\n\nclass A\n{\n    public function f(): void\n    {\n        $a = 1;\n        $b = $a;\n        $c = 2;\n        $d = 3;\n        $e = $a;\n    }\n}\n";
    let fx = Fixture::new(&[("app/A.php", src)]);
    let out = fx.run("app/A.php", "@@ f{} s/$a/$x/g");
    assert!(!out[0].contains("1 edits"), "{out:?}");
    let shown: Vec<&str> = out
        .iter()
        .filter(|l| l.starts_with("  "))
        .map(String::as_str)
        .collect();
    assert_eq!(
        shown,
        vec![
            "  7|        $x = 1;",
            "  8|        $b = $x;",
            "  11|        $e = $x;"
        ],
        "{out:?}"
    );
}

// ───────────────────── a valós korpusz hibái (A–G) ─────────────────────

const PKG: (&str, &str) = ("package.json", "{\"dependencies\":{\"vue\":\"^3\"}}");

/// A: a lezárásbeli / objektum-literál tag kötőjeles modulnévvel, `Obj.tag` és puszta névvel is címezhető.
#[test]
fn object_literal_member_resolves_by_bare_name_and_kebab_module() {
    let src = "export const authService = {\n  destroy: () => {\n    a()\n    b()\n  },\n}\n";
    for addr in [
        "destroy",
        "authService.destroy",
        "my-svc::authService.destroy",
    ] {
        let fx = Fixture::new(&[PKG, ("resources/js/my-svc.ts", src)]);
        fx.run("resources/js/my-svc.ts", &format!("@@ {addr}{{}} < x()"));
        assert!(
            fx.get("resources/js/my-svc.ts")
                .contains("{\n    x()\n    a()"),
            "{addr}"
        );
    }
}

/// B: névtelen osztály (`return new class extends Migration`) metódusai névvel címezhetők.
#[test]
fn anonymous_class_methods_are_addressable() {
    let src = "<?php\nreturn new class extends Migration\n{\n    public function up(): void\n    {\n        a();\n    }\n\n    public function down(): void\n    {\n        b();\n    }\n};\n";
    let fx = Fixture::new(&[("app/M.php", src)]);
    fx.run("app/M.php", "@@ down -");
    let out = fx.get("app/M.php");
    assert!(
        !out.contains("down") && out.contains("function up"),
        "{out}"
    );
}

/// C: osztály-szintű attribútum után a `Class$` beszúrás a tag behúzásával ír.
#[test]
fn class_end_after_attribute_keeps_member_indent() {
    let src = "<?php\n#[Attribute(Attribute::TARGET_CLASS)]\nfinal class Audited\n{\n    public function a() {}\n}\n";
    let fx = Fixture::new(&[("app/E.php", src)]);
    fx.run(
        "app/E.php",
        "@@ Audited$ > public function total(): int { return 1; }",
    );
    assert!(
        fx.get("app/E.php")
            .contains("\n    public function total(): int { return 1; }\n")
    );
}

/// D: üres sor után a környező blokk behúzásával kerül be az új sor.
#[test]
fn insert_after_blank_line_uses_block_indent() {
    let src = "<?php\nclass B\n{\n    public function a(): int\n    {\n        $a = 1;\n\n        return $a;\n    }\n}\n";
    let fx = Fixture::new(&[("app/B.php", src)]);
    fx.run("app/B.php", "@@ 7 > $x = 1;");
    assert_eq!(line_of(&fx.get("app/B.php"), 8), "        $x = 1;");
}

/// E: fluens lánc utolsó sora után az utasítás kezdősorának behúzása jön.
#[test]
fn insert_after_fluent_chain_aligns_with_statement_start() {
    let src = "<?php\n\nRoute::get(\"a\")\n    ->name(\"a\");\n";
    let fx = Fixture::new(&[("routes/web.php", src)]);
    fx.run("routes/web.php", "@@ 4 > Route::get(\"b\");");
    assert_eq!(line_of(&fx.get("routes/web.php"), 5), "Route::get(\"b\");");
}

/// F: kifejezés-törzsű nyílra a `{}` cím elutasít, nem a beágyazott callbackbe ír.
#[test]
fn body_of_expression_arrow_is_refused() {
    let src = "export const f = () =>\n  use(a, (x) => {\n    y(x)\n  })\n";
    let fx = Fixture::new(&[PKG, ("ex.ts", src)]);
    let e = fx.fail("ex.ts", "@@ f{} < log()");
    assert!(e.to_string().contains("no multi-line body"), "{e}");
    assert_eq!(fx.get("ex.ts"), src);
}

/// G: a TS túlterhelés-szignatúrák a megvalósítással együtt törlődnek.
#[test]
fn delete_removes_ts_overload_signatures_too() {
    let src = "export function keep(): void {\n  k()\n}\n\nexport function parse(a: string): Json;\nexport function parse(a: number): Json;\nexport function parse(a: any): Json {\n  return a\n}\n";
    let fx = Fixture::new(&[PKG, ("edge.ts", src)]);
    fx.run("edge.ts", "@@ parse -");
    let out = fx.get("edge.ts");
    assert!(
        !out.contains("parse") && out.contains("function keep"),
        "{out}"
    );
}

const API_ROUTES: &str = "<?php

use Illuminate\\Support\\Facades\\Route;

Route::get('/contacts', [ContactController::class, 'index']);
Route::patch('/contacts/{contact}', [ContactController::class, 'update']);
";

const CLIENT_JS: &str = "export function load() {
  return fetch('/api/old');
}
";

#[test]
fn a_client_call_without_a_route_is_warned_about() {
    let f = Fixture::new(&[("routes/api.php", API_ROUTES), ("src/api.js", CLIENT_JS)]);
    let out = f.run(
        "src/api.js",
        "@@ $ >\nexport const one = () => fetch('/api/contact');\nexport const ok = () => fetch('/api/contacts');\nexport const put = (id) => axios.put(`/api/contacts/${id}`, {});",
    );
    let warnings: Vec<&String> = out.iter().filter(|l| l.starts_with("⚠")).collect();
    assert_eq!(warnings.len(), 2, "{out:?}");
    assert!(
        warnings[0].contains("GET /api/contact (L4)") && warnings[0].contains("/api/contacts?"),
        "{out:?}"
    );
    assert!(
        warnings[1].contains("PUT /api/contacts/{id}") && warnings[1].contains("PATCH"),
        "{out:?}"
    );
    // a régi, route nélküli hívás nem az új kód: nem jelenik meg
    assert!(!out.iter().any(|l| l.contains("/api/old")), "{out:?}");
}

#[test]
fn a_project_without_php_routes_gets_no_route_warning() {
    let f = Fixture::new(&[("src/api.js", CLIENT_JS)]);
    let out = f.run(
        "src/api.js",
        "@@ $ >\nexport const one = () => fetch('/api/contact');",
    );
    assert!(!out.iter().any(|l| l.starts_with("⚠")), "{out:?}");
}

const RS_LIB: &str = "use crate::ast::{Call, StringLit};
use crate::other::{Keep, Dead};

pub fn f(x: Call) -> Keep {
    let s: StringLit = make();
    s
}
";

#[test]
fn a_rust_edit_that_drops_the_last_use_of_an_import_warns_once() {
    let f = Fixture::new(&[("src/lib.rs", RS_LIB)]);
    let out = f.run("src/lib.rs", "@@ 4 = pub fn f() -> Keep {");
    assert!(
        out.iter()
            .any(|l| l == "⚠ unused import(s) after the edit: Call (L1)"),
        "{out:?}"
    );
    // a `Dead` már az edit előtt is használaton kívül volt: nem szerepel
    assert!(!out.iter().any(|l| l.contains("Dead")), "{out:?}");
}

#[test]
fn a_rust_edit_that_keeps_every_import_in_use_gives_no_warning() {
    let f = Fixture::new(&[("src/lib.rs", RS_LIB)]);
    let out = f.run("src/lib.rs", "@@ 5 = let s: StringLit = make(); // x");
    assert!(!out.iter().any(|l| l.contains("unused import")), "{out:?}");
}

// ───────────────────── szöveg-cím, elem-cím, jelentés (B csomag) ─────────────────────

const RS_ITEMS: &str = "fn a() {
    one();
}

#[derive(Debug)]
/// doc
struct S {
    x: u8,
}

fn b() {
    two();
    one();
}

#[cfg(test)]
mod tests {
    fn t() {}
}
";

#[test]
fn regex_and_item_addresses_parse() {
    let edits = parse_one("@@ /a b\\/c/+2 -\n@@ f/x/ =\n@@ g> y\n@@ h<\n@@ mod$ >\n@@ 3-$ -");
    assert_eq!(
        edits[0].addr,
        Addr::Regex {
            scope: None,
            pattern: "a b/c".to_owned(),
            offset: 2
        }
    );
    assert_eq!(
        edits[1].addr,
        Addr::Regex {
            scope: Some("f".to_owned()),
            pattern: "x".to_owned(),
            offset: 0
        }
    );
    assert_eq!(edits[2].addr, Addr::Item("g".to_owned()));
    assert_eq!(edits[2].action, Action::After(vec!["y".to_owned()]));
    assert_eq!(edits[3].addr, Addr::Item("h".to_owned()));
    assert_eq!(edits[3].action, Action::Before(Vec::new()));
    assert_eq!(edits[4].addr, Addr::TopEnd);
    assert_eq!(edits[5].addr, Addr::Lines(3, usize::MAX));
    assert!(parse_err("@@ /a( =").contains("unterminated"));
    assert!(parse_err("@@ /a(/ =").contains("bad regex"));
}

#[test]
fn a_substitution_without_an_address_is_explained() {
    let e = parse_err("@@ s/a/b/");
    assert!(
        e.contains("s/// needs a line, range or method before it"),
        "{e}"
    );
    // a címzett alak továbbra is megy, a határoló cserélhető
    assert_eq!(parse_one("@@ 4 s|a/b|c|").len(), 1);
}

#[test]
fn a_regex_address_picks_the_one_matching_line() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    fx.run("src/x.rs", "@@ /two\\(\\)/ = three();");
    assert_eq!(line_of(&fx.get("src/x.rs"), 12), "    three();");
    fx.run("src/x.rs", "@@ /fn a/+1 = uno();");
    assert_eq!(line_of(&fx.get("src/x.rs"), 2), "    uno();");
}

#[test]
fn a_regex_address_that_is_not_unique_lists_the_lines() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    let e = fx.fail("src/x.rs", "@@ /one/ -").to_string();
    assert!(e.contains("matches 2 lines (L2 L13)"), "{e}");
    let e = fx.fail("src/x.rs", "@@ /nothing here/ -").to_string();
    assert!(e.contains("no line matches"), "{e}");
    assert_eq!(fx.get("src/x.rs"), RS_ITEMS);
}

#[test]
fn a_method_scoped_regex_takes_the_first_match_inside_it() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    fx.run("src/x.rs", "@@ b/one/ -");
    let out = fx.get("src/x.rs");
    assert_eq!(out.matches("one();").count(), 1, "{out}");
    assert_eq!(line_of(&out, 2), "    one();");
}

#[test]
fn a_range_past_the_end_is_clamped_with_a_note() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    let out = fx.run("src/x.rs", "@@ 18-99 s/fn t/fn u/");
    assert!(
        out.iter().any(|l| l.contains("clamped to L18-19")),
        "{out:?}"
    );
    assert!(fx.get("src/x.rs").contains("    fn u() {}"));
    // a `$` végű tartomány megjegyzés nélkül a fájl végéig tart
    let out = fx.run("src/x.rs", "@@ 1-$ s/one/uno/g");
    assert!(!out.iter().any(|l| l.contains("clamped")), "{out:?}");
    assert_eq!(fx.get("src/x.rs").matches("uno();").count(), 2);
    // a kezdő sor a fájl végén túl: továbbra is hiba
    let e = fx.fail("src/x.rs", "@@ 40-50 -").to_string();
    assert!(e.contains("past the end"), "{e}");
}

const VUE_SKELETON: &str =
    "<script setup>\nconst a = 1\n</script>\n<template>\n  <p>{{ a }}</p>\n</template>\n";
const VUE_BLOCK: &str =
    "<script setup>\nconst b = 2\n</script>\n<template>\n  <p>{{ b }}</p>\n</template>";

#[test]
fn a_range_ending_before_a_repeated_tail_is_refused_and_star_replaces_the_whole_file() {
    let fx = Fixture::new(&[("src/A.vue", VUE_SKELETON)]);
    // az 1-5 tartomány egy sorral rövid: a `</template>` kétszer lenne a végén
    let e = fx
        .fail("src/A.vue", &format!("@@ 1-5 =\n{VUE_BLOCK}\n"))
        .to_string();
    assert!(e.contains("may end too early: L6 repeat"), "{e}");
    assert_eq!(fx.get("src/A.vue"), VUE_SKELETON, "nothing may be written");
    // `--force` felülírja az őrt
    let forced = ModifyRequest {
        force: true,
        ..fx.request(Some("src/A.vue"), &format!("@@ 1-5 =\n{VUE_BLOCK}\n"))
    };
    fx.run_request(&forced).unwrap();
    assert_eq!(fx.get("src/A.vue").matches("</template>").count(), 2);
    // `@@ * =` (és `@@ all =`) az egész fájlt cseréli
    for addr in ["*", "all"] {
        let fx = Fixture::new(&[("src/A.vue", VUE_SKELETON)]);
        let out = fx.run("src/A.vue", &format!("@@ {addr} =\n{VUE_BLOCK}\n"));
        assert!(out[0].contains("syntax ok"), "{out:?}");
        let text = fx.get("src/A.vue");
        assert_eq!(text.matches("</template>").count(), 1, "{text}");
        assert_eq!(text.matches("</script>").count(), 1, "{text}");
        assert!(text.contains("const b = 2") && !text.contains("const a"));
    }
}

#[test]
fn a_whole_item_address_inserts_after_or_before_free_items() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    fx.run("src/x.rs", "@@ b> fn c() {}");
    let out = fx.get("src/x.rs");
    assert_eq!(line_of(&out, 14), "}");
    assert_eq!(line_of(&out, 15), "");
    assert_eq!(line_of(&out, 16), "fn c() {}");
    // a típus elé: az attribútumai és a doc-sora fölé
    fx.run("src/x.rs", "@@ S< struct Z;");
    let out = fx.get("src/x.rs");
    assert_eq!(line_of(&out, 5), "struct Z;");
    assert_eq!(line_of(&out, 7), "#[derive(Debug)]");
}

#[test]
fn mod_end_inserts_before_the_trailing_test_module() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    fx.run("src/x.rs", "@@ mod$ > fn z() {}");
    let out = fx.get("src/x.rs");
    assert!(
        out.contains("}\n\nfn z() {}\n\n#[cfg(test)]\nmod tests {"),
        "{out}"
    );
    // teszt-modul nélkül az utolsó elem után
    let fx = Fixture::new(&[("src/y.rs", "fn a() {}\n")]);
    fx.run("src/y.rs", "@@ mod$ > fn z() {}");
    assert_eq!(fx.get("src/y.rs"), "fn a() {}\n\nfn z() {}\n");
}

#[test]
fn an_insert_between_an_attribute_and_its_item_warns() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    let out = fx.run("src/x.rs", "@@ 16 > fn z() {}");
    assert!(
        out.iter().any(|l| l.contains(
            "⚠ inserted between #[cfg(test)] (L16) and its item — use @@ name< to insert above it"
        )),
        "{out:?}"
    );
}

#[test]
fn a_range_one_line_short_gets_a_hint_with_the_syntax_error() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    let e = fx
        .fail("src/x.rs", "@@ 11-13 =\nfn b() {\n    two();\n}")
        .to_string();
    assert!(
        e.contains("the range may end one line short (L14 `}` was kept)"),
        "{e}"
    );
}

#[test]
fn the_report_shows_moved_ranges_and_the_line_count() {
    let fx = Fixture::new(&[("src/x.rs", RS_ITEMS)]);
    let out = fx.run(
        "src/x.rs",
        "@@ 2 =\n    one();\n    one();\n@@ 12 = three();",
    );
    assert!(out[0].ends_with("· 20 lines"), "{out:?}");
    assert!(out.iter().any(|l| l.starts_with("L12→L13")), "{out:?}");
}

#[test]
fn inserts_into_prose_files_copy_no_indentation() {
    let fx = Fixture::new(&[("notes.md", "# T\n  - a\n")]);
    fx.run("notes.md", "@@ 2 >\n    code\nplain");
    assert_eq!(fx.get("notes.md"), "# T\n  - a\n    code\nplain\n");
}

#[test]
fn an_addressless_operation_line_after_a_body_is_refused_unless_forced() {
    let text = "@@ 1 = x\ns/b/B/";
    let err = dsl::parse_with(text, Some("a.php"), false).unwrap_err().0;
    assert!(err.contains("line 2 looks like an operation"), "{err}");
    assert!(err.contains("@@ <addr>"), "{err}");
    assert!(dsl::parse_with("@@ 1 = x\n  s/b/B/", Some("a.php"), false).is_ok());
    assert!(dsl::parse_with("@@ 1 = x\n@@ 2 s/b/B/", Some("a.php"), false).is_ok());
    assert!(dsl::parse_with(text, Some("a.php"), true).is_ok());
}

const CLOSURES: &str = "<?php\nclass Gate\n{\n    public function run($items)\n    {\n        return array_map(function ($x) {\n            return strlen($x);\n        }, $items);\n    }\n}\n";

#[test]
fn a_closure_address_edits_just_the_closure_lines() {
    let f = Fixture::new(&[("a.php", CLOSURES)]);
    f.run("a.php", "@@ {closure@6}:2 = return 0;");
    let text = f.get("a.php");
    assert_eq!(line_of(&text, 7), "            return 0;");
    assert_eq!(
        line_of(&text, 6),
        "        return array_map(function ($x) {"
    );
    // a befoglalóval és az osztállyal minősített cím ugyanaz a csomópont
    f.run("a.php", "@@ Gate::run.{closure@6}:2 = return 1;");
    assert_eq!(line_of(&f.get("a.php"), 7), "            return 1;");
    f.run("a.php", "@@ run.{closure@6}:2 = return 2;");
    assert_eq!(line_of(&f.get("a.php"), 7), "            return 2;");
}

// ───────────────────────────── befoglaló szimbólum és rögzítés ─────────────────────────────

/// `cancel` L5-11, `refund` L13-19 azonos őr-feltétellel; osztályszintű sor: 21.
const BILLING: &str = "<?php

class Billing
{
    public function cancel(Order $o): void
    {
        if (! $o->open) {
            return;
        }
        $o->cancel();
    }

    public function refund(Order $o): void
    {
        if (! $o->open) {
            return;
        }
        $o->refund();
    }

    private int $n = 0;
}
";

fn billing() -> Fixture {
    Fixture::new(&[("app/Billing.php", BILLING)])
}

/// A `in …` / `itt: …` jegyzet-sorok.
fn notes(out: &[String]) -> Vec<&str> {
    out.iter()
        .filter(|l| l.starts_with("in ") || l.starts_with("itt: "))
        .map(String::as_str)
        .collect()
}

#[test]
fn a_pin_after_the_line_address_parses_and_stays_out_of_the_content() {
    let edits = parse_one("@@ 42 in Billing::cancel = x");
    assert_eq!(edits[0].pin.as_deref(), Some("Billing::cancel"));
    assert_eq!(edits[0].action, Action::Replace(vec!["x".to_owned()]));
    let edits = parse_one("@@ 42 = in x");
    assert_eq!(edits[0].pin, None);
    assert_eq!(edits[0].action, Action::Replace(vec!["in x".to_owned()]));
    assert!(parse_err("@@ charge in x -").contains("in"));
    assert!(parse_err("@@ 42 in -").contains("in"));
}

#[test]
fn line_edits_name_the_enclosing_symbol_in_dry_and_real_reports() {
    for dry in [true, false] {
        let f = billing();
        let request = ModifyRequest {
            dry,
            ..f.request(Some("app/Billing.php"), "@@ 10 = $o->stop();")
        };
        let out = f.run_request(&request).unwrap();
        let notes = notes(&out);
        assert_eq!(notes.len(), 1, "{out:?}");
        assert!(notes[0].ends_with("Billing::cancel L5-11"), "{out:?}");
    }
}

#[test]
fn spanning_class_and_top_level_lines_and_symbol_addresses() {
    let out = billing().run("app/Billing.php", "@@ 8-16 s/return/exit/g");
    assert!(
        out.iter()
            .any(|l| l == "⚠ spans Billing::cancel L5-11 … Billing::refund L13-19"),
        "{out:?}"
    );
    let out = billing().run("app/Billing.php", "@@ 21 = private int $n = 1;");
    assert!(notes(&out)[0].ends_with("Billing L3-22"), "{out:?}");
    let out = billing().run("app/Billing.php", "@@ 2 > // top");
    assert!(notes(&out).is_empty(), "{out:?}");
    let out = billing().run("app/Billing.php", "@@ /refund\\(\\);/ = $o->back();");
    assert!(
        notes(&out)[0].ends_with("Billing::refund L13-19"),
        "{out:?}"
    );
    for edits in ["@@ Billing::cancel -", "@@ cancel:6 = $o->stop();"] {
        let out = billing().run("app/Billing.php", edits);
        assert!(notes(&out).is_empty(), "{edits}: {out:?}");
    }
    let f = Fixture::new(&[("notes.txt", "a\nb\n")]);
    assert!(notes(&f.run("notes.txt", "@@ 1 = c")).is_empty());
}

#[test]
fn a_line_pin_accepts_its_symbol_and_refuses_the_whole_call_otherwise() {
    for pin in ["Billing::cancel", "Billing.cancel", "cancel", "Billing"] {
        let f = billing();
        f.run("app/Billing.php", &format!("@@ 7-9 in {pin} = return;"));
    }
    let f = billing();
    let e = f.fail(
        "app/Billing.php",
        "@@ 10 = $o->stop();\n@@ 7 in Billing::refund -",
    );
    assert_eq!(e.kind(), Kind::Changed);
    for part in [
        "edits L2",
        "Billing::refund",
        "L13-19",
        "Billing::cancel L5-11",
    ] {
        assert!(e.message().contains(part), "{part}: {e}");
    }
    assert_eq!(f.get("app/Billing.php"), BILLING);
    assert!(
        e.message()
            .starts_with("app/Billing.php: edits L2: L7 is not inside"),
        "{e}"
    );
    // a sikertelen `s///` sor-címnél megnevezi a szimbólumot, szimbólum-címnél nem
    let e = billing().fail("app/Billing.php", "@@ 10 s/nothing/x/");
    assert!(e.message().ends_with("\nin Billing::cancel L5-11"), "{e}");
    let e = billing().fail("app/Billing.php", "@@ cancel:6 s/nothing/x/");
    assert!(!e.message().contains("in Billing"), "{e}");
    let f = Fixture::new(&[("notes.txt", "a\n")]);
    f.fail("notes.txt", "@@ 1 in a = b");
}
