//! Egyfájlos metódus-mérőszámok: hossz (sor), ágak (`cc`, a vezérlési tényekből) és a legmélyebb beágyazás
//! (`depth`). A mélység render-időben, a forrásból számolódik (nincs tárolt tény, nincs formátumváltás): a
//! blokk-nyitó `{` mélysége a metódus saját törzséhez képest — `if` / ciklus / `switch` / `match` / closure
//! egyaránt egy szint —, Pythonban a `:`-ra végződő fejsorok behúzás-verme. Becslés: az objektum- / tömb-literál
//! `{`-je (`= {`, `({`, `, {`, `: {`, `return {`) nem számít, a Rust struct-literál igen.

use std::fmt::Write as _;
use std::path::Path;

use crate::i18n::Lang;
use crate::model::{FileGraph, Method};

/// A summary metódus-listájának hossza (a többi `… +N`).
const TOP: usize = 15;

/// Kód-fájl-e (a dokumentum, stíluslap, sablon metrikája értelmetlen), és milyen lexikai szabállyal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Syntax {
    /// `{ … }` blokkok; `'` szöveg-határoló (PHP, JS/TS, Swift…).
    Braces,
    /// `{ … }` blokkok; `'` karakter-literál vagy élettartam (Rust, Go).
    BracesChar,
    /// Behúzás (Python).
    Indent,
}

fn syntax(file: &str) -> Option<Syntax> {
    let ext = Path::new(file)
        .extension()?
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "php" | "phtml" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue"
        | "swift" | "kt" | "kts" | "java" => Some(Syntax::Braces),
        "rs" | "go" => Some(Syntax::BracesChar),
        "py" => Some(Syntax::Indent),
        _ => None,
    }
}

/// Ál-metódus (a fájl felső szintű kódja, a Vue `<template>`): nincs saját mérőszáma.
fn is_pseudo(m: &Method) -> bool {
    matches!(m.kind.as_deref(), Some("top-level" | "template"))
}

/// A fájl forrása a mélységhez (a lekérdezés abszolút útja); olvashatatlan fájlnál `None` (a mélység elmarad).
pub(super) fn read_source(file: &str) -> Option<String> {
    std::fs::read_to_string(file).ok()
}

/// A metódus legmélyebb beágyazása (`0`: egyenes kód); nem kód-fájlnál vagy ál-metódusnál `None`.
pub(super) fn method_depth(file: &str, source: &str, m: &Method) -> Option<usize> {
    let syntax = syntax(file)?;
    if is_pseudo(m) {
        return None;
    }
    let (start, end) = (
        m.line.max(1) as usize,
        m.end_line.unwrap_or(m.line) as usize,
    );
    let text: Vec<&str> = source
        .lines()
        .skip(start - 1)
        .take(end.saturating_sub(start) + 1)
        .collect();
    Some(match syntax {
        Syntax::Indent => indent_depth(&text),
        Syntax::Braces => brace_depth(&text, false, crate::lang::filetype::is_php_path(file)),
        Syntax::BracesChar => brace_depth(&text, true, false),
    })
}

/// Python: a fejsorok (`def`, `if`, `for` … `:`-tal a végén) behúzás-verme; a `def` maga az első szint.
fn indent_depth(lines: &[&str]) -> usize {
    let mut stack: Vec<usize> = Vec::new();
    let mut max = 0;
    for line in lines {
        let code = line.split(" #").next().unwrap_or(line).trim_end();
        let trimmed = code.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent: usize = code
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        while stack.last().is_some_and(|&top| top >= indent) {
            stack.pop();
        }
        max = max.max(stack.len());
        if trimmed.ends_with(':') {
            stack.push(indent);
        }
    }
    max.saturating_sub(1)
}

/// Lexikai állapot a kapcsos zárójelek számolásához.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Code,
    LineComment,
    BlockComment,
    Str(char),
}

