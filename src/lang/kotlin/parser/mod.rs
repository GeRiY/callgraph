//! Parser-réteg: a tree-sitter + tree-sitter-kotlin-ng elrejtése (Adapter minta).
//! Tree-sitter-specifikus típus csak ide és a `visitor` alá kerülhet.

mod soft_keywords;
mod tree_sitter_adapter;

pub(crate) use tree_sitter_adapter::TreeSitterKotlin;

use crate::lang::treesitter::Parsed;
pub(crate) use crate::lang::treesitter::{children, end_line, line, named_children};

/// A Kotlin-forrást szintaxisfává alakító parser (cserélhető implementáció).
pub(crate) trait KotlinParser: Send + Sync {
    /// A forrás parse-olása; `None`, ha a parser nem tudott fát adni (pl. megszakítás).
    fn parse<'s>(&self, source: &'s str) -> Option<ParsedKotlin<'s>>;
}

/// Egy parse-olt Kotlin-fájl nézete: a közös tree-sitter nézet ([`Parsed`]).
pub(crate) type ParsedKotlin<'s> = Parsed<'s>;

#[cfg(test)]
mod tests {
    use tree_sitter::Node;

    use super::*;

    #[test]
    fn parses_and_reports_lines() {
        let parsed = TreeSitterKotlin
            .parse("class A {\n  val x = 1\n}\n")
            .unwrap();
        let root = parsed.root();
        assert_eq!(root.kind(), "source_file");
        let decl = named_children(root)[0];
        assert_eq!((line(decl), end_line(decl)), (1, 3));
        assert!(parsed.first_error_line().is_none());
        assert!(parsed.text(decl).starts_with("class A"));
    }

    #[test]
    fn syntax_error_has_a_line() {
        let parsed = TreeSitterKotlin.parse("class A {\n  fun (\n").unwrap();
        assert!(parsed.first_error_line().is_some());
    }

    #[test]
    fn errors_are_listed_with_lines_and_capped() {
        let parsed = TreeSitterKotlin
            .parse("fun a(): Int = 1\nfun b(): Int = 2\nfun c( {\n")
            .unwrap();
        let errors = parsed.errors(5);
        assert!(!errors.is_empty() && errors.len() <= 5);
        assert_eq!(errors[0].0, 3, "{errors:?}");
        let clean = TreeSitterKotlin.parse("class A\n").unwrap();
        assert!(clean.errors(5).is_empty());
    }

    #[test]
    fn modifier_words_as_identifiers_parse_cleanly() {
        let src = "package x\nfun a() { var open = false; open = true }\nfun b() = 1\n";
        let parsed = TreeSitterKotlin.parse(src).unwrap();
        assert!(
            parsed.first_error_line().is_none(),
            "{:?}",
            parsed.errors(5)
        );
        let funs: Vec<&str> = named_children(parsed.root())
            .into_iter()
            .filter(|n| n.kind() == "function_declaration")
            .map(|n| parsed.text(n.child_by_field_name("name").unwrap()))
            .collect();
        // a node-ok szövege az eredeti forrásból jön (nem a maszkoltból)
        assert_eq!(funs, ["a", "b"]);
        assert!(parsed.text(parsed.root()).contains("var open = false"));
        // a valódi szintaktikai hiba megmarad
        let broken = TreeSitterKotlin.parse("fun open( {\n").unwrap();
        assert!(broken.first_error_line().is_some());
    }

    /// Fejlesztői segéd: `cargo test kotlin_dump -- --ignored --nocapture` a fa S-kifejezéséhez.
    #[test]
    #[ignore]
    fn kotlin_dump() {
        let paths = std::env::var("KOTLIN_DUMP").unwrap_or_default();
        for path in paths.split(',').filter(|p| !p.is_empty()) {
            let src = std::fs::read_to_string(path).unwrap_or_default();
            let parsed = TreeSitterKotlin.parse(&src).unwrap();
            println!("== {path}");
            dump(parsed.root(), &parsed, 0);
        }
    }

    fn dump(node: Node<'_>, p: &ParsedKotlin<'_>, depth: usize) {
        if !node.is_named() {
            return;
        }
        let text: String = p.text(node).chars().take(40).collect();
        println!(
            "{}{} L{} {:?}",
            "  ".repeat(depth),
            node.kind(),
            line(node),
            text.replace('\n', "⏎")
        );
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let child = cursor.node();
                if let Some(name) = cursor.field_name() {
                    print!("{}[{name}]", "  ".repeat(depth + 1));
                    println!();
                }
                dump(child, p, depth + 1);
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
}
