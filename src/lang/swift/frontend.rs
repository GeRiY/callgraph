//! A Swift frontend Facade-ja: parsolás (Adapter), a visitor futtatása, figyelmeztetések.

use super::categorize::Categorizer;
use super::parser::{SwiftParser, TreeSitterSwift};
use super::visitor::SwiftVisitor;
#[cfg(test)]
use crate::core::SourceFile;
use crate::lang::treesitter_frontend::tree_sitter_frontend;
#[cfg(test)]
use crate::lang::{Analysis, Language};

tree_sitter_frontend! {
    /// Swift (és SwiftUI) forrásokat a közös fájlgráfba fordító frontend.
    SwiftFrontend, SwiftParser, Categorizer,
    id: "swift", language: "Swift", extensions: &["swift"],
    framework: Some("swift"),
    default_parser: TreeSitterSwift,
    default_doc: "Az alapértelmezett összeállítás: tree-sitter-swift parser, alap kategorizáló lánc.",
    resolve_doc: "A Swift `import` modult (nem fájlt) nevez meg, így fájlútra nem oldható fel.",
    visit: |parsed, categorizer, stem, builder| {
        SwiftVisitor::new(parsed, categorizer, stem).run(builder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::treesitter_frontend::testing::{assert_identity, assert_syntax_error_warns};

    fn run(text: &str) -> Analysis {
        SwiftFrontend::with_defaults()
            .analyze(&SourceFile::new(
                "/p/A.swift",
                text.as_bytes().to_vec(),
                None,
            ))
            .unwrap()
    }

    #[test]
    fn identity_and_role() {
        let f = SwiftFrontend::with_defaults();
        assert_identity(&f, "swift", &["swift"], "SwiftUI", "/p/A.swift");
    }

    #[test]
    fn clean_file_has_no_warning() {
        let a = run("import Foundation\nstruct A {}\n");
        assert!(a.warnings.is_empty());
        assert_eq!(a.graph.framework.as_deref(), Some("swift"));
        let ui = run("import SwiftUI\n");
        assert_eq!(ui.graph.framework.as_deref(), Some("swiftui"));
    }

    #[test]
    fn syntax_error_is_a_warning_not_an_error() {
        let a = run("struct A {\n  func (\n");
        assert_syntax_error_warns(&a);
    }

    #[test]
    fn syntax_error_keeps_earlier_functions_and_reports_the_line() {
        let a = run("func a() -> Int { 1 }\nfunc b() -> Int { 2 }\nfunc c( {\n");
        let names: Vec<&str> = a.graph.methods.iter().map(|m| m.name.as_str()).collect();
        assert!(names.contains(&"a") && names.contains(&"b"), "{names:?}");
        assert_eq!(
            a.graph.parse_errors[0].line, 3,
            "{:?}",
            a.graph.parse_errors
        );
        assert!(run("struct A {}\n").graph.parse_errors.is_empty());
    }
}
