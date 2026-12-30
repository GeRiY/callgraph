//! `callgraph modify`: egy vagy több fájl sorainak módosítása címzett szerkesztésekkel — `bash` / `sed` / régi-új
//! blokk nélkül. A bemenet a `dsl` szerkesztő-nyelve (`@@ <cím> <művelet>`); a címek a látott fájl sorszámaira vagy
//! metódusaira mutatnak, a callgraph számolja az elcsúszást, a behúzást, ellenőrzi a verziót és a szintaxist, és egy
//! lépésben visszavonhatóan ír (`callgraph undo`).
//!
//! Felépítés (tervezési minták):
//! - **Interpreter** — `dsl`: a szöveg → `FileEdits` (cím + művelet);
//! - **Strategy** — `addr::BodyShape`: a metódus-törzs / osztály-vég nyelvenként (`Braces`, `Indented`);
//! - **Command + Factory** — `op::Operation` (`Replace` / `Insert` / `Delete` / `Substitute`), `op::build`;
//! - **Chain of Responsibility** — `guard`: verzió → átfedés (alkalmazás előtt), szintaxis (utána);
//! - **Template Method + Facade** — `Modifier::run`: értelmez → felold → őrök → alkalmaz → szintaxis → ír → jelent;
//! - **Builder** — `report::Report`: a tömör válasz;
//! - az írás a generátor `WriteGroup` parancsa, a mentés a `Backups` (Memento): egy hívás = egy `undo`-lépés.

pub mod addr;
pub mod dsl;
pub mod guard;
pub mod imports;
pub mod indent;
pub mod op;
pub mod report;
mod unused;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::Path;

use crate::generate::command::{GroupFile, WriteGroup};
use crate::generate::edit::split_lines;
use crate::generate::error::{GenError, GenResult, Kind};
use crate::generate::fs::Env;
use crate::generate::route_check;
use crate::generate::symbol::Symbols;
use crate::generate::target;

use addr::Scope;
use dsl::FileEdits;
use op::Operation;
use report::{FileReport, OpLine, Report};

/// Egy `modify` kérés.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModifyRequest {
    /// A parancssori `<fájl>[@rev]` (az első `@@ file` előtti szerkesztések fájlja).
    pub file: Option<String>,
    /// A szerkesztő-szöveg.
    pub edits: String,
    /// Csak megmutatja, nem ír.
    pub dry: bool,
    /// A változás diffként (a tömör sorok helyett).
    pub diff: bool,
    /// Szintaxishiba esetén is ír.
    pub force: bool,
    /// Nincs automatikus import (PHP: az új kódban használt osztályok `use` sora).
    pub no_imports: bool,
}

/// Egy fájl előkészített (még nem írt) módosítása.
struct Prepared {
    rel: String,
    old_lines: Vec<String>,
    new_text: String,
    new_lines: Vec<String>,
    report: FileReport,
    /// Új fájl (nem létezett).
    created: bool,
}

/// Egy metódus közvetlen hívói `fájl:sor` alakban (Strategy: a CLI / MCP a projekt hívó-indexét adja, a tesztek egy
/// rögzített listát; alapból nincs keresés). Csak szignatúra-változásnál hívódik.
pub trait CallerLookup {
    fn callers(&self, rel: &str, container: Option<&str>, name: &str) -> Vec<String>;
}

/// Nincs hívó-keresés.
pub struct NoCallers;

impl CallerLookup for NoCallers {
    fn callers(&self, _rel: &str, _container: Option<&str>, _name: &str) -> Vec<String> {
        Vec::new()
    }
}

/// A Facade.
pub struct Modifier<'a> {
    env: Env<'a>,
    callers: &'a dyn CallerLookup,
}

impl<'a> Modifier<'a> {
    pub fn new(env: Env<'a>) -> Self {
        Self {
            env,
            callers: &NoCallers,
        }
    }

    /// A szignatúra-változásnál a hívók listája ezzel készül (Strategy).
    pub fn with_callers(mut self, callers: &'a dyn CallerLookup) -> Self {
        self.callers = callers;
        self
    }

