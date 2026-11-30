//! Parser-réteg: a tree-sitter + tree-sitter-python elrejtése (Adapter minta).
//! Tree-sitter-specifikus típus csak ide és a `visitor` alá kerülhet.

use tree_sitter::Parser;

use crate::lang::treesitter::Parsed;
pub(crate) use crate::lang::treesitter::{children, end_line, line, named_children};

/// A Python-forrást szintaxisfává alakító parser (cserélhető implementáció).
pub(crate) trait PythonParser: Send + Sync {
    /// A forrás parse-olása; `None`, ha a parser nem tudott fát adni (pl. megszakítás).
    fn parse<'s>(&self, source: &'s str) -> Option<ParsedPython<'s>>;
}

/// Egy parse-olt Python-fájl nézete: a közös tree-sitter nézet ([`Parsed`]).
pub(crate) type ParsedPython<'s> = Parsed<'s>;

/// Adapter a `tree-sitter` + `tree-sitter-python` crate-ek köré (hívásonként saját `Parser`, így szálbiztos).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct TreeSitterPython;

impl PythonParser for TreeSitterPython {
    fn parse<'s>(&self, source: &'s str) -> Option<ParsedPython<'s>> {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .ok()?;
        let tree = parser.parse(source, None)?;
        Some(ParsedPython::new(tree, source))
    }
}

#[cfg(test)]
mod tests {
    use tree_sitter::Node;

    use super::*;

    #[test]
    fn parses_and_reports_lines() {
        let parsed = TreeSitterPython.parse("class A:\n    x = 1\n").unwrap();
        let root = parsed.root();
        assert_eq!(root.kind(), "module");
        let decl = named_children(root)[0];
        assert_eq!((line(decl), end_line(decl)), (1, 2));
        assert!(parsed.first_error_line().is_none());
        assert!(parsed.text(decl).starts_with("class A"));
    }

    #[test]
    fn syntax_error_has_a_line() {
        let parsed = TreeSitterPython.parse("class A:\n    def (\n").unwrap();
        assert!(parsed.first_error_line().is_some());
    }

    #[test]
    fn errors_are_listed_with_lines_and_capped() {
        let parsed = TreeSitterPython
            .parse("def a():\n    return 1\ndef b(:\n    pass\n")
            .unwrap();
        let errors = parsed.errors(5);
        assert!(!errors.is_empty() && errors.len() <= 5);
        assert_eq!(errors[0].0, 3, "{errors:?}");
        let clean = TreeSitterPython.parse("class A:\n    pass\n").unwrap();
        assert!(clean.errors(5).is_empty());
    }

    /// Fejlesztői segéd: `cargo test python_dump -- --ignored --nocapture` a fa S-kifejezéséhez.
    #[test]
    #[ignore]
    fn python_dump() {
        let paths = std::env::var("SWIFT_DUMP").unwrap_or_default();
        for path in paths.split(',').filter(|p| !p.is_empty()) {
            let src = std::fs::read_to_string(path).unwrap_or_default();
            let parsed = TreeSitterPython.parse(&src).unwrap();
            println!("== {path}");
            dump(parsed.root(), &parsed, 0);
        }
    }

    fn dump(node: Node<'_>, p: &ParsedPython<'_>, depth: usize) {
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
