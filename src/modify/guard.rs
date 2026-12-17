//! Őrök (Chain of Responsibility): az írás előtt sorban lefutnak, és bármelyik megállíthatja. Mindegyik egysoros,
//! javítható hibát ad, és ha lehet, azt is, amiből az agent újraolvasás nélkül folytathatja (a mostani verzió, a
//! mostani sorok).

use crate::generate::error::{GenError, GenResult, Kind};
use crate::model::ParseError as SyntaxError;

use super::op::Operation;

/// Egy fájl ellenőrzésének bemenete.
pub struct Check<'a> {
    pub rel: &'a str,
    /// A látott verzió (`fájl@7f3a`), ha megadták.
    pub expected_rev: Option<&'a str>,
    /// A mostani verzió (a fájl tartalmának hash-e).
    pub current_rev: &'a str,
    pub old_lines: &'a [String],
    pub ops: &'a [Box<dyn Operation>],
    /// A régi és az új szöveg szintaxishibái (`None`: a nyelv nem ellenőrizhető).
    pub old_errors: Option<&'a [SyntaxError]>,
    pub new_errors: Option<&'a [SyntaxError]>,
    pub new_lines: &'a [String],
    pub force: bool,
}

/// Egy őr.
pub trait Guard {
    fn check(&self, input: &Check<'_>) -> GenResult<()>;
}

/// Az őrök lánca az alkalmazás előtt (verzió, átfedés) és után (szintaxis).
pub fn before_apply() -> Vec<Box<dyn Guard>> {
    vec![Box::new(Revision), Box::new(Overlap)]
}

pub fn after_apply() -> Vec<Box<dyn Guard>> {
    vec![Box::new(Syntax)]
}

pub fn run(chain: &[Box<dyn Guard>], input: &Check<'_>) -> GenResult<()> {
    chain.iter().try_for_each(|guard| guard.check(input))
}

/// A fájl verziója: a tartalom sha256-jának első 4 hex jegye (a `fájl@7f3a` alak).
pub fn revision(text: &str) -> String {
    crate::update::checksum::sha256_hex(text.as_bytes())[..4].to_owned()
}

/// A látott verzió egyezik-e a mostanival (a megadott hosszon: 4–64 jegy).
pub struct Revision;

impl Guard for Revision {
    fn check(&self, input: &Check<'_>) -> GenResult<()> {
        let Some(expected) = input.expected_rev else {
            return Ok(());
        };
        if input.current_rev.starts_with(expected) || expected.starts_with(input.current_rev) {
            return Ok(());
        }
        Err(GenError::new(crate::tf!(
            "{} changed since you read it (@{} → now @{}) — nothing written; re-read the lines you edit, then use @{}",
            "{} megváltozott, mióta olvastad (@{} → most @{}) — semmi nem íródott; olvasd újra a szerkesztett sorokat, majd @{}",
            input.rel,
            expected,
            input.current_rev,
            input.current_rev
        ))
        .with_kind(Kind::Changed))
    }
}

/// Két szerkesztés nem érintheti ugyanazt a sort (és beszúrás nem eshet egy cserélt / törölt tartomány belsejébe).
pub struct Overlap;

impl Guard for Overlap {
    fn check(&self, input: &Check<'_>) -> GenResult<()> {
        let ops = input.ops;
        for (i, a) in ops.iter().enumerate() {
            for b in &ops[i + 1..] {
                if overlaps(a.span(), b.span()) {
                    let (first, second) = if a.input_line() < b.input_line() {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    let (s1, e1) = first.span();
                    let (s2, e2) = second.span();
                    return Err(GenError::new(crate::tf!(
                        "edits L{} and L{} touch the same lines ({} and {}) — merge them into one edit",
                        "az L{} és az L{} szerkesztés ugyanazokat a sorokat érinti ({} és {}) — vond össze egybe",
                        first.input_line(),
                        second.input_line(),
                        span_text(s1, e1),
                        span_text(s2, e2)
                    ))
                    .with_kind(Kind::Other));
                }
            }
        }
        Ok(())
    }
}

/// Átfedés: két nem üres tartomány metszi egymást, vagy egy beszúrási pont egy tartomány belsejébe esik.
pub fn overlaps((s1, e1): (usize, usize), (s2, e2): (usize, usize)) -> bool {
    match (s1 == e1, s2 == e2) {
        (true, true) => false,
        (true, false) => s2 < s1 && s1 < e2,
        (false, true) => s1 < s2 && s2 < e1,
        (false, false) => s1 < e2 && s2 < e1,
    }
}

fn span_text(start: usize, end: usize) -> String {
    if end <= start + 1 {
        format!("L{}", start + 1)
    } else {
        format!("L{}-{}", start + 1, end)
    }
}

/// Szintaxis: csak az új hibák állítanak meg (a fájl már meglévő hibái nem), és a `force` felülírja.
pub struct Syntax;

impl Guard for Syntax {
    fn check(&self, input: &Check<'_>) -> GenResult<()> {
        let (Some(old), Some(new)) = (input.old_errors, input.new_errors) else {
            return Ok(());
        };
        if input.force || new.len() <= old.len() {
            return Ok(());
        }
        // az új hibák: amelyek üzenete a régiek közt nem szerepel (a sorszámuk elcsúszhatott)
        let fresh: Vec<&SyntaxError> = new
            .iter()
            .filter(|e| !old.iter().any(|o| o.message == e.message))
            .collect();
        let shown = if fresh.is_empty() {
            new.iter().collect::<Vec<_>>()
        } else {
            fresh
        };
        let mut lines = vec![crate::tf!(
            "{}: the edit would add a syntax error — nothing written (`--force` writes anyway):",
            "{}: a szerkesztés szintaxishibát okozna — semmi nem íródott (`--force`: mégis írja):",
            input.rel
        )];
        for error in shown.iter().take(3) {
            let line = error.line as usize;
            let code = input
                .new_lines
                .get(line.saturating_sub(1))
                .map(|l| l.trim())
                .unwrap_or_default();
            lines.push(format!("  L{line}: {} · {}|{code}", error.message, line));
        }
        if let Some(hint) = short_range_hint(input) {
            lines.push(hint);
        }
        Err(GenError::new(lines.join("\n")).with_kind(Kind::Syntax))
    }
}

/// Tartomány-csere, amelynek végét közvetlenül egy kiegyensúlyozatlan záró `}` / `)` / `]` követi (az új tartalom
/// több zárót tartalmaz, mint amennyit a régi tartomány nyitott): valószínűleg a tartomány egy sorral rövid.
fn short_range_hint(input: &Check<'_>) -> Option<String> {
    input
        .ops
        .iter()
        .filter(|op| op.is_replace())
        .find_map(|op| {
            let (start, end) = op.span();
            let closer = input
                .old_lines
                .get(end)?
                .trim_start()
                .chars()
                .next()
                .filter(|c| matches!(c, '}' | ')' | ']'))?;
            let old_net = bracket_net(&input.old_lines[start..end]);
            let new_net = bracket_net(&op.produce(input.old_lines).ok()?);
            (new_net < old_net).then(|| {
                crate::tf!(
                    "  the range may end one line short (L{} `{}` was kept)",
                    "  a tartomány talán egy sorral rövid (az L{} `{}` megmaradt)",
                    end + 1,
                    closer
                )
            })
        })
}

/// A nyitó és záró zárójelek különbsége a sorokban.
fn bracket_net(lines: &[String]) -> i64 {
    lines
        .iter()
        .flat_map(|l| l.chars())
        .map(|c| match c {
            '{' | '(' | '[' => 1,
            '}' | ')' | ']' => -1,
            _ => 0,
        })
        .sum()
}
