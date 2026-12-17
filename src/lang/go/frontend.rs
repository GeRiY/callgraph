//! A Go frontend Facade-ja: parsolás (Adapter), a visitor futtatása, figyelmeztetések.

use super::categorize::Categorizer;
use super::parser::{GoParser, TreeSitterGo};
use super::visitor::GoVisitor;
#[cfg(test)]
use crate::core::SourceFile;
use crate::lang::treesitter_frontend::tree_sitter_frontend;
#[cfg(test)]
use crate::lang::{Analysis, Language};

tree_sitter_frontend! {
    /// Go forrásokat a közös fájlgráfba fordító frontend.
    GoFrontend, GoParser, Categorizer,
    id: "go", language: "Go", extensions: &["go"],
    framework: None,
    default_parser: TreeSitterGo,
    default_doc: "Az alapértelmezett összeállítás: tree-sitter-go parser, alap kategorizáló lánc.",
    resolve_doc: "A Go `import` csomag-útvonalat nevez meg (a `go.mod` modulútvonalától függ), így itt nem oldható fel.",
    visit: |parsed, categorizer, stem, builder| {
        GoVisitor::new(parsed, categorizer, stem).run(builder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::treesitter_frontend::testing::{assert_identity, assert_syntax_error_warns};

    fn run(text: &str) -> Analysis {
        GoFrontend::with_defaults()
            .analyze(&SourceFile::new("/p/a.go", text.as_bytes().to_vec(), None))
            .unwrap()
    }

    #[test]
    fn identity_and_role() {
        assert_identity(
            &GoFrontend::with_defaults(),
            "go",
            &["go"],
            "fmt",
            "/p/a.go",
        );
    }

    #[test]
    fn clean_file_has_no_warning_and_framework() {
        let a = run("package a\n\nimport \"fmt\"\n\ntype A struct{}\n");
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        assert_eq!(a.graph.framework.as_deref(), Some("go"));
        let g = run("package a\n\nimport \"github.com/gin-gonic/gin\"\n");
        assert_eq!(g.graph.framework.as_deref(), Some("gin"));
    }

    #[test]
    fn syntax_error_is_a_warning_not_an_error() {
        let a = run("package a\n\nfunc (\n");
        assert_syntax_error_warns(&a);
    }

    #[test]
    fn syntax_error_keeps_earlier_functions_and_reports_the_line() {
        let a = run(
            "package a\n\nfunc a() int {\n\treturn 1\n}\n\nfunc b() int {\n\treturn 2\n}\n\nfunc c( {\n}\n",
        );
        let names: Vec<&str> = a.graph.methods.iter().map(|m| m.name.as_str()).collect();
        assert!(names.contains(&"a") && names.contains(&"b"), "{names:?}");
        assert!(
            a.graph.parse_errors[0].line >= 11,
            "{:?}",
            a.graph.parse_errors
        );
        assert!(
            run("package a\n\ntype A int\n")
                .graph
                .parse_errors
                .is_empty()
        );
    }
}
