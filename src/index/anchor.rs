//! Definícióhoz horgonyzott hívó-keresés (`callgraph callers <fájl>::<metódus>`): a definíció ismert (fajta,
//! konténer, nyelv), ezért a biztos hívók (a típusra / modulra feloldott hívások és az ő hívóik) és a csak név
//! szerint illeszkedők (`?`, a fogadó típusa ismeretlen) külön listát kapnak — az utóbbiból a hívás alakja kiszűri
//! azt, ami ezt a definíciót nem hívhatja (lásd `forms`).

use std::collections::HashSet;

use super::query::{CallerIndex, CallerRow, Uncertain};
use crate::error::Result;
use crate::model::{FileGraph, Method};

/// Egy definíció hívói: a biztosak szintenként (`level`), és a bizonytalanok (mind 1. szintű, `guessed`).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct DefinitionCallers {
    pub certain: Vec<CallerRow>,
    pub uncertain: Vec<CallerRow>,
}

/// A definíció hívó-keresési mintája: `Konténer::név` (a `?::név` név szerint illeszkedik rá); konténer nélkül a
/// név bárhol; konstruktornál maga a típus is (`new X`, `X(…)`); JS / TS / Vue fájlnál a modul-kulcsos cél is
/// (`util.ts::név`, `util.ts::Osztály.név`).
pub(crate) fn definition_pattern(graph: &FileGraph, method: &Method) -> String {
    let name = regex::escape(&method.name);
    let Some(container) = method.container.as_deref() else {
        return format!(r"(^|::|\.|->|\\){name}$");
    };
    let container = regex::escape(container);
    if matches!(method.name.as_str(), "__construct" | "__init__") {
        return format!(r"(^|\W){container}(::{name})?$");
    }
    match graph.module.as_deref() {
        Some(module) => {
            let module = regex::escape(module);
            format!(
                r"(?-i)(^|\W)({container}::{name}|{module}::{name}|{module}::{container}\.{name})$"
            )
        }
        None => format!(r"(?-i)(^|\W){container}::{name}$"),
    }
}

impl CallerIndex {
    /// A `file` fájl `method` definíciójának hívói `depth` szintig. A biztos hívók a meglévő szint-bejárásból
    /// jönnek (a név szerinti egyezések nélkül); a bizonytalanok a definíció nyelvcsaládjának név szerinti
    /// egyezései, a biztosak és a definíció saját (rekurzív) hívása nélkül.
    pub(crate) fn definition_callers(
        &self,
        file: &str,
        graph: &FileGraph,
        method: &Method,
        depth: usize,
    ) -> Result<DefinitionCallers> {
        let pattern = definition_pattern(graph, method);
        let own = |row: &CallerRow| {
            row.file == file && row.caller == method.name && row.container == method.container
        };
        let mut certain = self.callers_filtered(&pattern, depth, false, Uncertain::Drop)?;
        certain.retain(|row| !(row.level == 1 && own(row)));
        let uncertain = {
            let seen: HashSet<(&str, u32)> = certain
                .iter()
                .filter(|row| row.level == 1)
                .map(|row| (row.file.as_str(), row.line))
                .collect();
            self.name_matches(&pattern, &method.name, file)
                .into_iter()
                .filter(|row| !own(row) && !seen.contains(&(row.file.as_str(), row.line)))
                .collect()
        };
        Ok(DefinitionCallers { certain, uncertain })
    }
}
