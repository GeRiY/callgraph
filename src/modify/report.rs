//! A tömör válasz (Builder): fájlonként egy fejléc (az új verzióval, hogy a következő szerkesztés hivatkozhasson rá),
//! szerkesztésenként egy sor az új sorszámokkal és a metódus nevével; a legfeljebb 3 soros változás új sorai is
//! (így nem kell visszaolvasni). `--diff`: a régi és az új sorok `-` / `+` jellel.

/// A szintaxis-ellenőrzés eredménye.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    Ok,
    /// Maradt hiba (a fájlban már korábban is volt, vagy `--force`).
    Errors(usize),
    /// A nyelv nem ellenőrizhető (vagy nem változott semmi).
    Unchecked,
}

/// Egy szerkesztés eredménye.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpLine {
    pub input_line: usize,
    /// A régi sorok érintett tartománya (0-alapú, `[start, end)`).
    pub old_span: (usize, usize),
    /// Az új sorok kezdete (0-alapú) és száma.
    pub new_at: usize,
    pub new_len: usize,
    pub label: Option<String>,
    /// A sor-címek befoglaló szimbóluma (`in Billing::cancel L40-58`); szimbólum-címnél nincs.
    pub enclosing: Option<String>,
    pub summary: String,
}

/// Egy megváltozott szignatúrájú metódus és a (régi szignatúrát hívó) közvetlen hívói.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    pub callers: Vec<String>,
}

/// A szignatúra-sorban legfeljebb ennyi hívó, a többi `+N`.
const CALLERS_MAX: usize = 5;

/// Egy fájl eredménye.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReport {
    pub rel: String,
    /// Az új (írás utáni) verzió.
    pub rev: String,
    pub changed: bool,
    /// Új fájl jött létre (nem létezett).
    pub created: bool,
    pub syntax: Syntax,
    pub ops: Vec<OpLine>,
    pub signatures: Vec<Signature>,
    /// Az automatikusan importált osztályok rövid neve.
    pub imports: Vec<String>,
    /// A nem egyértelmű (nem importált) nevek a jelöltjeikkel.
    pub ambiguous: Vec<String>,
    /// Az új / megváltozott sorok kliens-hívásainak route-figyelmeztetései (kész sorok).
    pub warnings: Vec<String>,
}

/// A legfeljebb ennyi soros változás új sorait a válasz is mutatja.
const SHOW_MAX: usize = 3;
/// A `--diff` legfeljebb ennyi sort mutat szerkesztésenként.
const DIFF_MAX: usize = 40;

pub struct Report {
    dry: bool,
    diff: bool,
    written: bool,
    lines: Vec<String>,
}

impl Report {
    pub fn new(dry: bool, diff: bool, written: bool) -> Self {
        Self {
            dry,
            diff,
            written,
            lines: Vec::new(),
        }
    }

    pub fn add(&mut self, file: FileReport, old: &[String], new: &[String]) {
        if !file.changed {
            self.lines
                .push(crate::tf!("{}: no change", "{}: nincs változás", file.rel));
            return;
        }
        if file.created {
            let verb = if self.dry {
                crate::t!("would create", "létrehozná")
            } else {
                crate::t!("created", "létrehozva")
            };
            // a záró újsor utáni üres elem nem sor
            let count = new.len() - usize::from(new.last().is_some_and(String::is_empty));
            let syntax = match file.syntax {
                Syntax::Ok => crate::t!(" · syntax ok", " · szintaxis ok").to_owned(),
                Syntax::Errors(n) => crate::tf!(
                    " · {} syntax error(s) remain",
                    " · {} szintaxishiba maradt",
                    n
                ),
                Syntax::Unchecked => String::new(),
            };
            self.lines.push(format!(
                "{verb} {}@{} · {}{syntax}",
                file.rel,
                file.rev,
                crate::tf!("{} lines", "{} sor", count)
            ));
            self.lines.extend(file.warnings);
            return;
        }
        let verb = if self.dry {
            crate::t!("would modify", "módosítaná")
        } else {
            crate::t!("modified", "módosítva")
        };
        let edits = if file.ops.len() == 1 {
            crate::t!("1 edit", "1 szerkesztés").to_owned()
        } else {
            crate::tf!("{} edits", "{} szerkesztés", file.ops.len())
        };
        let syntax = match file.syntax {
            Syntax::Ok => crate::t!(" · syntax ok", " · szintaxis ok").to_owned(),
            Syntax::Errors(n) => crate::tf!(
                " · {} syntax error(s) remain",
                " · {} szintaxishiba maradt",
                n
            ),
            Syntax::Unchecked => String::new(),
        };
        let imports = if file.imports.is_empty() {
            String::new()
        } else {
            crate::tf!(
                " · +{} import(s) ({})",
                " · +{} import ({})",
                file.imports.len(),
                file.imports.join(", ")
            )
        };
        // a záró újsor utáni üres elem nem sor
        let total = new.len() - usize::from(new.last().is_some_and(String::is_empty));
        self.lines.push(format!(
            "{verb} {}@{} · {edits}{imports}{syntax} · {}",
            file.rel,
            file.rev,
            crate::tf!("{} lines", "{} sor", total)
        ));
        for name in &file.ambiguous {
            self.lines.push(crate::tf!(
                "not imported (ambiguous): {} — add the use line yourself",
                "nincs importálva (nem egyértelmű): {} — a use sort írd be magad",
                name
            ));
        }
        let mut ops = file.ops;
        ops.sort_by_key(|o| (o.new_at, o.input_line));
        let multi = ops.len() > 1;
        // `.env*`: a kiírt régi / új sorok maszkoltak
        let masked = crate::io::envfile::is_env_file(&file.rel).then(|| {
            (
                crate::io::envfile::mask_lines(old),
                crate::io::envfile::mask_lines(new),
            )
        });
        let (old, new) = match &masked {
            Some((old, new)) => (old.as_slice(), new.as_slice()),
            None => (old, new),
        };
        for op in &ops {
            self.op_line(op, old, new, multi);
        }
        for signature in &file.signatures {
            self.signature_line(signature);
        }
        self.lines.extend(file.warnings);
    }

