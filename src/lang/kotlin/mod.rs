//! Kotlin frontend (Android / Jetpack Compose-tudatos): tree-sitter-kotlin-ng parser (Adapter), Visitor a közös
//! fájlgráfba, hívás-kategorizálás a `core::Chain`-en. Leképezés a Swift-frontend mintájára.

mod categorize;
mod frontend;
mod known;
mod parser;
mod visitor;

pub use frontend::KotlinFrontend;

/// A property egyedi gettere (`val x: Int get() = …`) metódusként ezzel a `kind`-dal: a vázlat `x: Int … [get]`
/// alakban mutatja, így nem keveredik egy azonos nevű `fun x()`-szel.
pub(crate) const GETTER_KIND: &str = "get";
