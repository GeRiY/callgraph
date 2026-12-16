//! `Analyzer` (Facade): fájl → `registry.for_path` → `language.analyze` → `FileGraph`. A CLI csak ezt látja.

use std::path::Path;

use crate::core::SourceFile;
use crate::error::{CallgraphError, Result};
use crate::lang::{Analysis, LanguageRegistry};

/// A nyelv-registryre épülő elemző.
pub struct Analyzer {
    registry: LanguageRegistry,
}

impl Analyzer {
    pub fn new(registry: LanguageRegistry) -> Self {
        Self { registry }
    }

    /// Az alapértelmezett nyelvekkel (most: PHP).
    pub fn with_defaults() -> Self {
        Self::new(LanguageRegistry::with_defaults())
    }

    /// A folyamatban közös, alapértelmezett elemző (a nyelvek regisztrálása egyszer fut; az elemző állapotmentes,
    /// a szálankénti állapot `thread_local`) — a hosszan futó MCP-szerver kérésenként nem építi újra.
    pub(crate) fn shared() -> &'static Analyzer {
        static SHARED: std::sync::OnceLock<Analyzer> = std::sync::OnceLock::new();
        SHARED.get_or_init(Analyzer::with_defaults)
    }

    pub fn registry(&self) -> &LanguageRegistry {
        &self.registry
    }

    /// Fájl beolvasása és elemzése a kiterjesztése szerinti nyelvvel. Nem támogatott kiterjesztésre és generált
    /// fájlra (`package-lock.json`, `*.min.js`, `*.min.css`) hiba; bináris és minifikált / bundlolt tartalomra
    /// (`filetype::looks_minified`) üres, `binary` jelölésű gráf (a lekérdezések kihagyják, a közvetlenül megadott
    /// fájlnál hibát adnak: `filetype::skipped_content_error`).
    pub fn analyze_path(&self, path: &Path) -> Result<Analysis> {
        let (analysis, _) = self.analyze_with_source(path)?;
        Ok(analysis)
    }

    /// Mint az `analyze_path`, a beolvasott forrással együtt (`SourceFile::text`: az elemzett, UTF-8-ra dekódolt
    /// bájtok): a projekt-gráf a hívás-sorokat ugyanebből a szövegből veszi, a fájl újraolvasása nélkül.
    pub(crate) fn analyze_with_source(&self, path: &Path) -> Result<(Analysis, SourceFile)> {
        let language = self
            .registry
            .for_path(path)
            .ok_or_else(|| CallgraphError::Unsupported(path.to_path_buf()))?;
        if crate::lang::filetype::is_generated(path) {
            return Err(CallgraphError::Generated(path.to_path_buf()));
        }
        let source = SourceFile::read(path)?;
        if crate::lang::filetype::looks_binary(&source.text)
            || crate::lang::filetype::looks_minified(path, &source.text)
        {
            let mut builder = crate::model::FileGraphBuilder::new(source.path_string());
            builder.binary(true);
            let analysis = Analysis {
                graph: builder.build(),
                warnings: Vec::new(),
            };
            return Ok((analysis, source));
        }
        // egy nyelvi elemző hibája (pánik) egyetlen fájlt érintsen: a projekt-szintű nézetek a többi fájllal mennek
        // tovább (a fájl kimarad), a közvetlenül kért fájl hibát ad — a teljes parancs nem omlik össze
        let run = std::panic::AssertUnwindSafe(|| language.analyze(&source));
        let Ok(result) = std::panic::catch_unwind(run) else {
            return Err(CallgraphError::Unsupported(path.to_path_buf()));
        };
        Ok((result?, source))
    }

    /// Memóriabeli szöveg elemzése a `path` kiterjesztése szerinti nyelvvel (a fájl nem kell, hogy létezzen): a
    /// `modify` ezzel kapja a látott és az új szöveg gráfját (címek, szintaxis-őr). Nem támogatott nyelvre vagy
    /// elemző-hibára `None`.
    pub(crate) fn analyze_text(&self, path: &Path, text: &str) -> Option<Analysis> {
        let language = self.registry.for_path(path)?;
        let source = SourceFile::new(path, text.as_bytes().to_vec(), None);
        let run = std::panic::AssertUnwindSafe(|| language.analyze(&source));
        std::panic::catch_unwind(run).ok()?.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_extension_is_an_error() {
        let err = Analyzer::with_defaults()
            .analyze_path(Path::new("a.unknown"))
            .unwrap_err();
        assert!(matches!(err, CallgraphError::Unsupported(_)));
    }

    #[test]
    fn missing_php_file_is_read_error() {
        let err = Analyzer::with_defaults()
            .analyze_path(Path::new("/nincs/ilyen.php"))
            .unwrap_err();
        assert!(matches!(err, CallgraphError::Read { .. }));
    }
}