    /// `Pay::charge(): signature changed → 3 caller(s): Cart.php:41 · Order.php:88 · Job.php:19`
    fn signature_line(&mut self, signature: &Signature) {
        let count = signature.callers.len();
        let mut shown: Vec<String> = signature
            .callers
            .iter()
            .take(CALLERS_MAX)
            .cloned()
            .collect();
        if count > CALLERS_MAX {
            shown.push(format!("+{}", count - CALLERS_MAX));
        }
        self.lines.push(if count == 0 {
            crate::tf!(
                "{}(): signature changed · no callers found",
                "{}(): a szignatúra változott · nincs talált hívó",
                signature.label
            )
        } else {
            crate::tf!(
                "{}(): signature changed → {} caller(s): {}",
                "{}(): a szignatúra változott → {} hívó: {}",
                signature.label,
                count,
                shown.join(" · ")
            )
        });
    }

    fn op_line(&mut self, op: &OpLine, old: &[String], new: &[String], multi: bool) {
        let label = op
            .label
            .as_deref()
            .map(|l| {
                if l.ends_with('$') || l.ends_with('}') {
                    format!(" {l}")
                } else {
                    format!(" {l}()")
                }
            })
            .unwrap_or_default();
        // a beszúrás határoló üres sorai nem számítanak a helyébe
        let (mut start, mut end) = (op.new_at, op.new_at + op.new_len);
        while start < end && new[start].trim().is_empty() {
            start += 1;
        }
        while end > start && new[end - 1].trim().is_empty() {
            end -= 1;
        }
        let place = if end <= start {
            let (os, oe) = op.old_span;
            crate::tf!(
                "L{} (was L{})",
                "L{} (régen L{})",
                op.new_at + 1,
                range(os, oe)
            )
        } else {
            // több szerkesztésnél a régi és az új hely eltérhet: `L<régi>→L<új>`
            let (os, oe) = op.old_span;
            if multi && oe > os && range(os, oe) != range(start, end) {
                format!("L{}→L{}", range(os, oe), range(start, end))
            } else {
                format!("L{}", range(start, end))
            }
        };
        self.lines.push(format!("{place}{label} {}", op.summary));
        if let Some(enclosing) = &op.enclosing {
            self.lines.push(enclosing.clone());
        }
        if self.diff {
            let (os, oe) = op.old_span;
            let mut shown = 0;
            for (i, line) in old[os..oe].iter().enumerate() {
                if shown < DIFF_MAX {
                    self.lines.push(format!("-{}|{line}", os + i + 1));
                }
                shown += 1;
            }
            for (i, line) in new[op.new_at..op.new_at + op.new_len].iter().enumerate() {
                if shown < DIFF_MAX {
                    self.lines.push(format!("+{}|{line}", op.new_at + i + 1));
                }
                shown += 1;
            }
            if shown > DIFF_MAX {
                self.lines.push(format!("… +{}", shown - DIFF_MAX));
            }
        } else if end > start && end - start <= SHOW_MAX {
            for (i, line) in new[start..end].iter().enumerate() {
                self.lines.push(format!("  {}|{line}", start + i + 1));
            }
        } else if end > start {
            // azonos hosszú csere (pl. `s///` egy metódustörzsön): csak a ténylegesen változott sorok, ha kevés
            let (os, oe) = op.old_span;
            if oe - os == op.new_len {
                let changed: Vec<usize> = (0..op.new_len)
                    .filter(|&i| old[os + i] != new[op.new_at + i])
                    .collect();
                if !changed.is_empty() && changed.len() <= SHOW_MAX {
                    for i in changed {
                        let n = op.new_at + i;
                        self.lines.push(format!("  {}|{}", n + 1, new[n]));
                    }
                }
            }
        }
    }

    pub fn build(mut self) -> Vec<String> {
        if self.dry {
            self.lines
                .push(crate::t!("dry run: nothing written", "próba: semmi nem íródott").to_owned());
        } else if self.written {
            self.lines
                .push(crate::t!("undo: callgraph undo", "visszavonás: callgraph undo").to_owned());
        }
        self.lines
    }
}

/// `[start, end)` (0-alapú) → `41` / `41-44` (1-alapú).
fn range(start: usize, end: usize) -> String {
    if end <= start + 1 {
        format!("{}", start + 1)
    } else {
        format!("{}-{}", start + 1, end)
    }
}
