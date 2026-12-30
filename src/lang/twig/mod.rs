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

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::core::SourceFile;
use crate::error::Result;
use crate::lang::blade::ViewRef;
use crate::lang::{Analysis, Language, LanguageFrontend, LanguageRole};
use crate::model::FileGraph;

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

/// Egy sablon öröklési szempontból: a saját blokkjai, a `use`-olt sablonok és a szülő.
struct Shape {
    blocks: Vec<String>,
    uses: Vec<String>,
    parent: Option<String>,
}

impl Shape {
    fn of(graph: &FileGraph) -> Self {
        Self {
            blocks: graph
                .methods
                .iter()
                .filter(|m| m.kind.as_deref() == Some(BLOCK_KIND))
                .map(|m| m.name.clone())
                .collect(),
            uses: graph
                .calls
                .iter()
                .filter(|c| c.kind == "use" && c.category == "view_use")
                .map(|c| c.target.clone())
                .collect(),
            parent: graph
                .containers
                .first()
                .and_then(|c| c.extends.as_ref())
                .and_then(|e| e.first().cloned()),
        }
    }

    /// A `name` sablon a `from` sablon projektjéből, ha megvan.
    fn load(name: &str, from: &Path) -> Option<Self> {
        let path = view::existing_file(name, &from.to_string_lossy())?;
        let text = std::fs::read(&path).ok()?;
        Some(Self::of(&build::build(
            &path.to_string_lossy(),
            &String::from_utf8_lossy(&text),
        )))
    }
}

/// A `name`-től felfelé (saját, `use`, szülő) az első sablon, amely a `block`-ot definiálja; a `seen` a ciklusok ellen.
fn definer(
    name: &str,
    block: &str,
    from: &Path,
    own: (&str, &Shape),
    seen: &mut HashSet<String>,
) -> Option<String> {
    if !seen.insert(name.to_owned()) {
        return None;
    }
    let loaded;
    let shape = if name == own.0 {
        own.1
    } else {
        loaded = Shape::load(name, from)?;
        &loaded
    };
    if shape.blocks.iter().any(|b| b == block) {
        return Some(name.to_owned());
    }
    shape
        .uses
        .iter()
        .chain(&shape.parent)
        .find_map(|next| definer(next, block, from, own, seen))
}

/// A `parent()` / `block('x')` célja a blokkot ténylegesen definiáló legközelebbi sablon; ha egy sem definiálja, a
/// hívás feloldatlan marad. Kéréskor fut: a tárolt gráf a közvetlen szülőt őrzi, így a szülő módosítása nem avítja el.
pub(crate) fn settle(graph: &mut FileGraph, path: &Path) {
    let inherited = |c: &crate::model::Call| {
        c.category == "internal_helper"
            && c.kind == "func_call"
            && (c.target == "parent" || c.target == "block")
            && c.resolved.is_some()
    };
    if !graph.calls.iter().any(inherited) {
        return;
    }
    let Some(name) = graph.containers.first().map(|c| c.name.clone()) else {
        return;
    };
    let own = Shape::of(graph);
    for call in graph.calls.iter_mut().filter(|c| inherited(c)) {
        let Some((template, block)) = call.resolved.as_deref().and_then(|r| r.rsplit_once("::"))
        else {
            continue;
        };
        let mut seen = HashSet::new();
        let found = if call.target == "parent" {
            // a saját fájl blokkja nem a `parent()` célja
            seen.insert(name.clone());
            own.uses
                .iter()
                .map(String::as_str)
                .chain([template])
                .find_map(|start| definer(start, block, path, (&name, &own), &mut seen))
        } else {
            definer(template, block, path, (&name, &own), &mut seen)
        };
        call.resolved = found.map(|at| format!("{at}::{block}"));
    }
}
