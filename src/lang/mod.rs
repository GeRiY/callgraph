//! Nyelv-réteg: a `Language` trait-család, a registry és a nyelv-modulok (`php`, később több).

mod backend;
pub mod blade;
pub mod css;
mod document;
pub mod filetype;
mod frontend;
pub mod go;
pub mod html;
pub mod js;
pub mod json;
pub mod kotlin;
mod language;
pub mod markdown;
pub mod php;
pub mod python;
mod registry;
pub mod rs;
pub mod scss;
pub(crate) mod stylesheet;
pub mod swift;
#[cfg(test)]
pub(crate) mod testkit;
pub(crate) mod treesitter;
mod treesitter_frontend;
pub mod twig;

pub use backend::LanguageBackend;
pub use document::LanguageDocument;
pub use frontend::LanguageFrontend;
pub use language::{Analysis, Language, LanguageRole};
pub use registry::LanguageRegistry;
