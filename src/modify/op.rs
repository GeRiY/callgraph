//! A szerkesztések mint parancsok (Command minta): mindegyik a régi sorok egy `[start, end)` tartományára vonatkozik,
//! és előállítja a helyére kerülő sorokat. A `build` (Factory) a feloldott célhelyből és a műveletből készíti el őket;
//! az `apply` egyetlen menetben rakja össze az új fájlt — a címek mind a látott (régi) fájlra vonatkoznak, így az
//! agentnek nem kell az elcsúszással számolnia.

use crate::generate::error::{GenError, GenResult, Kind};

use super::addr::Target;
use super::dsl::{Action, Edit, Subst};
use super::indent::reindent;

/// Egy végrehajtható szerkesztés.
pub trait Operation {
    /// A régi sorok érintett tartománya (beszúrásnál üres: `start == end`).
    fn span(&self) -> (usize, usize);
    /// A tartomány helyére kerülő sorok (a régi sorokból számolva).
    fn produce(&self, old: &[String]) -> GenResult<Vec<String>>;
    /// A parancssor sorszáma a bemenetben (a hibaüzenetekhez és a sorrendhez).
    fn input_line(&self) -> usize;
    /// A metódus / osztály neve, ha szimbólumra címzett.
    fn label(&self) -> Option<&str>;
    /// Rövid leírás a jelentéshez (`=2`, `+3`, `-4`, `s 'EUR'→$c`).
    /// Tartomány-csere-e (`=` tartalommal): a szintaxis-őr ezt vizsgálja a „rövidre fogott tartomány" tippnél.
    fn is_replace(&self) -> bool {
        false
    }
    fn summary(&self, new_len: usize) -> String;
}

struct Replace {
    target: Target,
    content: Vec<String>,
    input_line: usize,
}

struct Insert {
    target: Target,
    content: Vec<String>,
    input_line: usize,
}

struct Delete {
    target: Target,
    input_line: usize,
}

struct Substitute {
    target: Target,
    substs: Vec<Subst>,
    input_line: usize,
}

impl Operation for Replace {
    fn span(&self) -> (usize, usize) {
        (self.target.start, self.target.end)
    }
    fn is_replace(&self) -> bool {
        self.target.end > self.target.start
    }
    fn produce(&self, _old: &[String]) -> GenResult<Vec<String>> {
        Ok(reindent(&self.content, &self.target.base))
    }
    fn input_line(&self) -> usize {
        self.input_line
    }
    fn label(&self) -> Option<&str> {
        self.target.label.as_deref()
    }
    fn summary(&self, new_len: usize) -> String {
        let old = self.target.end - self.target.start;
        if old == new_len {
            format!("={new_len}")
        } else {
            format!("={old}→{new_len}")
        }
    }
}

impl Operation for Insert {
    fn span(&self) -> (usize, usize) {
        (self.target.start, self.target.start)
    }
    fn produce(&self, _old: &[String]) -> GenResult<Vec<String>> {
        let mut out = Vec::new();
        if self.target.pad_before {
            out.push(String::new());
        }
        let content = if self.target.verbatim {
            self.content.clone()
        } else {
            reindent(&self.content, &self.target.base)
        };
        out.extend(content);
        if self.target.pad_after {
            out.push(String::new());
        }
        Ok(out)
    }
    fn input_line(&self) -> usize {
        self.input_line
    }
    fn label(&self) -> Option<&str> {
        self.target.label.as_deref()
    }
    fn summary(&self, new_len: usize) -> String {
        format!("+{}", self.content.len().min(new_len))
    }
}

impl Operation for Delete {
    fn span(&self) -> (usize, usize) {
        (self.target.start, self.target.end)
    }
    fn produce(&self, _old: &[String]) -> GenResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn input_line(&self) -> usize {
        self.input_line
    }
    fn label(&self) -> Option<&str> {
        self.target.label.as_deref()
    }
    fn summary(&self, _new_len: usize) -> String {
        format!("-{}", self.target.end - self.target.start)
    }
}

