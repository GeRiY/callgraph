//! A lekérdezés során beolvasott, szintaktikai hibás fájlok gyűjtése a kimenet záró `⚠` sorához: a `--grep` a
//! szűrés után csak a találatokat adja vissza, a hibás (esetleg ezért találat nélküli) fájlokat viszont itt is
//! számon tartjuk, hogy a „nincs hívó” ne tűnjön biztosnak.

use std::path::Path;
use std::sync::PoisonError;

use super::QueryEngine;
use crate::error::Result;
use crate::model::FileGraph;
use crate::query::SelectorSet;

impl QueryEngine {
    /// Az eddigi lekérdezésekben beolvasott, szintaktikai hibás fájlok (gyökérhez relatív út, az első hiba sora), a
    /// beolvasás sorrendjében; a záró sorhoz: `crate::query::format::parse_trailer`.
    pub fn parse_issues(&self) -> Vec<(String, u32)> {
        self.parse_issues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The `⚠ no such method` lines of partly satisfied method selections (the found methods are still shown).
    pub fn warnings(&self) -> Vec<String> {
        self.warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A hatókör ellenőrzése a sorok nélkül (a projekt-szintű gráf-nézetekhez: `arch`, `unused`, mappa-`hotspots`):
    /// ugyanazok a hibák (nem létező / kizárt / bináris fájl) és ugyanaz a hibás-fájl gyűjtés (`parse_issues`), mint
    /// a `query`-nél, de a fájlok gráfja nem másolódik (a `use_slim_rows` szerint a szűkített tényekből olvas).
    /// Vissza: ha pontosan egy fájl a hatókör, annak első szintaktikai hiba-sora (a záró sor ismétlés-szűréséhez).
    pub fn check_scope(&self, selectors: &SelectorSet) -> Result<Option<String>> {
        self.with_rows(selectors, |rows| {
            Ok(match rows.as_slice() {
                [(graph, _)] => crate::query::format::parse_error_lines(graph, crate::i18n::lang())
                    .lines()
                    .next()
                    .map(str::to_owned),
                _ => None,
            })
        })
    }

    /// Egy beolvasott fájl feljegyzése, ha szintaktikai hibás (egy fájl egyszer).
    pub(crate) fn note_parse_issue(&self, path: &Path, graph: &FileGraph) {
        let Some(issue) = crate::query::format::parse_issue(&self.root, path, graph) else {
            return;
        };
        let mut issues = self
            .parse_issues
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !issues.iter().any(|(seen, _)| *seen == issue.0) {
            issues.push(issue);
        }
    }
}
