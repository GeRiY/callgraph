//! `--lines`: a forrás nyers, számozott sorai.

use crate::query::QueryResult;
use std::fmt::Write as _;

use super::Formatter;
use super::source::{numbered, source_lines};

pub struct Lines {
    pub range: (u32, u32),
}

impl Formatter for Lines {
    fn format(&self, rows: &[QueryResult], _lang: crate::i18n::Lang) -> String {
        let mut out = String::new();
        for row in rows {
            let source = source_lines(row);
            // `a-` (nyitott vég): a fájl utolsó sorára vágva; a megadott végpont változatlan
            let (start, mut end) = self.range;
            if end == u32::MAX {
                end = u32::try_from(source.len()).unwrap_or(u32::MAX).max(start);
            }
            writeln!(
                out,
                "FILE  {}  L{}-{}{}",
                row.graph.file,
                start,
                end,
                crate::io::protect_mark(&row.graph.file)
            )
            .unwrap();
            out.push_str(&numbered(&source, start, end));
        }
        out
    }
}