    /// A kérés végrehajtása (Template Method): minden fájl előkészül és átmegy az őrökön, és csak ha mind rendben,
    /// akkor íródnak ki — együtt, egy visszavonható lépésben.
    pub fn run(&self, request: &ModifyRequest) -> GenResult<Vec<String>> {
        let files = dsl::parse_with(&request.edits, request.file.as_deref(), request.force)
            .map_err(|e| GenError::new(e.0).with_kind(Kind::Other))?;
        let mut prepared = Vec::with_capacity(files.len());
        for file in &files {
            prepared.push(self.prepare(file, request)?);
        }
        let changed: Vec<&Prepared> = prepared.iter().filter(|p| p.report.changed).collect();
        // új fájlt soha nem írunk felül: ha közben létrejött, megtagadjuk
        for p in changed.iter().filter(|p| p.created) {
            if self.env.fs.exists(&self.env.root.join(&p.rel)) {
                return Err(GenError::new(crate::tf!(
                    "{} already exists now — not overwriting it",
                    "{} időközben létrejött — nem írom felül",
                    p.rel
                ))
                .with_kind(Kind::Exists));
            }
        }
        let written = !request.dry && !changed.is_empty();
        if written {
            let group = WriteGroup {
                files: changed
                    .iter()
                    .map(|p| GroupFile {
                        rel: p.rel.clone(),
                        text: p.new_text.clone(),
                    })
                    .collect(),
            };
            group.execute_all(self.env)?;
        }
        let mut report = Report::new(request.dry, request.diff, written);
        for p in prepared {
            report.add(p.report, &p.old_lines, &p.new_lines);
        }
        Ok(report.build())
    }

