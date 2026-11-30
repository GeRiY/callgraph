//! Parser-réteg: a tree-sitter + tree-sitter-swift elrejtése (Adapter minta).
//! Tree-sitter-specifikus típus csak ide és a `visitor` alá kerülhet.

mod tree_sitter_adapter;

pub(crate) use tree_sitter_adapter::TreeSitterSwift;

use crate::lang::treesitter::Parsed;
pub(crate) use crate::lang::treesitter::{children, end_line, line, named_children};

/// A Swift-forrást szintaxisfává alakító parser (cserélhető implementáció).
pub(crate) trait SwiftParser: Send + Sync {
    /// A forrás parse-olása; `None`, ha a parser nem tudott fát adni (pl. megszakítás).
    fn parse<'s>(&self, source: &'s str) -> Option<ParsedSwift<'s>>;
}

/// Egy parse-olt Swift-fájl nézete: a közös tree-sitter nézet ([`Parsed`]).
pub(crate) type ParsedSwift<'s> = Parsed<'s>;

#[cfg(test)]
mod tests {
    use tree_sitter::Node;

    use super::*;

    #[test]
    fn parses_and_reports_lines() {
        let parsed = TreeSitterSwift
            .parse("struct A {\n  let x = 1\n}\n")
            .unwrap();
        let root = parsed.root();
        assert_eq!(root.kind(), "source_file");
        let decl = named_children(root)[0];
        assert_eq!((line(decl), end_line(decl)), (1, 3));
        assert!(parsed.first_error_line().is_none());
        assert!(parsed.text(decl).starts_with("struct A"));
    }

    #[test]
    fn syntax_error_has_a_line() {
        let parsed = TreeSitterSwift.parse("struct A {\n  func (\n").unwrap();
        assert!(parsed.first_error_line().is_some());
    }

    #[test]
    fn errors_are_listed_with_lines_and_capped() {
        let parsed = TreeSitterSwift
            .parse("func a() -> Int { 1 }\nfunc b() -> Int { 2 }\nfunc c( {\n")
            .unwrap();
        let errors = parsed.errors(5);
        assert!(!errors.is_empty() && errors.len() <= 5);
        assert_eq!(errors[0].0, 3, "{errors:?}");
        let clean = TreeSitterSwift.parse("struct A {}\n").unwrap();
        assert!(clean.errors(5).is_empty());
    }

    /// Fejlesztői segéd: `cargo test swift_dump -- --ignored --nocapture` a fa S-kifejezéséhez.
    #[test]
    #[ignore]
    fn swift_dump() {
        let paths = std::env::var("SWIFT_DUMP").unwrap_or_default();
        for path in paths.split(',').filter(|p| !p.is_empty()) {
            let src = std::fs::read_to_string(path).unwrap_or_default();
            let parsed = TreeSitterSwift.parse(&src).unwrap();
            println!("== {path}");
            dump(parsed.root(), &parsed, 0);
        }
    }

    fn dump(node: Node<'_>, p: &ParsedSwift<'_>, depth: usize) {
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
