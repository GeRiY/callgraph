//! Parser-réteg: a tree-sitter + tree-sitter-go elrejtése (Adapter minta).
//! Tree-sitter-specifikus típus csak ide és a `visitor` alá kerülhet.

use tree_sitter::Parser;

use crate::lang::treesitter::Parsed;
pub(crate) use crate::lang::treesitter::{end_line, line, named_children};

/// A Go-forrást szintaxisfává alakító parser (cserélhető implementáció).
pub(crate) trait GoParser: Send + Sync {
    /// A forrás parse-olása; `None`, ha a parser nem tudott fát adni (pl. megszakítás).
    fn parse<'s>(&self, source: &'s str) -> Option<ParsedGo<'s>>;
}

/// Egy parse-olt Go-fájl nézete: a közös tree-sitter nézet ([`Parsed`]).
pub(crate) type ParsedGo<'s> = Parsed<'s>;

/// Adapter a `tree-sitter` + `tree-sitter-go` crate-ek köré (hívásonként saját `Parser`, így szálbiztos).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct TreeSitterGo;

impl GoParser for TreeSitterGo {
    fn parse<'s>(&self, source: &'s str) -> Option<ParsedGo<'s>> {
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_go::LANGUAGE.into()).ok()?;
        let tree = parser.parse(source, None)?;
        Some(ParsedGo::new(tree, source))
    }
}

#[cfg(test)]
mod tests {
    use tree_sitter::Node;

    use super::*;

    #[test]
    fn parses_and_reports_lines() {
        let parsed = TreeSitterGo
            .parse("package a\n\ntype A struct {\n\tx int\n}\n")
            .unwrap();
        let root = parsed.root();
        assert_eq!(root.kind(), "source_file");
        let decl = named_children(root)[1];
        assert_eq!(decl.kind(), "type_declaration");
        assert_eq!((line(decl), end_line(decl)), (3, 5));
        assert!(parsed.first_error_line().is_none());
        assert!(parsed.text(decl).starts_with("type A"));
    }

    #[test]
    fn syntax_error_has_a_line() {
        let parsed = TreeSitterGo.parse("package a\n\nfunc (\n").unwrap();
        assert!(parsed.first_error_line().is_some());
    }

    #[test]
    fn errors_are_listed_with_lines_and_capped() {
        let parsed = TreeSitterGo
            .parse("package a\n\nfunc a() int {\n\treturn 1\n}\n\nfunc b( {\n}\n")
            .unwrap();
        let errors = parsed.errors(5);
        assert!(!errors.is_empty() && errors.len() <= 5);
        assert!((7..=8).contains(&errors[0].0), "{errors:?}");
        let clean = TreeSitterGo.parse("package a\n\ntype A int\n").unwrap();
        assert!(clean.errors(5).is_empty());
    }

    /// Fejlesztői segéd: `cargo test go_dump -- --ignored --nocapture` a fa S-kifejezéséhez.
    #[test]
    #[ignore]
    fn go_dump() {
        let paths = std::env::var("GO_DUMP").unwrap_or_default();
        for path in paths.split(',').filter(|p| !p.is_empty()) {
            let src = std::fs::read_to_string(path).unwrap_or_default();
            let parsed = TreeSitterGo.parse(&src).unwrap();
            println!("== {path}");
            dump(parsed.root(), &parsed, 0);
        }
    }

    fn dump(node: Node<'_>, p: &ParsedGo<'_>, depth: usize) {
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