    /// Egy fájl: beolvas → verzió → címek → parancsok → őrök → alkalmaz → szintaxis.
    fn prepare(&self, file: &FileEdits, request: &ModifyRequest) -> GenResult<Prepared> {
        let force = request.force;
        let rel = target::rel(self.env.root, &file.path)?;
        let path = self.env.root.join(&rel);
        // hiányzó fájl csak akkor jön létre, ha minden szerkesztése beszúrás a fájl elejére / végére (`@@ 0 >` / `@@ $ >`)
        let created = !self.env.fs.exists(&path);
        if created
            && !file.edits.iter().all(|e| {
                matches!(e.addr, dsl::Addr::Start | dsl::Addr::End)
                    && matches!(e.action, dsl::Action::After(_) | dsl::Action::Before(_))
            })
        {
            return Err(GenError::new(crate::tf!(
                "{} does not exist (to create it, use only `@@ 0 >` / `@@ $ >` inserts)",
                "{} nem létezik (létrehozáshoz csak `@@ 0 >` / `@@ $ >` beszúrás használható)",
                rel
            ))
            .with_kind(Kind::NotFound));
        }
        let raw = if created {
            String::new()
        } else {
            self.env.fs.read(&path).map_err(|e| {
                GenError::new(crate::tf!(
                    "cannot read {} ({}) — modify edits UTF-8 text files only",
                    "nem olvasható: {} ({}) — a modify csak UTF-8 szövegfájlt szerkeszt",
                    rel,
                    e
                ))
            })?
        };
        let current_rev = guard::revision(&raw);
        let (bom, text) = match raw.strip_prefix('\u{feff}') {
            Some(rest) => ("\u{feff}", rest),
            None => ("", raw.as_str()),
        };
        let (old_lines, eol) = split_lines(text);
        // a valódi sorok száma: a záró újsor utáni üres elem nem sor
        let count = if old_lines.len() > 1 && old_lines.last().is_some_and(String::is_empty) {
            old_lines.len() - 1
        } else if text.is_empty() {
            0
        } else {
            old_lines.len()
        };
        let analyzer = crate::analysis::Analyzer::shared();
        let old_analysis = analyzer.analyze_text(Path::new(&rel), text);
        let old_graph = old_analysis.as_ref().map(|a| &a.graph);
        let shape = addr::shape_for(&rel);
        let unit = indent::unit(&old_lines);
        let scope = Scope {
            lines: &old_lines,
            count,
            graph: old_graph,
            shape: shape.as_ref(),
            unit: &unit,
            notes: Default::default(),
        };
        let mut ops: Vec<Box<dyn Operation>> = Vec::with_capacity(file.edits.len());
        let prose = is_prose(&rel);
        // a sor-címek befoglaló szimbóluma a látott fájlban (`in …`)
        let symbols = Symbols::new(
            &rel,
            old_graph.filter(|_| !crate::io::envfile::is_env_file(&rel)),
            &old_lines,
        );
        for edit in &file.edits {
            let mut target = scope.resolve(edit).map_err(|e| with_file(e, &rel))?;
            target.secret = crate::io::envfile::is_env_file(&rel);
            target.verbatim =
                prose && matches!(edit.action, dsl::Action::After(_) | dsl::Action::Before(_));
            target.within = addressed_lines(edit, (target.start, target.end), count)
                .and_then(|(from, to)| symbols.note(from, to, None));
            ops.push(op::build(edit, target));
        }
        let check = guard::Check {
            rel: &rel,
            expected_rev: file.rev.as_deref(),
            current_rev: &current_rev,
            old_lines: &old_lines,
            ops: &ops,
            old_errors: None,
            new_errors: None,
            new_lines: &[],
            force,
        };
        guard::run(&guard::before_apply(), &check)?;
        // a rögzítés (`@@ 42 in …`) ellenőrzése — írás előtt
        let mut enclosing = Vec::with_capacity(ops.len());
        for (edit, op) in file.edits.iter().zip(&ops) {
            let lines = addressed_lines(edit, op.span(), count);
            if let (Some(pin), Some((from, to))) = (&edit.pin, lines) {
                symbols.pin(pin, from, to).map_err(|e| {
                    let message = crate::tf!(
                        "edits L{}: {}",
                        "edits L{}: {}",
                        edit.input_line,
                        e.message()
                    );
                    with_file(GenError::new(message).with_kind(e.kind()), &rel)
                })?;
            }
            enclosing.push(lines.and_then(|(from, to)| symbols.note(from, to, None)));
        }
        let applied = op::apply(&old_lines, &ops).map_err(|e| with_file(e, &rel))?;
        let mut new_lines = applied.lines;
        let mut placed = applied.placed;
        // automatikus import (PHP): az új sorokban használt, egyértelmű osztálynevek `use` sora; a jelentés sorszámai
        // a beszúrt sorokkal eltolódnak
        let added = if !request.no_imports && rel.ends_with(".php") && !rel.ends_with(".blade.php")
        {
            let written: Vec<String> = placed
                .iter()
                .flat_map(|&(at, len)| new_lines[at..at + len].iter().cloned())
                .collect();
            let added = imports::add(self.env, &mut new_lines, &written, old_graph);
            for (at, _) in &mut placed {
                if *at >= added.at {
                    *at += added.count;
                }
            }
            added
        } else {
            imports::Added::default()
        };
        // a fájl végére írt tartalom után megmarad a záró újsor (ha volt)
        if count < old_lines.len() && new_lines.last().is_some_and(|l| !l.is_empty()) {
            new_lines.push(String::new());
        }
        let new_body = new_lines.join(eol);
        let new_text = format!("{bom}{new_body}");
        let changed = created || new_text != raw;
        let new_analysis = if changed && old_analysis.is_some() {
            analyzer.analyze_text(Path::new(&rel), &new_body)
        } else {
            None
        };
        let check = guard::Check {
            old_errors: old_analysis
                .as_ref()
                .map(|a| a.graph.parse_errors.as_slice()),
            new_errors: new_analysis
                .as_ref()
                .map(|a| a.graph.parse_errors.as_slice()),
            new_lines: &new_lines,
            ..check
        };
        guard::run(&guard::after_apply(), &check)?;
        let syntax = match (&old_analysis, &new_analysis) {
            (Some(_), Some(new)) if !new.graph.parse_errors.is_empty() => {
                report::Syntax::Errors(new.graph.parse_errors.len())
            }
            (Some(_), Some(_)) => report::Syntax::Ok,
            _ => report::Syntax::Unchecked,
        };
        // szignatúra-változás (paraméterek / visszatérési típus): a meglévő hívók listája, hogy egyik se maradjon ki
        let signatures = match (&old_analysis, &new_analysis) {
            (Some(old), Some(new)) => changed_signatures(&old.graph, &new.graph)
                .into_iter()
                .map(|(container, name)| {
                    let callers = self.callers.callers(&rel, container.as_deref(), &name);
                    let label = match container.as_deref() {
                        Some(class) => format!("{}::{name}", short_name(class)),
                        None => name.clone(),
                    };
                    report::Signature { label, callers }
                })
                .collect(),
            _ => Vec::new(),
        };
        let op_lines = ops
            .iter()
            .zip(&placed)
            .zip(enclosing)
            .map(|((op, &(at, len)), enclosing)| OpLine {
                input_line: op.input_line(),
                old_span: op.span(),
                new_at: at,
                new_len: len,
                label: op.label().map(str::to_owned),
                summary: op.summary(len),
                enclosing,
            })
            .collect();
        // az új / megváltozott sorok kliens-hívásai a route-táblával (JS / TS / Vue; route nélküli projektben semmi)
        let mut warnings = if changed {
            let lines: BTreeSet<usize> = placed
                .iter()
                .flat_map(|&(at, len)| at + 1..=at + len)
                .collect();
            route_check::for_file(self.env, &rel, &new_body, Some(&lines))
        } else {
            Vec::new()
        };
        // Rust: a szerkesztés által használaton kívül hagyott importok
        if changed
            && rel.ends_with(".rs")
            && let Some(line) = unused::after_edit(text, &new_body)
        {
            warnings.push(line);
        }
        // a feloldás megjegyzései, és az attribútum / doc-sor és eleme közé szúrt beszúrások figyelmeztetése
        let mut pre = scope.notes.take();
        let secret = crate::io::envfile::is_env_file(&rel);
        pre.extend(ops.iter().filter_map(|o| {
            let (start, end) = o.span();
            (start == end && !secret)
                .then(|| split_warning(&old_lines, start))
                .flatten()
        }));
        warnings.splice(0..0, pre);
        Ok(Prepared {
            report: FileReport {
                rel: rel.clone(),
                // próbánál a fájl nem változik: a mostani verzió (ezt lehet a következő hívásban visszaadni)
                rev: if request.dry {
                    current_rev.clone()
                } else {
                    guard::revision(&new_text)
                },
                changed,
                created,
                syntax,
                ops: op_lines,
                signatures,
                imports: added.names,
                ambiguous: added.ambiguous,
                warnings,
            },
            rel,
            old_lines,
            created,
            new_text,
            new_lines,
        })
    }
}

