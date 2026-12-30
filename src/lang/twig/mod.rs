//! Twig-frontend (`.twig`, `.html.twig` …): a sablon-nyelv saját kis szkennerrel, a Blade mintájára. Fájlonként egy
//! `view` container (neve a `templates/`-hez relatív út), a `block` / `macro` metódusként, a sablon-hivatkozások és a
//! makróhívások hívásként, a `for` / `if` vezérlési ágként, a `set` és a kiolvasott változók property-ként, a
//! literálok és a HTML szövege `strings`-ként. A Symfony-bekötés (route, controller → sablon, fordítás) nincs benne.
//! Nem teljes Twig-fordító: a hibás sablon is elkészül, ami nem ismerhető fel, kimarad.

mod build;
mod scan;
mod view;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use crate::core::SourceFile;
use crate::error::Result;
use crate::lang::blade::ViewRef;
use crate::lang::{Analysis, Language, LanguageFrontend, LanguageRole};

pub use build::{BLOCK_KIND, MACRO_KIND, TEMPLATE_KIND};
pub(crate) use view::view_name;

/// A `.twig` fájlok nyelve.
#[derive(Debug, Default, Clone, Copy)]
pub struct TwigFrontend;

impl TwigFrontend {
    /// Alapértelmezett összeállítás.
    pub fn with_defaults() -> Self {
        Self
    }
}

impl Language for TwigFrontend {
    fn id(&self) -> &'static str {
        "twig"
    }
    fn role(&self) -> LanguageRole {
        LanguageRole::Frontend
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["twig"]
    }

    fn analyze(&self, file: &SourceFile) -> Result<Analysis> {
        let text = String::from_utf8_lossy(&file.text);
        Ok(Analysis {
            graph: build::build(&file.path_string(), &text),
            warnings: Vec::new(),
        })
    }
}

impl LanguageFrontend for TwigFrontend {
    /// A sablonnév (`base.html.twig`) fájlja a hivatkozó fájl projektjében, ha létezik.
    fn resolve_module(&self, spec: &str, from: &Path) -> Option<PathBuf> {
        view::existing_file(spec, &from.to_string_lossy())
    }
}

/// Ezek a hívás-fajták jelentenek sablon-hivatkozást (a „ki használja ezt a sablont”-hoz).
const REFERENCE_KINDS: [&str; 7] = [
    "extends", "include", "embed", "use", "import", "from", "source",
];

/// A sablon hivatkozásai más sablonokra: a hivatkozott sablon neve, a sor és a fajta.
pub(crate) fn view_refs(path: &str, text: &str) -> Vec<ViewRef> {
    build::build(path, text)
        .calls
        .into_iter()
        .filter(|call| call.category == "view_use")
        .filter_map(|call| {
            let how = REFERENCE_KINDS
                .iter()
                .copied()
                .find(|kind| *kind == call.kind)?;
            Some(ViewRef {
                view: call.target,
                line: call.line,
                how,
            })
        })
        .collect()
}

/// A sablon blokkjainak nevei (az `overrides` sorhoz) és a szülő-sablon neve.
pub(crate) fn blocks_of(path: &str, text: &str) -> (Option<String>, Vec<String>) {
    let graph = build::build(path, text);
    let parent = graph
        .containers
        .first()
        .and_then(|c| c.extends.as_ref())
        .and_then(|e| e.first().cloned());
    let blocks = graph
        .methods
        .into_iter()
        .filter(|m| m.kind.as_deref() == Some(BLOCK_KIND))
        .map(|m| m.name)
        .collect();
    (parent, blocks)
}
