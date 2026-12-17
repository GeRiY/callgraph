//! A Kotlin frontend Facade-ja: parsolás (Adapter), a visitor futtatása, figyelmeztetések.

use super::categorize::Categorizer;
use super::parser::{KotlinParser, TreeSitterKotlin};
use super::visitor::KotlinVisitor;
#[cfg(test)]
use crate::core::SourceFile;
use crate::lang::treesitter_frontend::tree_sitter_frontend;
#[cfg(test)]
use crate::lang::{Analysis, Language};

tree_sitter_frontend! {
    /// Kotlin (Android / Jetpack Compose) forrásokat a közös fájlgráfba fordító frontend.
    KotlinFrontend, KotlinParser, Categorizer,
    id: "kotlin", language: "Kotlin", extensions: &["kt", "kts"],
    framework: Some("kotlin"),
    default_parser: TreeSitterKotlin,
    default_doc: "Az alapértelmezett összeállítás: tree-sitter-kotlin-ng parser, alap kategorizáló lánc.",
    resolve_doc: "A Kotlin `import` csomagot / osztályt (nem fájlt) nevez meg, így fájlútra nem oldható fel.",
    visit: |parsed, categorizer, stem, builder| {
        // a `*.gradle.kts` build-szkript: ugyanúgy elemezzük, de `gradle` jelölést kap (nem alkalmazás-kód)
        let gradle = stem.to_ascii_lowercase().ends_with(".gradle.kts");
        KotlinVisitor::new(parsed, categorizer, stem, gradle).run(builder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::treesitter_frontend::testing::{assert_identity, assert_syntax_error_warns};

    fn run(text: &str) -> Analysis {
        KotlinFrontend::with_defaults()
            .analyze(&SourceFile::new("/p/A.kt", text.as_bytes().to_vec(), None))
            .unwrap()
    }

    #[test]
    fn identity_and_role() {
        let f = KotlinFrontend::with_defaults();
        assert_identity(&f, "kotlin", &["kt", "kts"], "androidx.compose", "/p/A.kt");
    }

    #[test]
    fn clean_file_has_no_warning() {
        let a = run("import kotlin.math.max\nclass A\n");
        assert!(a.warnings.is_empty(), "{:?}", a.warnings);
        assert_eq!(a.graph.framework.as_deref(), Some("kotlin"));
        let ui = run("import androidx.compose.runtime.Composable\n");
        assert_eq!(ui.graph.framework.as_deref(), Some("compose"));
        let android = run("import android.content.Context\n");
        assert_eq!(android.graph.framework.as_deref(), Some("android"));
    }

    #[test]
    fn syntax_error_is_a_warning_not_an_error() {
        let a = run("class A {\n  fun (\n");
        assert_syntax_error_warns(&a);
    }

    #[test]
    fn gradle_script_is_marked() {
        let a = KotlinFrontend::with_defaults()
            .analyze(&SourceFile::new(
                "/p/build.gradle.kts",
                b"plugins { id(\"com.android.application\") }\n".to_vec(),
                None,
            ))
            .unwrap();
        assert_eq!(a.graph.framework.as_deref(), Some("gradle"));
    }
}