/// Szöveges (nem kód) fájl: itt a beszúrt tartalom szó szerint, a környezet behúzása nélkül kerül be.
fn is_prose(rel: &str) -> bool {
    [".md", ".markdown", ".yaml", ".yml", ".toml", ".txt"]
        .iter()
        .any(|ext| rel.to_ascii_lowercase().ends_with(ext))
}

/// Ha a `at` indexű beszúrási pont egy attribútum- / dekorátor- / doc-sor és a hozzá tartozó elem közé esik: figyelmeztetés.
fn split_warning(lines: &[String], at: usize) -> Option<String> {
    let prev = lines.get(at.checked_sub(1)?)?.trim();
    let next = lines.get(at)?;
    let attribute = prev.starts_with("#[")
        || prev.starts_with("///")
        || (prev.starts_with('@') && prev[1..].starts_with(|c: char| c.is_alphabetic()))
        || (prev.ends_with("*/") && (prev.starts_with("/**") || prev.starts_with('*')));
    if !attribute || next.trim().is_empty() {
        return None;
    }
    let mut shown: String = prev.chars().take(40).collect();
    if prev.chars().count() > 40 {
        shown.push('…');
    }
    Some(crate::tf!(
        "⚠ inserted between {} (L{}) and its item — use @@ name< to insert above it",
        "⚠ beszúrás {} (L{}) és az eleme közé — az `@@ név<` fölé szúr",
        shown,
        at
    ))
}
/// Az osztály rövid neve (névtér nélkül).
fn short_name(name: &str) -> &str {
    name.rsplit(['\\', '.']).next().unwrap_or(name)
}

/// A régi és az új gráf metódusai közül azok, amelyeknek megváltozott a paraméter-listája vagy a visszatérési típusa
/// (`(konténer, név)`); az új és a törölt metódus nem számít.
fn changed_signatures(
    old: &crate::model::FileGraph,
    new: &crate::model::FileGraph,
) -> Vec<(Option<String>, String)> {
    let mut out = Vec::new();
    for before in &old.methods {
        let Some(after) = new
            .methods
            .iter()
            .find(|m| m.name == before.name && m.container == before.container)
        else {
            continue;
        };
        if after.params != before.params || after.return_type != before.return_type {
            out.push((before.container.clone(), before.name.clone()));
        }
    }
    out.dedup();
    out
}

/// A hibaüzenet elé a fájl neve (több fájlos szerkesztésnél tudni kell, melyikben hibázott).
fn with_file(error: GenError, rel: &str) -> GenError {
    let kind = error.kind();
    GenError::new(format!("{rel}: {error}")).with_kind(kind)
}

/// Egy sor- / regex-cím által megcímzett (1-alapú, zárt) régi sorok; a szimbólum-címeké és a teljes fájlé (`*`) semmi.
fn addressed_lines(
    edit: &dsl::Edit,
    (start, end): (usize, usize),
    count: usize,
) -> Option<(usize, usize)> {
    match edit.addr {
        dsl::Addr::Lines(1, usize::MAX) => None,
        dsl::Addr::Lines(a, b) => Some((a, b.min(count))),
        dsl::Addr::Regex { .. } => Some(match edit.action {
            dsl::Action::After(_) => (end, end),
            dsl::Action::Before(_) => (start + 1, start + 1),
            _ => (start + 1, end),
        }),
        _ => None,
    }
}
