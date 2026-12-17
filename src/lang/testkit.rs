//! Közös teszt-segédek a nyelv-modulok tesztjeihez (csak `cfg(test)`).

use crate::core::SourceFile;
use crate::lang::Language;
use crate::model::{Call, FileGraph, Method};

/// A forrás elemzése egy tetszőleges nyelvvel; a gráfot adja vissza.
pub(crate) fn graph(lang: &dyn Language, path: &str, text: &str) -> FileGraph {
    lang.analyze(&SourceFile::new(path, text.as_bytes().to_vec(), None))
        .unwrap()
        .graph
}

/// Az adott tárolóban (osztály / típus) lévő metódus; hiányában pánik.
pub(crate) fn method_in<'g>(g: &'g FileGraph, container: &str, name: &str) -> &'g Method {
    g.methods
        .iter()
        .find(|m| m.name == name && m.container.as_deref() == Some(container))
        .unwrap_or_else(|| panic!("no method {container}.{name}: {:?}", g.methods))
}

/// A név szerinti első metódus (tároló nélkül); hiányában pánik.
pub(crate) fn method<'g>(g: &'g FileGraph, name: &str) -> &'g Method {
    g.methods
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("no method {name}: {:?}", g.methods))
}

/// A cél szerinti első hívás; hiányában pánik.
pub(crate) fn call<'g>(g: &'g FileGraph, target: &str) -> &'g Call {
    g.calls
        .iter()
        .find(|c| c.target == target)
        .unwrap_or_else(|| panic!("no call {target}: {:?}", g.calls))
}
