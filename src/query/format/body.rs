//! `--body`: kiválasztott metódusok forrásbeli törzse. Alapból tömör: a metódus fölötti docblock / doc-komment és az
//! üres sorok kimaradnak (a sorszámok a forrásbeliek, a hézag jelzi a kihagyást), a törzsön belüli megjegyzések és az
//! attribútumok (`#[…]`, `@…`) maradnak; a kihagyott docblockot a fejléc jelzi. `--doc`: a docblockkal együtt;
//! `--raw`: a pontos, szűretlen forrás. `--lines a-b` mellett csak a metódus sávba eső sorai (fájl-sorszám szerint).

use crate::query::QueryResult;
use std::fmt::Write as _;

use super::Formatter;
use super::body_filter::{LineKind, LineScanner, Syntax, lead_start};
use super::source::{numbered, numbered_line, source_lines};
use super::top_level;

/// A `--body` nézete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BodyMode {
    /// Tömör (alapértelmezett): docblock és üres sorok nélkül; a törzsön belüli megjegyzések maradnak.
    #[default]
    Compact,
    /// Mint a tömör, plusz a metódus fölötti docblock / doc-kommentek (fejléc-megjegyzés nélkül).
    Doc,
    /// A pontos forrás (docblockkal, üres és megjegyzés-sorokkal).
    Raw,
}

#[derive(Default)]
pub struct Body {
    pub mode: BodyMode,
    /// `--lines a-b` a metódus mellett: csak a sávba eső (fájl-)sorok; a fejléc jelzi.
    pub range: Option<(u32, u32)>,
}

impl Body {
    /// A sáv a fejléc végére: `  · lines 12-20`.
    fn range_note(&self) -> String {
        match self.range {
            Some((first, u32::MAX)) => format!("  · lines {first}-"),
            Some((first, last)) if first == last => format!("  · line {first}"),
            Some((first, last)) => format!("  · lines {first}-{last}"),
            None => String::new(),
        }
    }

    fn in_range(&self, number: u32) -> bool {
        self.range
            .is_none_or(|(first, last)| (first..=last).contains(&number))
    }

    /// A kért sáv szövege a javaslathoz: `120-140`, `120` vagy `120-`.
    fn range_text(&self) -> String {
        match self.range {
            Some((first, u32::MAX)) => format!("{first}-"),
            Some((first, last)) if first == last => first.to_string(),
            Some((first, last)) => format!("{first}-{last}"),
            None => String::new(),
        }
    }

    /// A sorszámozott szövegből a sávba eső sorok (a sorszám nélküli sorok maradnak); üresen a sávon kívüliség
    /// jelzése, egy sorban a működő hívással (a metódus nélkül a sáv a fájlé). `who`: `Osztály::metódus`, `file`: a
    /// fájl útja a CLI-javaslathoz.
    fn clip(
        &self,
        text: &str,
        span: (u32, u32),
        who: &str,
        file: &str,
        lang: crate::i18n::Lang,
    ) -> String {
        let (first, end) = span;
        if self.range.is_none() {
            return text.to_owned();
        }
        let kept: String = text
            .split_inclusive('\n')
            .filter(|line| {
                line.trim_start()
                    .split(' ')
                    .next()
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_none_or(|n| self.in_range(n))
            })
            .collect();
        if kept.trim().is_empty() {
            let range = self.range_text();
            // MCP-ben az eszköz-hívás, a CLI-ben a parancs (a fájl-sáv metódus nélkül)
            let call = if crate::mcp::serving() {
                format!("method_body {{path, lines: \"{range}\"}}")
            } else {
                format!("callgraph {file} --lines {range}")
            };
            return crate::tfl!(
                lang,
                "(lines {range} are outside {who} (L{first}-{end}); for a file range drop the method: {call})\n",
                "(a(z) {range} sorok kívül esnek a(z) {who} metóduson (L{first}-{end}); fájl-sávhoz hagyd el a metódust: {call})\n"
            );
        }
        kept
    }
}