/// `{ … }` nyelvek: a blokk-nyitó `{`-k verme (szöveg és megjegyzés kihagyva); a metódus törzse az első szint.
/// `char_quote`: a `'` karakter-literál / élettartam (Rust, Go); `hash_comment`: a `#` sorvégi megjegyzés (PHP,
/// a `#[` attribútum kivételével).
fn brace_depth(lines: &[&str], char_quote: bool, hash_comment: bool) -> usize {
    let text = lines.join("\n");
    let chars: Vec<char> = text.chars().collect();
    let mut state = State::Code;
    // a nyitott `{`-k: blokk-e (az objektum-literál nem)
    let mut stack: Vec<bool> = Vec::new();
    let (mut blocks, mut max) = (0usize, 0usize);
    // az utolsó jelentős (nem üres, nem megjegyzés) kód-karakter és az előtte álló szó
    let mut prev: Option<char> = None;
    let mut word = String::new();
    let mut last_word = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match state {
            State::LineComment => {
                if c == '\n' {
                    state = State::Code;
                }
            }
            State::BlockComment => {
                if c == '*' && next == Some('/') {
                    state = State::Code;
                    i += 1;
                }
            }
            State::Str(q) => {
                if c == '\\' {
                    i += 1;
                } else if c == q {
                    state = State::Code;
                    prev = Some(c);
                }
            }
            State::Code => {
                if c.is_alphanumeric() || c == '_' || c == '$' {
                    word.push(c);
                    i += 1;
                    continue;
                }
                if !word.is_empty() {
                    last_word = std::mem::take(&mut word);
                    prev = Some('a');
                }
                match c {
                    '/' if next == Some('/') => state = State::LineComment,
                    '/' if next == Some('*') => {
                        state = State::BlockComment;
                        i += 1;
                    }
                    '#' if hash_comment && next != Some('[') => state = State::LineComment,
                    '"' | '`' => state = State::Str(c),
                    '\'' if !char_quote => state = State::Str(c),
                    '\'' => {
                        // `'x'` / `'\n'`: karakter-literál; különben élettartam (`'a`)
                        if next == Some('\\') {
                            state = State::Str('\'');
                        } else if chars.get(i + 2) == Some(&'\'') {
                            i += 2;
                            prev = Some('\'');
                        }
                    }
                    '{' => {
                        let literal = matches!(prev, Some('=' | '(' | ',' | '[' | ':' | '?'))
                            || (prev == Some('a') && last_word == "return");
                        let block = !literal;
                        stack.push(block);
                        if block {
                            blocks += 1;
                            max = max.max(blocks);
                        }
                        prev = Some(c);
                    }
                    '}' => {
                        if stack.pop() == Some(true) {
                            blocks -= 1;
                        }
                        prev = Some(c);
                    }
                    c if c.is_whitespace() => {}
                    c => prev = Some(c),
                }
            }
        }
        i += 1;
    }
    max.saturating_sub(1)
}

/// Egy metódus vezérlési ágainak száma (a `flow` / `hotspots` `cc`-je).
pub(super) fn branches(g: &FileGraph, m: &Method) -> usize {
    g.control_flow
        .iter()
        .filter(|f| f.caller.as_deref() == Some(m.name.as_str()))
        .filter(|f| f.container.as_deref() == m.container.as_deref())
        .map(|f| f.branches.len())
        .sum()
}

/// Egy metódus sora a summary-blokkban.
struct Row {
    label: String,
    start: u32,
    end: u32,
    len: usize,
    cc: usize,
    depth: Option<usize>,
}