impl Operation for Substitute {
    fn span(&self) -> (usize, usize) {
        (self.target.start, self.target.end)
    }
    fn produce(&self, old: &[String]) -> GenResult<Vec<String>> {
        let (start, end) = self.span();
        let mut lines: Vec<String> = old[start..end].to_vec();
        for subst in &self.substs {
            let found: usize = lines
                .iter()
                .map(|l| l.matches(subst.old.as_str()).count())
                .sum();
            if found == 0 || (found > 1 && !subst.all) {
                return Err(self.mismatch(subst, found, &lines, start));
            }
            for line in &mut lines {
                if line.contains(subst.old.as_str()) {
                    *line = line.replace(subst.old.as_str(), &subst.new);
                }
            }
        }
        Ok(lines)
    }
    fn input_line(&self) -> usize {
        self.input_line
    }
    fn label(&self) -> Option<&str> {
        self.target.label.as_deref()
    }
    fn summary(&self, _new_len: usize) -> String {
        let parts: Vec<String> = self
            .substs
            .iter()
            .map(|s| format!("s {}→{}", short(&s.old), short(&s.new)))
            .collect();
        parts.join(" ")
    }
}

impl Substitute {
    /// A nem talált / nem egyértelmű rész-szöveg hibája, a címzett sorok mostani tartalmával (így az agent
    /// újraolvasás nélkül javíthat).
    fn mismatch(&self, subst: &Subst, found: usize, lines: &[String], start: usize) -> GenError {
        let shown: Vec<String> = if self.target.secret {
            vec![
                crate::t!(
                    "  (env file: values hidden)",
                    "  (env fájl: az értékek rejtve)"
                )
                .to_owned(),
            ]
        } else {
            lines
                .iter()
                .enumerate()
                .take(8)
                .map(|(i, l)| format!("  {}|{}", start + i + 1, l))
                .collect()
        };
        let head = if found == 0 {
            crate::tf!(
                "edits L{}: `{}` is not in the addressed line(s):",
                "edits L{}: a(z) `{}` nincs a címzett sor(ok)ban:",
                self.input_line,
                subst.old
            )
        } else {
            crate::tf!(
                "edits L{}: `{}` occurs {} times — add `g` (all) or address one line:",
                "edits L{}: a(z) `{}` {}-szor szerepel — `g` (mind), vagy egyetlen sort címezz:",
                self.input_line,
                subst.old,
                found
            )
        };
        let mut message = format!("{head}\n{}", shown.join("\n"));
        if let Some(within) = &self.target.within {
            message.push('\n');
            message.push_str(within);
        }
        GenError::new(message).with_kind(Kind::Changed)
    }
}

fn short(text: &str) -> String {
    let mut out: String = text.chars().take(24).collect();
    if text.chars().count() > 24 {
        out.push('…');
    }
    out
}

/// A parancs elkészítése a feloldott célhelyből (Factory).
pub fn build(edit: &Edit, target: Target) -> Box<dyn Operation> {
    let input_line = edit.input_line;
    match &edit.action {
        Action::Replace(content) if content.is_empty() => Box::new(Delete { target, input_line }),
        Action::Replace(content) => Box::new(Replace {
            target,
            content: content.clone(),
            input_line,
        }),
        Action::After(content) | Action::Before(content) => Box::new(Insert {
            target,
            content: content.clone(),
            input_line,
        }),
        Action::Delete => Box::new(Delete { target, input_line }),
        Action::Subst(substs) => Box::new(Substitute {
            target,
            substs: substs.clone(),
            input_line,
        }),
    }
}

/// Az összerakott új fájl, és parancsonként (a bemenet sorrendjében) az új helye: (első sor indexe, sorok száma).
pub struct Applied {
    pub lines: Vec<String>,
    pub placed: Vec<(usize, usize)>,
}

/// A parancsok alkalmazása a régi sorokra egy menetben. Feltételezi, hogy a tartományok nem fednek át
/// (`guard::Overlap`); azonos ponton a beszúrások a bemenet sorrendjében, a cserék előtt kerülnek be.
pub fn apply(old: &[String], ops: &[Box<dyn Operation>]) -> GenResult<Applied> {
    let mut order: Vec<usize> = (0..ops.len()).collect();
    order.sort_by_key(|&i| {
        let (start, end) = ops[i].span();
        (start, end > start, ops[i].input_line())
    });
    let mut lines = Vec::with_capacity(old.len());
    let mut placed = vec![(0, 0); ops.len()];
    let mut cursor = 0;
    for i in order {
        let (start, end) = ops[i].span();
        lines.extend_from_slice(&old[cursor..start.max(cursor)]);
        let produced = ops[i].produce(old)?;
        placed[i] = (lines.len(), produced.len());
        lines.extend(produced);
        cursor = end.max(cursor);
    }
    lines.extend_from_slice(&old[cursor..]);
    Ok(Applied { lines, placed })
}