impl Formatter for Body {
    fn format(&self, rows: &[QueryResult], lang: crate::i18n::Lang) -> String {
        let mut out = String::new();
        for row in rows {
            let lines = source_lines(row);
            let syntax = Syntax::for_path(&row.graph.file);
            let methods = row.methods.as_ref().map_or_else(
                || {
                    row.graph
                        .methods
                        .iter()
                        .filter(|m| {
                            row.graph
                                .closure_of(m.container.as_deref(), &m.name)
                                .is_none()
                        })
                        .collect::<Vec<_>>()
                },
                |selected| {
                    row.graph
                        .methods
                        .iter()
                        .filter(|m| selected.contains(&m.name))
                        .collect()
                },
            );
            for method in methods {
                // `__top__` / `__module__` pszeudo-metódus: a top-level sávok (a köztük lévő hézag látszik a számokon)
                if top_level::is_top(method) {
                    let ranges = top_level::ranges(&row.graph, &lines);
                    write!(
                        out,
                        "== {}  <file>::{}  {}{}{}",
                        row.graph.file,
                        method.name,
                        top_level::range_label(&ranges),
                        self.range_note(),
                        crate::io::protect_mark(&row.graph.file)
                    )
                    .unwrap();
                    out.push('\n');
                    crate::notes::body_lines(&mut out, &row.notes, None, &method.name);
                    for (first, last) in ranges {
                        for number in first..=last {
                            let Some(line) = lines.get(number as usize - 1) else {
                                break;
                            };
                            // az üres sorok kimaradnak (mint a tömör törzsnél); `--raw`: minden sor
                            if (self.mode != BodyMode::Raw && line.trim().is_empty())
                                || !self.in_range(number)
                            {
                                continue;
                            }
                            out.push_str(&numbered_line(number, line));
                        }
                    }
                    out.push('\n');
                    continue;
                }
                let end = method.end_line.unwrap_or(method.line);
                let container = method.container.as_deref().unwrap_or("<file>");
                let span = MethodSpan {
                    line: method.line,
                    end,
                    has_doc: method.doc.is_some(),
                };
                let source = method_source(&lines, syntax, span, self.mode);
                let parens = super::outline::parens(method);
                write!(
                    out,
                    "== {}  {container}::{}{parens}  L{}-{end}{}{}",
                    row.graph.file,
                    method.name,
                    method.line,
                    self.range_note(),
                    crate::io::protect_mark(&row.graph.file)
                )
                .unwrap();
                if let Some((first, last)) = source.omitted_doc {
                    out.push_str(&omitted_doc_note(lang, first, last));
                }
                out.push('\n');
                crate::notes::body_lines(
                    &mut out,
                    &row.notes,
                    method.container.as_deref(),
                    &method.name,
                );
                let who = method.container.as_deref().map_or_else(
                    || method.name.clone(),
                    |owner| format!("{owner}::{}", method.name),
                );
                out.push_str(&self.clip(
                    &source.text,
                    (method.line, end),
                    &who,
                    &row.graph.file,
                    lang,
                ));
                out.push('\n');
            }
        }
        out
    }
}

/// Egy metódus helye a forrásban.
#[derive(Debug, Clone, Copy)]
pub(super) struct MethodSpan {
    pub line: u32,
    pub end: u32,
    pub has_doc: bool,
}

/// A fejléc végére: a tömör nézet kihagyta a metódus fölötti docblockot (`--doc` hozza vissza).
fn omitted_doc_note(lang: crate::i18n::Lang, first: u32, last: u32) -> String {
    let lines = if first == last {
        format!("L{first}")
    } else {
        format!("L{first}-{last}")
    };
    ltf!(
        lang,
        " (docblock {lines} omitted: --doc)",
        " (docblock {lines} kihagyva: --doc)"
    )
}

/// Egy metódus megjelenített forrása.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct MethodSource {
    /// A számozott sorok.
    pub text: String,
    /// A tömör nézetben kihagyott, metódus fölötti docblock / doc-komment sorok első és utolsó sora.
    pub omitted_doc: Option<(u32, u32)>,
}

