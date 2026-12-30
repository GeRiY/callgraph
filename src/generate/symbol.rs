//! A sorok befoglaló szimbóluma (metódus / függvény, ennek híján osztály): a `gen` és a `modify` előnézetének egysoros
//! `in …` jegyzete, és a rögzítés (`gen --in`, `@@ 42 in Osztály::metódus`): a címzett soroknak a megadott
//! szimbólumon belül kell lenniük — különben egy rebase utáni azonos szövegű sorok (`--expect` egyezik) egy másik
//! metódusba is írhatnának. A closure-ök és a modul-pszeudometódusok nem számítanak szimbólumnak.

use std::path::Path;

use crate::model::FileGraph;

use super::edit::{extend_over_docs, split_lines};
use super::error::{GenError, GenResult, Kind};
use super::fs::Env;
use super::generator::{GenRequest, Output, Place, ReplaceAt, Target};

/// Egy szimbólum; a sorok 1-alapúak, zártak.
struct Sym {
    name: String,
    container: Option<String>,
    label: String,
    class: bool,
    /// A docblokkal / attribútumokkal kezdődő sor (a tartalmazáshoz).
    from: usize,
    /// A deklaráció sora (a kiíráshoz).
    line: usize,
    end: usize,
}

impl Sym {
    fn range(&self) -> String {
        if self.end > self.line {
            format!("L{}-{}", self.line, self.end)
        } else {
            format!("L{}", self.line)
        }
    }

    fn holds(&self, from: usize, to: usize) -> bool {
        self.from <= from && to <= self.end
    }

    fn described(&self) -> String {
        format!("{} {}", self.label, self.range())
    }
}

