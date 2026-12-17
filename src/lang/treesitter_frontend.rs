//! Közös tree-sitter frontend váz: a Go / Python / Kotlin / Swift frontend struct + impl egyetlen helyen.

/// Egy tree-sitter alapú nyelv frontendjét (struct, `new`, `with_defaults`, `Language`, `LanguageFrontend`) állítja elő.
/// A hívó oldalon importálni kell: `Categorizer`, a parser trait és a parser, a `Path`/`PathBuf`.
macro_rules! tree_sitter_frontend {
    (
        $(#[$meta:meta])*
        $name:ident, $parser_trait:ident, $cat:ty,
        id: $id:literal, language: $lang:literal, extensions: $exts:expr,
        framework: $fw:expr,
        default_parser: $default_parser:expr, default_doc: $ddoc:literal,
        resolve_doc: $rdoc:literal,
        visit: |$p:ident, $c:ident, $s:ident, $b:ident| $visit:expr
    ) => {
        $(#[$meta])*
        pub struct $name {
            parser: Box<dyn $parser_trait>,
            categorizer: $cat,
        }

        impl $name {
            /// Összeállítás a megadott parserrel és kategorizálóval (DI).
            pub(crate) fn new(parser: Box<dyn $parser_trait>, categorizer: $cat) -> Self {
                Self {
                    parser,
                    categorizer,
                }
            }

            #[doc = $ddoc]
            pub fn with_defaults() -> Self {
                Self::new(Box::new($default_parser), <$cat>::default())
            }
        }

        impl $crate::lang::Language for $name {
            fn id(&self) -> &'static str {
                $id
            }

            fn role(&self) -> $crate::lang::LanguageRole {
                $crate::lang::LanguageRole::Frontend
            }

            fn extensions(&self) -> &'static [&'static str] {
                $exts
            }

            fn analyze(
                &self,
                file: &$crate::core::SourceFile,
            ) -> $crate::error::Result<$crate::lang::Analysis> {
                let text = String::from_utf8_lossy(&file.text);
                let mut builder = $crate::model::FileGraphBuilder::new(file.path_string());
                let framework: Option<&str> = $fw;
                if let Some(framework) = framework {
                    builder.framework(Some(framework.to_string()));
                }
                let parsed = self.parser.parse(&text);
                Ok($crate::lang::treesitter::analyze(
                    file,
                    $lang,
                    builder,
                    parsed,
                    |$p, $s, $b| {
                        let $c = &self.categorizer;
                        $visit
                    },
                ))
            }
        }

        impl $crate::lang::LanguageFrontend for $name {
            #[doc = $rdoc]
            fn resolve_module(
                &self,
                _spec: &str,
                _from: &::std::path::Path,
            ) -> Option<::std::path::PathBuf> {
                None
            }
        }
    };
}

pub(crate) use tree_sitter_frontend;

/// A négy frontend közös tesztjei (azonos állítások, nyelvenként más bemenettel).
#[cfg(test)]
pub(crate) mod testing {
    use std::path::Path;

    use crate::lang::{Analysis, Language, LanguageFrontend, LanguageRole};

    /// Azonosító, szerep, kiterjesztések és a feloldhatatlan modul ellenőrzése.
    pub(crate) fn assert_identity<F: Language + LanguageFrontend>(
        f: &F,
        id: &str,
        exts: &[&str],
        spec: &str,
        from: &str,
    ) {
        assert_eq!((f.id(), f.role()), (id, LanguageRole::Frontend));
        assert_eq!(f.extensions(), exts);
        assert!(f.resolve_module(spec, Path::new(from)).is_none());
    }

    /// Szintaxishiba: egy figyelmeztetés, és a gráfban is megjelenik, nem hiba.
    pub(crate) fn assert_syntax_error_warns(a: &Analysis) {
        assert_eq!(a.warnings.len(), 1);
        assert!(!a.graph.parse_errors.is_empty());
    }
}