/// A metódus számozott forrássorai a nézet szerint; ismeretlen nyelvnél szűrés nélkül (a docblocktól).
/// Tömör nézetben csak a metódus fölötti megjegyzések és az üres sorok esnek ki; a törzsbeliek maradnak.
pub(super) fn method_source(
    lines: &[String],
    syntax: Option<Syntax>,
    span: MethodSpan,
    mode: BodyMode,
) -> MethodSource {
    let Some(syntax) = syntax else {
        return MethodSource {
            text: numbered(lines, doc_start(lines, span.line, span.has_doc), span.end),
            omitted_doc: None,
        };
    };
    let start = lead_start(lines, span.line, syntax, span.has_doc);
    if mode == BodyMode::Raw {
        return MethodSource {
            text: numbered(lines, start, span.end),
            omitted_doc: None,
        };
    }
    let mut scanner = LineScanner::new(syntax);
    let mut source = MethodSource::default();
    for number in start..=span.end {
        let Some(line) = lines.get(number.saturating_sub(1) as usize) else {
            break;
        };
        let kind = scanner.classify(line);
        if mode == BodyMode::Compact && number < span.line && kind == LineKind::Comment {
            let first = source.omitted_doc.map_or(number, |(first, _)| first);
            source.omitted_doc = Some((first, number));
        } else if kind != LineKind::Blank {
            source.text.push_str(&numbered_line(number, line));
        }
    }
    source
}

