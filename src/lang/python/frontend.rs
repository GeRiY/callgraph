//! A Python frontend Facade-ja: parsolás (Adapter), a visitor futtatása, figyelmeztetések.

use super::categorize::Categorizer;
use super::parser::{PythonParser, TreeSitterPython};
use super::visitor::PythonVisitor;
#[cfg(test)]
use crate::core::SourceFile;
use crate::lang::treesitter_frontend::tree_sitter_frontend;
#[cfg(test)]
use crate::lang::{Analysis, Language};

tree_sitter_frontend! {
    /// Python forrásokat a közös fájlgráfba fordító frontend.
    PythonFrontend, PythonParser, Categorizer,
    id: "python", language: "Python", extensions: &["py", "pyi"],
    framework: None,
    default_parser: TreeSitterPython,
    default_doc: "Az alapértelmezett összeállítás: tree-sitter-python parser, alap kategorizáló lánc.",
    resolve_doc: "A Python `import` modult nevez meg (a csomag-útvonal a gyökértől függ), így itt nem oldható fel.",
    visit: |parsed, categorizer, stem, builder| {
        PythonVisitor::new(parsed, categorizer, stem).run(builder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::treesitter_frontend::testing::{assert_identity, assert_syntax_error_warns};

    fn run(text: &str) -> Analysis {
        PythonFrontend::with_defaults()
            .analyze(&SourceFile::new("/p/a.py", text.as_bytes().to_vec(), None))
            .unwrap()
    }

    #[test]
    fn identity_and_role() {
        let f = PythonFrontend::with_defaults();
        assert_identity(&f, "python", &["py", "pyi"], "SwiftUI", "/p/a.py");
    }

    #[test]
    fn clean_file_has_no_warning_and_framework() {
        let a = run("import os\nclass A:\n    pass\n");
        assert!(a.warnings.is_empty());
        assert_eq!(a.graph.framework.as_deref(), Some("python"));
        let d = run("from django.db import models\n");
        assert_eq!(d.graph.framework.as_deref(), Some("django"));
    }

    #[test]
    fn syntax_error_is_a_warning_not_an_error() {
        let a = run("class A:\n    def (\n");
        assert_syntax_error_warns(&a);
    }

    #[test]
    fn syntax_error_keeps_earlier_functions_and_reports_the_line() {
        let a = run("def a():\n    return 1\n\ndef b():\n    return 2\n\ndef c(:\n    pass\n");
        let names: Vec<&str> = a.graph.methods.iter().map(|m| m.name.as_str()).collect();
        assert!(names.contains(&"a") && names.contains(&"b"), "{names:?}");
        assert_eq!(
            a.graph.parse_errors[0].line, 7,
            "{:?}",
            a.graph.parse_errors
        );
        assert!(run("class A:\n    pass\n").graph.parse_errors.is_empty());
    }
}