fn short(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

/// Egy fájl szimbólumai (a látott tartalom alapján).
pub struct Symbols {
    syms: Vec<Sym>,
}

impl Symbols {
    /// A már elemzett gráfból (gráf nélkül üres).
    pub fn new(rel: &str, graph: Option<&FileGraph>, lines: &[String]) -> Self {
        let mut syms = Vec::new();
        if let Some(graph) = graph {
            let stem = Path::new(rel)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            for m in &graph.methods {
                if m.name == "__top__"
                    || m.name == "__module__"
                    || m.name.contains('<')
                    || crate::model::is_closure_name(&m.name)
                {
                    continue;
                }
                // a fájlról elnevezett modul-konténer (Rust, JS) nem része a névnek
                let container = m.container.as_deref().filter(|c| {
                    !c.is_empty()
                        && !(short(c) == stem
                            && graph
                                .containers
                                .iter()
                                .any(|k| k.kind == "module" && k.name == *c))
                });
                let line = m.line as usize;
                syms.push(Sym {
                    name: m.name.clone(),
                    label: match container {
                        Some(c) => format!("{}::{}", short(c), m.name),
                        None => m.name.clone(),
                    },
                    container: m.container.clone(),
                    class: false,
                    from: extend_over_docs(lines, line),
                    line,
                    end: m.end_line.map_or(line, |e| e as usize).max(line),
                });
            }
            for c in graph.containers.iter().filter(|c| c.kind != "module") {
                let line = c.line as usize;
                syms.push(Sym {
                    name: short(&c.name).to_owned(),
                    container: None,
                    label: short(&c.name).to_owned(),
                    class: true,
                    from: extend_over_docs(lines, line),
                    line,
                    end: (c.end_line as usize).max(line),
                });
            }
        }
        Self { syms }
    }

    /// A fájl szövegéből (a nyelv elemzőjével; ismeretlen nyelvnél üres).
    pub fn of(rel: &str, text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let analysis = crate::analysis::Analyzer::shared().analyze_text(Path::new(rel), text);
        Self::new(
            rel,
            analysis.as_ref().map(|a| &a.graph),
            &split_lines(text).0,
        )
    }

    /// A sort tartalmazó legszűkebb szimbólum (azonos méretnél a metódus).
    fn innermost(&self, line: usize) -> Option<&Sym> {
        self.syms
            .iter()
            .filter(|s| s.holds(line, line))
            .min_by_key(|s| (s.end - s.from, s.class))
    }

    /// `in Billing::cancel L40-58`; a legfelső szinten semmi. Két egymást nem tartalmazó szimbólumon átívelő
    /// tartománynál `⚠` jelzés, egyébként (felső szint, osztály és tagja) `in A … B`. `skip_class`: a cím már ezt
    /// az osztályt nevezte meg.
    pub fn note(&self, from: usize, to: usize, skip_class: Option<&str>) -> Option<String> {
        let (first, last) = (self.innermost(from), self.innermost(to));
        let text = match (first, last) {
            (None, None) => return None,
            (Some(a), Some(b)) if a.label == b.label && a.line == b.line => {
                if a.class && skip_class.is_some_and(|c| short(c) == a.name) {
                    return None;
                }
                a.described()
            }
            (Some(a), Some(b)) if !a.holds(b.line, b.end) && !b.holds(a.line, a.end) => {
                return Some(crate::tf!(
                    "⚠ spans {} … {}",
                    "⚠ átível: {} … {}",
                    a.described(),
                    b.described()
                ));
            }
            (a, b) => {
                let top = || crate::t!("top level", "felső szint").to_owned();
                format!(
                    "{} … {}",
                    a.map_or_else(top, Sym::described),
                    b.map_or_else(top, Sym::described)
                )
            }
        };
        Some(crate::tf!("in {}", "itt: {}", text))
    }

    /// A rögzítés nevéhez illő szimbólumok: `Osztály::metódus` (vagy `Osztály.metódus`), osztálynév, metódusnév.
    fn named(&self, spec: &str) -> Vec<&Sym> {
        let in_class = |s: &Sym, class: &str| {
            s.container
                .as_deref()
                .is_some_and(|own| own == class || short(own) == short(class))
        };
        if let Some((class, name)) = spec.rsplit_once("::") {
            return self.pick(|s| !s.class && s.name == name && in_class(s, class));
        }
        let classes = self.pick(|s| s.class && s.name == short(spec));
        if !classes.is_empty() {
            return classes;
        }
        let exact = self.pick(|s| !s.class && s.name == spec);
        if !exact.is_empty() {
            return exact;
        }
        if let Some((class, name)) = spec.rsplit_once('.') {
            let dotted = self.pick(|s| !s.class && s.name == name && in_class(s, class));
            if !dotted.is_empty() {
                return dotted;
            }
        }
        let tail = format!(".{spec}");
        self.pick(|s| !s.class && s.name.ends_with(&tail))
    }

    fn pick(&self, matches: impl Fn(&Sym) -> bool) -> Vec<&Sym> {
        self.syms.iter().filter(|s| matches(s)).collect()
    }

    /// A `from..=to` sorok a `spec` szimbólumon belül vannak-e; különben a hiba megnevezi, hol vannak valójában, és hol
    /// van a várt szimbólum. A fájlnevet a hívó teszi a hiba elé.
    pub fn pin(&self, spec: &str, from: usize, to: usize) -> GenResult<()> {
        if self.syms.is_empty() {
            return Err(GenError::new(crate::tf!(
                "no symbols to pin `{}` to — drop the pin",
                "nincs szimbólum, amihez a `{}` rögzíthető — hagyd el a rögzítést",
                spec
            )));
        }
        let named = self.named(spec);
        let mut labels: Vec<&str> = named.iter().map(|s| s.label.as_str()).collect();
        labels.sort_unstable();
        labels.dedup();
        if labels.len() > 1 && !named.iter().all(|s| s.class) {
            return Err(GenError::new(crate::tf!(
                "`{}` is ambiguous: {} — use Class::method",
                "a(z) `{}` nem egyértelmű: {} — Osztály::metódus alakban add meg",
                spec,
                named
                    .iter()
                    .map(|s| s.described())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        if named.iter().any(|s| s.holds(from, to)) {
            return Ok(());
        }
        Err(GenError::new(crate::tf!(
            "{} — fix the lines or the pinned name",
            "{} — javítsd a sorokat vagy a rögzített nevet",
            self.refusal(spec, &named, from, to)
        ))
        .with_kind(Kind::Changed))
    }

    /// Miért nincs a tartomány a rögzített szimbólumon belül: túlnyúlik a végén, előtte kezdődik, vagy máshol van.
    fn refusal(&self, spec: &str, named: &[&Sym], from: usize, to: usize) -> String {
        let lines = if to > from {
            format!("L{from}-{to}")
        } else {
            format!("L{from}")
        };
        let top = || crate::t!("top level", "felső szint").to_owned();
        // egy szimbólumon belül a puszta osztálysor metóduson kívüli
        let at = |s: Option<&Sym>| match s {
            None => top(),
            Some(s) if s.class => crate::tf!(
                "{}, outside any method",
                "{}, metóduson kívül",
                s.described()
            ),
            Some(s) => s.described(),
        };
        let (first, last) = (self.innermost(from), self.innermost(to));
        if let Some(s) = named.iter().find(|s| from <= s.end && s.from <= to) {
            if s.from <= from {
                return crate::tf!(
                    "{} runs past the end of `{}` ({}) into {}",
                    "{} túlnyúlik a(z) `{}` ({}) végén, ide: {}",
                    lines,
                    spec,
                    s.range(),
                    at(last)
                );
            }
            if to <= s.end {
                return crate::tf!(
                    "{} starts before `{}` ({}), in {}",
                    "{} a(z) `{}` ({}) előtt kezdődik, itt: {}",
                    lines,
                    spec,
                    s.range(),
                    at(first)
                );
            }
        }
        let expected = named.first().map_or_else(
            || crate::t!("not found", "nem található").to_owned(),
            |s| s.range(),
        );
        if first.map(|s| (s.line, s.end)) != last.map(|s| (s.line, s.end)) {
            return crate::tf!(
                "{} is not inside `{}` ({}), it is in {} … {}",
                "{} nincs a(z) `{}` belsejében ({}), hanem itt: {} … {}",
                lines,
                spec,
                expected,
                first.map_or_else(top, Sym::described),
                last.map_or_else(top, Sym::described)
            );
        }
        if first.is_some_and(|s| s.class) {
            return crate::tf!(
                "{} is not inside `{}` ({}): it is in {}",
                "{} nincs a(z) `{}` belsejében ({}): itt van: {}",
                lines,
                spec,
                expected,
                at(first)
            );
        }
        crate::tf!(
            "{} is not inside `{}` ({}), it is in {}",
            "{} nincs a(z) `{}` belsejében ({}), hanem itt: {}",
            lines,
            spec,
            expected,
            at(first)
        )
    }
}

/// A `gen`-kérés címzett sorai: `(fájl, első, utolsó, az `--into` osztálya)`; szimbólum-címnél (és sor nélkül) semmi.
fn addressed(request: &GenRequest) -> Option<(&str, usize, usize, Option<&str>)> {
    match &request.target {
        Target::Replace {
            file,
            at: ReplaceAt::Lines(a, b),
            ..
        } => Some((file, *a, *b, None)),
        Target::Into {
            file, class, place, ..
        } => {
            let line = match place {
                // a Vue / HTML generátor az `--at`-et nem használja
                Place::Line(n) if !super::wants_vue(request) => *n,
                Place::After(at) => at.strip_prefix('L')?.parse().ok()?,
                _ => return None,
            };
            Some((file, line, line, class.as_deref()))
        }
        _ => None,
    }
}

/// Egy `gen`-futás a rögzítés őrével (írás előtt) és a befoglaló szimbólum jegyzetével (a kimenet második sora).
pub fn run_pinned(
    env: Env<'_>,
    request: &GenRequest,
    pin: Option<&str>,
    run: impl FnOnce() -> GenResult<Output>,
) -> GenResult<Output> {
    let Some((file, from, to, class)) = addressed(request) else {
        return run();
    };
    // hiányzó / rossz célfájlt a generátor maga jelent
    let Some((rel, text)) = super::target::rel(env.root, file)
        .ok()
        .and_then(|rel| env.fs.read(&env.root.join(&rel)).ok().map(|t| (rel, t)))
    else {
        return run();
    };
    let symbols = Symbols::of(&rel, &text);
    // a fájlon kívüli tartományt is a generátor jelenti
    if let Some(pin) = pin
        && from >= 1
        && from <= to
        && to <= split_lines(&text).0.len()
    {
        symbols
            .pin(pin, from, to)
            .map_err(|e| GenError::new(format!("{rel}: {}", e.message())).with_kind(e.kind()))?;
    }
    let note = symbols.note(from, to, class);
    let mut output = run()?;
    if let Some(note) = note {
        let at = output.lines.len().min(1);
        output.lines.insert(at, note);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::Path;

    use super::*;
    use crate::generate::testing::{FixedClock, MemFs, ROOT};
    use crate::generate::{Generator, Mode, PhpEmitter};

    /// Két metódus azonos őr-feltétellel; `cancel` L5-11, `refund` L13-19, osztályszintű sor: 21.
    const BILLING: &str = "<?php

class Billing
{
    public function cancel(Order $o): void
    {
        if (! $o->open) {
            return;
        }
        $o->cancel();
    }

    public function refund(Order $o): void
    {
        if (! $o->open) {
            return;
        }
        $o->refund();
    }

    private int $n = 0;
}
";

    /// Mint a `BILLING`, rebase után: a két metódus helyet cserélt, a 7-9. sor a `refund`-é.
    fn swapped() -> String {
        BILLING
            .replace("function cancel", "function TMP")
            .replace("function refund", "function cancel")
            .replace("function TMP", "function refund")
    }

    fn guard_sha(text: &str) -> String {
        let lines = split_lines(text).0;
        crate::update::checksum::sha256_hex(
            crate::generate::edit::range_text(&lines, 7, 9).as_bytes(),
        )
    }

    fn replace_guard(expect: Option<String>, mode: Mode) -> GenRequest {
        GenRequest {
            expr: "php{return;}".to_owned(),
            mode,
            target: Target::Replace {
                file: "app/Billing.php".into(),
                at: ReplaceAt::Lines(7, 9),
                expect,
            },
        }
    }

    fn run(fs: &MemFs, request: &GenRequest, pin: Option<&str>) -> GenResult<Output> {
        let clock = FixedClock(Cell::new(1_000));
        let env = Env {
            root: Path::new(ROOT),
            fs,
            clock: &clock,
        };
        run_pinned(env, request, pin, || {
            Generator::new(env, PhpEmitter).run(request)
        })
    }

    #[test]
    fn the_pin_refuses_an_identical_clause_that_moved_into_the_lines() {
        let moved = swapped();
        let sha = guard_sha(BILLING);
        assert_eq!(sha, guard_sha(&moved), "the text is the same");
        let fs = MemFs::with(&[("app/Billing.php", moved.as_str())]);
        let request = replace_guard(Some(sha[..12].to_owned()), Mode::Write);
        let err = run(&fs, &request, Some("Billing::cancel")).unwrap_err();
        assert_eq!(err.kind(), Kind::Changed);
        for part in ["L7-9", "Billing::cancel", "L13-19", "Billing::refund L5-11"] {
            assert!(err.message().contains(part), "{part}: {err}");
            assert!(
                err.message().starts_with("app/Billing.php: L7-9 is not"),
                "{err}"
            );
        }
        assert_eq!(fs.get("app/Billing.php").unwrap(), moved);
        // rögzítés nélkül az `--expect` átengedi
        assert!(run(&fs, &request, None).is_ok());
    }

    #[test]
    fn a_matching_pin_writes_and_the_report_names_the_symbol() {
        for pin in ["Billing::cancel", "cancel", "Billing"] {
            let fs = MemFs::with(&[("app/Billing.php", BILLING)]);
            let dry = run(&fs, &replace_guard(None, Mode::Dry), Some(pin)).unwrap();
            assert!(dry.lines[0].starts_with('→'), "{dry:?}");
            assert!(dry.lines[1].ends_with("Billing::cancel L5-11"), "{dry:?}");
            let out = run(&fs, &replace_guard(None, Mode::Write), Some(pin)).unwrap();
            assert!(out.lines[1].ends_with("Billing::cancel L5-11"), "{out:?}");
        }
    }

    #[test]
    fn notes_cover_spans_class_lines_top_level_and_other_languages() {
        let symbols = Symbols::of("app/Billing.php", BILLING);
        let spanning = symbols.note(8, 16, None).unwrap();
        assert_eq!(
            spanning,
            "⚠ spans Billing::cancel L5-11 … Billing::refund L13-19"
        );
        assert!(
            symbols
                .note(21, 21, None)
                .unwrap()
                .ends_with("Billing L3-22")
        );
        assert_eq!(symbols.note(21, 21, Some("Billing")), None);
        assert_eq!(symbols.note(1, 2, None), None);
        assert!(symbols.pin("Billing::nothing", 7, 9).is_err());
        assert!(
            Symbols::of("notes.txt", "a\nb\n")
                .note(1, 1, None)
                .is_none()
        );
        assert!(Symbols::of("notes.txt", "a\n").pin("a", 1, 1).is_err());
        for (file, text, line, end) in [
            ("src/x.rs", "fn a() {\n    one();\n}\n", 2, " a L1-3"),
            (
                "a.py",
                "class A:\n    def f(self):\n        pass\n",
                3,
                " A::f L2-3",
            ),
            (
                "a.ts",
                "class A {\n  f() {\n    return 1\n  }\n}\n",
                3,
                " A::f L2-4",
            ),
        ] {
            let note = Symbols::of(file, text).note(line, line, None).unwrap();
            assert!(note.ends_with(end), "{file}: {note}");
        }
    }

    #[test]
    fn a_refused_pin_says_how_the_lines_miss_the_symbol() {
        let symbols = Symbols::of("app/Billing.php", BILLING);
        for (pin, from, to, expected) in [
            (
                "Billing::cancel",
                9,
                14,
                "L9-14 runs past the end of `Billing::cancel` (L5-11) into Billing::refund L13-19",
            ),
            (
                "Billing::refund",
                9,
                14,
                "L9-14 starts before `Billing::refund` (L13-19), in Billing::cancel L5-11",
            ),
            (
                "Billing::cancel",
                12,
                12,
                "L12 is not inside `Billing::cancel` (L5-11): it is in Billing L3-22, outside any method",
            ),
        ] {
            let err = symbols.pin(pin, from, to).unwrap_err();
            assert_eq!(
                err.message(),
                format!("{expected} — fix the lines or the pinned name")
            );
        }
    }
}