/// A régi, nyelvfüggetlen docblock-kezdet (a `/**` sora), a szűrés nélküli nyelvekhez.
fn doc_start(lines: &[String], method_line: u32, has_doc: bool) -> u32 {
    if !has_doc || method_line <= 1 {
        return method_line;
    }
    let mut cursor = method_line.saturating_sub(1) as usize;
    while cursor > 0
        && lines
            .get(cursor - 1)
            .is_some_and(|line| line.trim().is_empty())
    {
        cursor -= 1;
    }
    while cursor > 0 {
        if lines[cursor - 1].contains("/**") {
            return cursor as u32;
        }
        cursor -= 1;
    }
    method_line
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHP: &str = "<?php\nclass A\n{\n    /**\n     * Runs it.\n     */\n    #[Route('/run')]\n    public function run(): string\n    {\n        // step one\n        $a = 1; // trailing\n\n        $sql = \"SELECT 1\n-- not dropped\n// not dropped either\n\";\n        # hash comment\n        return $sql;\n    }\n}\n";

    fn lines(source: &str) -> Vec<String> {
        source.lines().map(str::to_owned).collect()
    }

    fn source(source: &str, path: &str, span: MethodSpan, mode: BodyMode) -> MethodSource {
        method_source(&lines(source), Syntax::for_path(path), span, mode)
    }

    fn render(text: &str, path: &str, span: MethodSpan, mode: BodyMode) -> String {
        source(text, path, span, mode).text
    }

    const RUN: MethodSpan = MethodSpan {
        line: 7,
        end: 19,
        has_doc: true,
    };

    #[test]
    fn compact_drops_docblock_and_blank_lines_keeps_body_comments_and_numbers() {
        let compact = source(PHP, "A.php", RUN, BodyMode::Compact);
        assert_eq!(
            compact.text,
            "     7      #[Route('/run')]\n     8      public function run(): string\n     9      {\n    10          // step one\n    11          $a = 1; // trailing\n    13          $sql = \"SELECT 1\n    14  -- not dropped\n    15  // not dropped either\n    16  \";\n    17          # hash comment\n    18          return $sql;\n    19      }\n"
        );
        assert_eq!(compact.omitted_doc, Some((4, 6)));
    }

    #[test]
    fn a_line_range_keeps_only_the_methods_lines_inside_it() {
        let text = source(PHP, "A.php", RUN, BodyMode::Compact).text;
        let body = Body {
            mode: BodyMode::Compact,
            range: Some((10, 11)),
        };
        assert_eq!(
            body.clip(&text, (7, 19), "A::run", "A.php", crate::i18n::Lang::En),
            "    10          // step one\n    11          $a = 1; // trailing\n"
        );
        assert_eq!(body.range_note(), "  · lines 10-11");
        let outside = Body {
            mode: BodyMode::Compact,
            range: Some((40, 50)),
        };
        assert_eq!(
            outside.clip(&text, (7, 19), "A::run", "A.php", crate::i18n::Lang::En),
            "(lines 40-50 are outside A::run (L7-19); for a file range drop the method: callgraph A.php --lines 40-50)\n"
        );
        assert_eq!(
            Body::default().clip(&text, (7, 19), "A::run", "A.php", crate::i18n::Lang::En),
            text
        );
    }

    #[test]
    fn doc_adds_the_docblock_raw_is_the_exact_source() {
        let doc = source(PHP, "A.php", RUN, BodyMode::Doc);
        assert!(
            doc.text.starts_with(
                "     4      /**\n     5       * Runs it.\n     6       */\n     7      #[Route"
            ),
            "{doc:?}"
        );
        assert!(
            doc.text.contains("    10          // step one\n"),
            "{doc:?}"
        );
        assert!(!doc.text.contains("\n    12  \n"), "{doc:?}");
        assert_eq!(doc.omitted_doc, None);
        let raw = source(PHP, "A.php", RUN, BodyMode::Raw);
        assert_eq!(raw.text.lines().count(), 16, "{raw:?}");
        assert!(
            raw.text.contains("    10          // step one\n"),
            "{raw:?}"
        );
        assert!(raw.text.contains("\n    12  \n"), "{raw:?}");
        assert_eq!(raw.omitted_doc, None);
    }

    #[test]
    fn rust_keeps_attributes_and_body_comments_drops_doc_comments() {
        let text = "/// Adds.\n#[inline]\n/// More doc.\npub fn add(a: u8) -> u8 {\n    // why\n    a + 1\n}\n";
        let span = MethodSpan {
            line: 4,
            end: 7,
            has_doc: true,
        };
        let compact = source(text, "src/lib.rs", span, BodyMode::Compact);
        assert_eq!(
            compact.text,
            "     2  #[inline]\n     4  pub fn add(a: u8) -> u8 {\n     5      // why\n     6      a + 1\n     7  }\n"
        );
        assert_eq!(compact.omitted_doc, Some((1, 3)));
        assert!(
            render(text, "src/lib.rs", span, BodyMode::Doc)
                .starts_with("     1  /// Adds.\n     2  #[inline]\n     3  /// More doc.\n")
        );
    }

    #[test]
    fn block_comments_inside_the_body_are_kept() {
        let text =
            "/** Doc. */\nfunction f() {\n  /* block\n     comment */\n\n  return 1; // why\n}\n";
        let span = MethodSpan {
            line: 2,
            end: 7,
            has_doc: true,
        };
        let compact = source(text, "a.ts", span, BodyMode::Compact);
        assert_eq!(
            compact.text,
            "     2  function f() {\n     3    /* block\n     4       comment */\n     6    return 1; // why\n     7  }\n"
        );
        assert_eq!(compact.omitted_doc, Some((1, 1)));
    }

    #[test]
    fn no_docblock_means_no_omission_note() {
        let text = "fn add(a: u8) -> u8 {\n    // why\n    a + 1\n}\n";
        let span = MethodSpan {
            line: 1,
            end: 4,
            has_doc: false,
        };
        let compact = source(text, "src/lib.rs", span, BodyMode::Compact);
        assert_eq!(compact.omitted_doc, None);
        assert!(compact.text.contains("     2      // why\n"), "{compact:?}");
    }

    #[test]
    fn omission_note_follows_the_language() {
        use crate::i18n::Lang;
        assert_eq!(
            omitted_doc_note(Lang::En, 112, 119),
            " (docblock L112-119 omitted: --doc)"
        );
        assert_eq!(
            omitted_doc_note(Lang::Hu, 28, 28),
            " (docblock L28 kihagyva: --doc)"
        );
    }

    #[test]
    fn unknown_language_is_not_filtered() {
        let source = "/** Doc */\nfoo {\n  // x\n}\n";
        let span = MethodSpan {
            line: 2,
            end: 4,
            has_doc: true,
        };
        assert_eq!(
            render(source, "a.scss", span, BodyMode::Compact),
            "     1  /** Doc */\n     2  foo {\n     3    // x\n     4  }\n"
        );
    }
}