/// Egy fájl summary-jának metódus-blokkja: metódusonként `név  Lx-y  len:N cc:N depth:N`, hossz szerint
/// csökkenő sorrendben, a legnagyobb `TOP` és `… +N`. Nem kód-fájlnál, vagy kettőnél kevesebb metódusnál nincs
/// blokk (egy metódus hossza az outline-ból is látszik).
pub(super) fn block(g: &FileGraph, lang: Lang) -> String {
    if syntax(&g.file).is_none() {
        return String::new();
    }
    let methods: Vec<&Method> = g.methods.iter().filter(|m| !is_pseudo(m)).collect();
    if methods.len() < 2 {
        return String::new();
    }
    let source = read_source(&g.file);
    // több metódusos konténernél a név konténerrel (`Osztály::m`)
    let mut owners: Vec<Option<&str>> = methods.iter().map(|m| m.container.as_deref()).collect();
    owners.sort_unstable();
    owners.dedup();
    let qualified = owners.len() > 1;
    let mut rows: Vec<Row> = methods
        .iter()
        .map(|m| {
            let end = m.end_line.unwrap_or(m.line).max(m.line);
            Row {
                label: match (qualified, m.container.as_deref()) {
                    (true, Some(c)) => format!("{c}::{}", m.name),
                    _ => m.name.clone(),
                },
                start: m.line,
                end,
                len: (end - m.line + 1) as usize,
                cc: branches(g, m),
                depth: source.as_deref().and_then(|s| method_depth(&g.file, s, m)),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.len
            .cmp(&a.len)
            .then(b.cc.cmp(&a.cc))
            .then(a.start.cmp(&b.start))
    });
    let total = rows.len();
    let mut out = lang
        .pick(
            "  methods by length (len = lines, cc = branches, depth = deepest nesting):\n",
            "  metódusok hossz szerint (len = sor, cc = ágak, depth = legmélyebb beágyazás):\n",
        )
        .to_string();
    for row in rows.iter().take(TOP) {
        write!(
            out,
            "  {}  L{}-{}  len:{} cc:{}",
            row.label, row.start, row.end, row.len, row.cc
        )
        .unwrap();
        if let Some(depth) = row.depth {
            write!(out, " depth:{depth}").unwrap();
        }
        out.push('\n');
    }
    if total > TOP {
        writeln!(out, "  … +{}", total - TOP).unwrap();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn braces(src: &str) -> usize {
        brace_depth(&src.lines().collect::<Vec<_>>(), false, true)
    }

    #[test]
    fn brace_depth_counts_blocks_and_closures_not_literals() {
        assert_eq!(braces("function a() {\n  return 1;\n}"), 0);
        assert_eq!(
            braces(
                "function a($x) {\n  if ($x) {\n    foreach ($x as $i) {\n      if ($i) { b(); }\n    }\n  }\n}"
            ),
            3
        );
        // objektum-literál, szöveg, megjegyzés: nem szint
        assert_eq!(
            braces(
                "function a() {\n  const o = { a: { b: 1 } };\n  f({ x: 1 }, [{ y: 2 }]);\n  // {\n  s = \"{{\";\n  return { o };\n}"
            ),
            0
        );
        // closure / nyíl-függvény törzse: szint
        assert_eq!(
            braces("function a() {\n  items.forEach((x) => {\n    if (x) { go(); }\n  });\n}"),
            2
        );
    }

    #[test]
    fn rust_lifetimes_and_char_literals_do_not_open_strings() {
        let src = "fn a<'a>(x: &'a str) -> usize {\n    match x {\n        \"{\" => { 1 }\n        _ => if x == \"'\" { '{' as usize } else { 0 },\n    }\n}";
        assert_eq!(
            brace_depth(&src.lines().collect::<Vec<_>>(), true, false),
            2
        );
    }

    #[test]
    fn a_file_block_sorts_by_length_with_branches_and_depth() {
        use crate::core::SourceFile;
        use crate::lang::LanguageRegistry;
        let dir = std::env::temp_dir().join(format!("cg-summary-metrics-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Big.php");
        let src = "<?php\nclass Big\n{\n    public function a($x)\n    {\n        if ($x) {\n            foreach ($x as $i) {\n                if ($i) { $this->b(); }\n            }\n        }\n        return $x;\n    }\n\n    public function b() { return 1; }\n}\n";
        std::fs::write(&path, src).unwrap();
        let graph = LanguageRegistry::with_defaults()
            .for_path(&path)
            .unwrap()
            .analyze(&SourceFile::new(&path, src.as_bytes().to_vec(), None))
            .unwrap()
            .graph;
        let out = block(&graph, Lang::En);
        std::fs::remove_dir_all(&dir).ok();
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].starts_with("  methods by length ("), "{out}");
        assert!(lines[1].starts_with("  a  L4-12  len:9 cc:"), "{out}");
        assert!(lines[1].ends_with(" depth:3"), "{out}");
        assert_eq!(lines[2], "  b  L14-14  len:1 cc:0 depth:0", "{out}");
        assert_eq!(lines.len(), 3, "{out}");
    }

    #[test]
    fn python_depth_follows_header_indentation() {
        let src = "def a(x):\n    if x:\n        for i in x:\n            print(i)\n    return x\n";
        assert_eq!(indent_depth(&src.lines().collect::<Vec<_>>()), 2);
        assert_eq!(indent_depth(&["def b():", "    return 1"]), 0);
    }
}
