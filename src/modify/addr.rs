//! A címek feloldása a régi (látott) sorokon — Strategy minta: a metódus-törzs és az osztály vége nyelvenként más
//! alakú (`Braces`: `{ … }`, `Indented`: Python `def …:` + behúzott blokk), a `shape_for` választja ki a fájl
//! kiterjesztéséből. A metódusok és osztályok helyét a nyelvi elemző gráfja adja (`FileGraph`), így minden támogatott
//! nyelven ugyanúgy működik.

use crate::generate::error::{GenError, GenResult, Kind};
use crate::model::{FileGraph, Method};

use super::dsl::{Action, Addr, Edit};
use super::indent::{first_indent, leading, opens_block};

/// A feloldott hely: a régi sorok `[start, end)` tartománya (0-alapú; beszúrásnál `start == end` a beszúrási pont),
/// a tartalom alap-behúzása, a metódus neve (a jelentéshez), és hogy a beszúrt blokk elé / mögé üres sor kell-e.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub start: usize,
    pub end: usize,
    pub base: String,
    pub label: Option<String>,
    pub pad_before: bool,
    pub pad_after: bool,
    /// Szöveges (nem kód) fájl beszúrása: a tartalom szó szerint kerül be (se behúzás-levágás, se -másolás).
    pub verbatim: bool,
    /// `.env*` fájl: a hibaüzenet nem idézheti a sorokat (titkok).
    pub secret: bool,
    /// A címzett sorok szimbóluma (`in …`, sor- és regex-címnél): a sikertelen `s///` hibája idézi.
    pub within: Option<String>,
}

impl Target {
    fn lines(start: usize, end: usize, base: String) -> Self {
        Self {
            start,
            end,
            base,
            label: None,
            pad_before: false,
            pad_after: false,
            verbatim: false,
            secret: false,
            within: None,
        }
    }

    fn point(at: usize, base: String) -> Self {
        Self::lines(at, at, base)
    }

    fn labeled(mut self, label: Option<String>) -> Self {
        self.label = label;
        self
    }
}

/// A metódus-törzs és az osztály vége egy nyelvben.
pub trait BodyShape {
    /// A törzs sorai `[start, end)` (0-alapú), a metódus `[sig, end)` tartományán belül; egysoros törzsre `None`.
    fn body(&self, lines: &[String], sig: usize, end: usize) -> Option<(usize, usize)>;
    /// Az osztály végén a beszúrási pont (a záró `}` elé, ill. a blokk után), az osztály `[start, end)` tartományából.
    fn class_end(&self, lines: &[String], start: usize, end: usize) -> usize;
}

/// `{ … }` nyelvek: PHP, JS/TS/Vue, Rust, Go, Swift, Kotlin, Java, C#.
pub struct Braces;

impl BodyShape for Braces {
    fn body(&self, lines: &[String], sig: usize, end: usize) -> Option<(usize, usize)> {
        // a törzset nyitó `{`: az első sor, amely `{`-vel végződik (a paraméterek alapértéke — `= {}` — nem az);
        // ennek híján az első sor, amelyben van `{`
        let open = (sig..end)
            .find(|&i| code_of(&lines[i]).ends_with('{'))
            .or_else(|| (sig..end).find(|&i| lines[i].contains('{')))?;
        // kifejezés-törzsű nyíl (`const f = () => use(…, (x) => {`): nincs saját `{}` törzse, a beágyazott blokk nem az övé
        if expression_arrow(&lines[sig..=open.min(end.saturating_sub(1))]) {
            return None;
        }
        let close = end.checked_sub(1)?;
        if open >= close {
            return None;
        }
        let body_end = if lines[close].trim_start().starts_with('}') {
            close
        } else {
            end
        };
        Some((open + 1, body_end))
    }

    fn class_end(&self, lines: &[String], start: usize, end: usize) -> usize {
        let close = end.saturating_sub(1).max(start);
        if lines
            .get(close)
            .is_some_and(|l| l.trim_start().starts_with('}'))
        {
            close
        } else {
            end
        }
    }
}

/// Behúzással tagolt nyelvek (Python): a fej `:`-tal zárul, a törzs a behúzott blokk.
pub struct Indented;

impl BodyShape for Indented {
    fn body(&self, lines: &[String], sig: usize, end: usize) -> Option<(usize, usize)> {
        let head = (sig..end).find(|&i| code_of(&lines[i]).ends_with(':'))?;
        (head + 1 < end).then_some((head + 1, end))
    }

    fn class_end(&self, _lines: &[String], _start: usize, end: usize) -> usize {
        end
    }
}

/// Az utolsó, nulladik zárójel-mélységű `=>` után nem `{` áll: kifejezés-törzsű nyíl-függvény.
fn expression_arrow(head: &[String]) -> bool {
    let mut depth = 0i32;
    let mut after = String::new();
    let mut seen = false;
    let text: Vec<char> = head
        .iter()
        .flat_map(|l| code_of(l).chars().chain(std::iter::once(' ')))
        .collect();
    for (i, &c) in text.iter().enumerate() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 && text.get(i + 1) == Some(&'>') => {
                seen = true;
                after = text[i + 2..].iter().collect();
            }
            _ => {}
        }
    }
    seen && !after.trim_start().starts_with('{')
}
/// A sor kódja a záró megjegyzés nélkül, a végéről levágott szóközökkel.
fn code_of(line: &str) -> &str {
    let trimmed = line.trim_end();
    let cut = ["//", " #"]
        .iter()
        .filter_map(|marker| trimmed.find(marker))
        .min()
        .unwrap_or(trimmed.len());
    trimmed[..cut].trim_end()
}

/// A fájl kiterjesztése szerinti stratégia.
pub fn shape_for(path: &str) -> Box<dyn BodyShape> {
    if path.ends_with(".py") || path.ends_with(".pyi") {
        Box::new(Indented)
    } else {
        Box::new(Braces)
    }
}

/// A feloldáshoz szükséges környezet.
pub struct Scope<'a> {
    pub lines: &'a [String],
    /// A valódi sorok száma (a záró újsor utáni üres elem nélkül).
    pub count: usize,
    pub graph: Option<&'a FileGraph>,
    pub shape: &'a dyn BodyShape,
    pub unit: &'a str,
    /// A feloldás közben keletkezett megjegyzések (pl. a fájl végére vágott tartomány), a jelentésbe kerülnek.
    pub notes: std::cell::RefCell<Vec<String>>,
}

fn bad(edit: &Edit, en: String, hu: String) -> GenError {
    GenError::new(crate::tf!(
        "edits L{}: {}",
        "edits L{}: {}",
        edit.input_line,
        crate::i18n::tr(en, hu)
    ))
    .with_kind(Kind::NotFound)
}

impl Scope<'_> {
    /// A cím feloldása a művelethez illő célhellyé.
    pub fn resolve(&self, edit: &Edit) -> GenResult<Target> {
        match &edit.addr {
            Addr::Start => Ok(Target::point(0, String::new())),
            Addr::End => Ok(Target::point(self.count, String::new())),
            Addr::Lines(a, b) => {
                let mut b = *b;
                if *a > self.count {
                    return Err(self.past_end(edit, *a));
                }
                if b > self.count {
                    // a `1-$` a fájl végéig; a végén túli tartomány megjegyzéssel a fájl végére vágódik
                    if b != usize::MAX {
                        self.notes.borrow_mut().push(crate::tf!(
                            "note: L{}-{} clamped to L{}-{} (end of file)",
                            "megjegyzés: az L{}-{} az L{}-{}-re vágva (a fájl vége)",
                            a,
                            b,
                            a,
                            self.count
                        ));
                    }
                    b = self.count;
                }
                Ok(self.around(edit, a - 1, b, None))
            }
            Addr::Method(name) => {
                let method = self.method(edit, name)?;
                let (sig, end) = self.method_span(edit, method)?;
                // a TS túlterhelés-szignatúrák (`f(a): T;`) a megvalósítással együtt mozognak / törlődnek
                let sig0 = self.overload_start(sig, &method.name);
                let label = Some(display(method));
                Ok(match edit.action {
                    // új tag a metódus után / elé: üres sorral elválasztva, a metódus behúzásával
                    Action::After(_) => Target {
                        pad_before: true,
                        ..Target::point(end, leading(&self.lines[sig]).to_owned())
                    }
                    .labeled(label),
                    Action::Before(_) => Target {
                        pad_after: true,
                        ..Target::point(self.lead_start(sig0), leading(&self.lines[sig]).to_owned())
                    }
                    .labeled(label),
                    // a törléskor a docblock és egy határoló üres sor is megy
                    Action::Delete => {
                        let mut start = self.lead_start(sig0);
                        let mut stop = end;
                        // egy határoló üres sor is megy: a mögötte lévő, ha az is üres, különben az előtte lévő
                        // (az osztály utolsó tagjánál a `}` elől) — így nem marad dupla vagy árva üres sor
                        if start > 0 && self.lines[start - 1].trim().is_empty() {
                            if end < self.count && self.lines[end].trim().is_empty() {
                                stop += 1;
                            } else {
                                start -= 1;
                            }
                        }
                        Target::lines(start, stop, String::new()).labeled(label)
                    }
                    _ => Target::lines(sig0, end, leading(&self.lines[sig]).to_owned())
                        .labeled(label),
                })
            }
            Addr::Body(name) => {
                let method = self.method(edit, name)?;
                let (sig, end) = self.method_span(edit, method)?;
                let Some((start, stop)) = self.shape.body(self.lines, sig, end) else {
                    return Err(bad(
                        edit,
                        format!(
                            "{name} has no multi-line body — replace the whole method (`@@ {name} =`)"
                        ),
                        format!(
                            "a(z) {name} törzse nem többsoros — cseréld az egész metódust (`@@ {name} =`)"
                        ),
                    ));
                };
                let base = if (start..stop).any(|i| !self.lines[i].trim().is_empty()) {
                    first_indent(&self.lines[..stop], start)
                } else {
                    format!("{}{}", leading(&self.lines[sig]), self.unit)
                };
                let label = Some(display(method));
                Ok(match edit.action {
                    Action::After(_) => Target::point(stop, base).labeled(label),
                    Action::Before(_) => Target::point(start, base).labeled(label),
                    _ => Target::lines(start, stop, base).labeled(label),
                })
            }
            Addr::MethodLines(name, a, b) => {
                let method = self.method(edit, name)?;
                let (sig, end) = self.method_span(edit, method)?;
                let b = if *b == usize::MAX { end - sig } else { *b };
                let (start, stop) = (sig + a - 1, sig + b);
                if stop > end {
                    return Err(bad(
                        edit,
                        format!("{name} has only {} lines", end - sig),
                        format!("a(z) {name} csak {} soros", end - sig),
                    ));
                }
                Ok(self.around(edit, start, stop, Some(display(method))))
            }
            Addr::Regex {
                scope,
                pattern,
                offset,
            } => {
                let re = regex::Regex::new(pattern).map_err(|e| {
                    bad(edit, format!("bad regex: {e}"), format!("hibás regex: {e}"))
                })?;
                let (from, to) = match scope {
                    None => (0, self.count),
                    Some(name) => {
                        let method = self.method(edit, name)?;
                        let (sig, end) = self.method_span(edit, method)?;
                        self.shape.body(self.lines, sig, end).unwrap_or((sig, end))
                    }
                };
                let hits: Vec<usize> = (from..to.min(self.count))
                    .filter(|&i| re.is_match(&self.lines[i]))
                    .collect();
                let first = match hits.as_slice() {
                    [] => {
                        return Err(bad(
                            edit,
                            format!("no line matches /{pattern}/"),
                            format!("nincs sor, amely illeszkedik: /{pattern}/"),
                        ));
                    }
                    [first, ..] if scope.is_some() => *first,
                    [one] => *one,
                    many => {
                        let mut shown: Vec<String> =
                            many.iter().take(5).map(|i| format!("L{}", i + 1)).collect();
                        if many.len() > 5 {
                            shown.push(format!("+{}", many.len() - 5));
                        }
                        return Err(bad(
                            edit,
                            format!(
                                "/{pattern}/ matches {} lines ({}) — make it unique or use a line number",
                                many.len(),
                                shown.join(" ")
                            ),
                            format!(
                                "a /{pattern}/ {} sorra illeszkedik ({}) — pontosítsd, vagy adj sorszámot",
                                many.len(),
                                shown.join(" ")
                            ),
                        ));
                    }
                };
                let line = first + offset;
                if line >= self.count {
                    return Err(self.past_end(edit, line + 1));
                }
                Ok(self.around(edit, line, line + 1, None))
            }
            Addr::Item(name) => self.item(edit, name),
            Addr::TopEnd => {
                // a záró (behúzatlan) `mod tests` — attribútumaival — elé; ha nincs, az utolsó nem üres sor után
                let tests = (0..self.count).rev().find(|&i| {
                    let line = self.lines[i].as_str();
                    let rest = line.strip_prefix("pub ").unwrap_or(line);
                    rest.strip_prefix("mod tests")
                        .is_some_and(|t| t.is_empty() || t.starts_with([' ', ';', '{']))
                });
                let mut at = tests.map_or(self.count, |i| self.lead_start(i));
                while at > 0 && self.lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                Ok(Target {
                    pad_before: at > 0,
                    ..Target::point(at, String::new())
                }
                .labeled(Some("mod$".to_owned())))
            }
            Addr::ClassEnd(name) => {
                let Some(graph) = self.graph else {
                    return Err(no_symbols(edit));
                };
                let plain = name.rsplit(['\\', '.']).next().unwrap_or(name);
                let found: Vec<_> = graph
                    .containers
                    .iter()
                    .filter(|c| c.name == plain || c.name.rsplit(['\\', '.']).next() == Some(plain))
                    .collect();
                let [class] = found.as_slice() else {
                    return Err(if found.is_empty() {
                        bad(
                            edit,
                            format!("no class `{name}` in this file"),
                            format!("nincs `{name}` osztály ebben a fájlban"),
                        )
                    } else {
                        bad(
                            edit,
                            format!("`{name}` is ambiguous here"),
                            format!("a(z) `{name}` itt nem egyértelmű"),
                        )
                    });
                };
                let start = (class.line as usize).saturating_sub(1);
                let end = (class.end_line as usize).min(self.count);
                let at = self.shape.class_end(self.lines, start, end);
                let member = self
                    .first_member_indent(start, at)
                    .unwrap_or_else(|| format!("{}{}", leading(&self.lines[start]), self.unit));
                // új tag az osztály végén: üres sor választja el az előző tagtól (ha az nem maga a nyitó sor)
                let prev = (start..at)
                    .rev()
                    .find(|&i| !self.lines[i].trim().is_empty());
                let pad = prev.is_some_and(|i| i != start && !opens_block(&self.lines[i]));
                Ok(Target {
                    pad_before: pad,
                    ..Target::point(at, member)
                }
                .labeled(Some(format!(
                    "{}$",
                    class.name.rsplit(['\\', '.']).next().unwrap_or(&class.name)
                ))))
            }
        }
    }

    /// `line is past the end` hiba (1-alapú sorszámmal).
    fn past_end(&self, edit: &Edit, line: usize) -> GenError {
        bad(
            edit,
            format!(
                "line {line} is past the end of the file ({} lines)",
                self.count
            ),
            format!("a {line}. sor a fájl végén túl van ({} sor)", self.count),
        )
    }

    /// `name>` / `name<`: az egész elem (függvény, metódus, struct, enum, impl) után / elé; a metódus a `Method`
    /// címmel azonos, a típus a gráf container-e.
    fn item(&self, edit: &Edit, name: &str) -> GenResult<Target> {
        let method_error = match self.method(edit, name) {
            Ok(_) => {
                let as_method = Edit {
                    addr: Addr::Method(name.to_owned()),
                    action: edit.action.clone(),
                    input_line: edit.input_line,
                    pin: None,
                };
                return self.resolve(&as_method);
            }
            Err(e) => e,
        };
        let Some(graph) = self.graph else {
            return Err(method_error);
        };
        let plain = name.rsplit(['\\', '.', ':']).next().unwrap_or(name);
        let found: Vec<_> = graph
            .containers
            .iter()
            .filter(|c| c.name == plain || c.name.rsplit(['\\', '.']).next() == Some(plain))
            .collect();
        let [class] = found.as_slice() else {
            return Err(if found.is_empty() {
                method_error
            } else {
                let lines: Vec<String> = found.iter().map(|c| format!("L{}", c.line)).collect();
                bad(
                    edit,
                    format!("`{name}` is ambiguous here ({})", lines.join(" ")),
                    format!("a(z) `{name}` itt nem egyértelmű ({})", lines.join(" ")),
                )
            });
        };
        let start = (class.line as usize).saturating_sub(1);
        let end = (class.end_line as usize).min(self.count).max(start + 1);
        let indent = leading(&self.lines[start]).to_owned();
        let label = Some(format!("{plain}{{}}"));
        Ok(match edit.action {
            Action::Before(_) => Target {
                pad_after: true,
                ..Target::point(self.lead_start(start), indent)
            }
            .labeled(label),
            _ => Target {
                pad_before: true,
                ..Target::point(end, indent)
            }
            .labeled(label),
        })
    }

    /// Az `after` beszúrás behúzása: az utolsó sor előtti nem üres sor (üres sor után a környező blokké),
    /// egy fluens lánc (`->x()`, `.x()`) folytatósorai helyett az utasítás első sorának behúzása.
    fn after_indent(&self, last: usize) -> String {
        let mut i = last;
        while i > 0 && self.lines[i].trim().is_empty() {
            i -= 1;
        }
        while i > 0 {
            let t = self.lines[i].trim_start();
            let chained = t.starts_with("->")
                || t.starts_with("?->")
                || t.starts_with("?.")
                || (t.starts_with('.') && !t.starts_with(".."));
            if !chained {
                break;
            }
            match (0..i).rev().find(|&j| !self.lines[j].trim().is_empty()) {
                Some(j) => i = j,
                None => break,
            }
        }
        let mut base = leading(&self.lines[i]).to_owned();
        // a blokkot nyitó sor után (és csak ha a beszúrás közvetlenül utána / üres sor után jön) mélyebben
        if opens_block(&self.lines[i]) {
            base.push_str(self.unit);
        }
        base
    }
    /// Sortartomány-cím a művelethez: csere / törlés / csere-szöveg a tartományon; beszúrás utána / elé.
    fn around(&self, edit: &Edit, start: usize, end: usize, label: Option<String>) -> Target {
        match edit.action {
            Action::After(_) => {
                let base = self.after_indent(end - 1);
                Target::point(end, base).labeled(label)
            }
            Action::Before(_) => {
                Target::point(start, first_indent(self.lines, start)).labeled(label)
            }
            _ => {
                let base = if (start..end).any(|i| !self.lines[i].trim().is_empty()) {
                    first_indent(&self.lines[..end], start)
                } else {
                    first_indent(self.lines, end)
                };
                Target::lines(start, end, base).labeled(label)
            }
        }
    }

    /// Az osztály első tagjának behúzása (a nyitó sor utáni első nem üres sor), ha van.
    fn first_member_indent(&self, start: usize, at: usize) -> Option<String> {
        // az osztály fejének behúzása (attribútum / `{` / modifikátor-sorok nem tagok): csak a mélyebb sor tag
        let head = leading(&self.lines[start]).len();
        (start + 1..at)
            .find(|&i| {
                !matches!(self.lines[i].trim(), "" | "{") && leading(&self.lines[i]).len() > head
            })
            .map(|i| leading(&self.lines[i]).to_owned())
    }

    /// A metódus `[aláírás, vég)` tartománya (0-alapú).
    fn method_span(&self, edit: &Edit, method: &Method) -> GenResult<(usize, usize)> {
        let sig = (method.line as usize).saturating_sub(1);
        let Some(end) = method.end_line.map(|e| (e as usize).min(self.count)) else {
            return Err(bad(
                edit,
                format!("the end of {} is not known — use a line range", method.name),
                format!(
                    "a(z) {} vége nem ismert — sortartományt adj meg",
                    method.name
                ),
            ));
        };
        Ok((sig, end.max(sig + 1)))
    }

    /// A metódus előtti, azonos nevű, `;`-re végződő szignatúra-sorok (TS túlterhelések) kezdete.
    fn overload_start(&self, sig: usize, name: &str) -> usize {
        let base = name.split('@').next().unwrap_or(name);
        let base = base.rsplit('.').next().unwrap_or(base);
        let (call, generic) = (format!("{base}("), format!("{base}<"));
        let mut start = sig;
        while start > 0 {
            let t = self.lines[start - 1].trim();
            let named = t.contains(&call) || t.contains(&generic);
            if t.ends_with(';') && t.contains("):") && named && !t.contains('{') {
                start -= 1;
            } else {
                break;
            }
        }
        start
    }

    /// A metódus előtti docblock / attribútum / dekorátor / megjegyzés-sorok kezdete.
    fn lead_start(&self, sig: usize) -> usize {
        let mut start = sig;
        while start > 0 {
            let line = self.lines[start - 1].trim_start();
            let lead = line.starts_with("/**")
                || line.starts_with("/*")
                || line.starts_with('*')
                || line.starts_with("//")
                || line.starts_with("#[")
                || line.starts_with('@')
                || (line.starts_with('#') && !line.starts_with("#!"));
            if !lead || line.is_empty() {
                break;
            }
            start -= 1;
        }
        start
    }

    /// A metódus a név szerint (`charge`, `Pay::charge`, `Pay.charge`); nem egyértelmű vagy nincs ilyen: hiba.
    fn method(&self, edit: &Edit, spec: &str) -> GenResult<&Method> {
        let Some(graph) = self.graph else {
            return Err(no_symbols(edit));
        };
        let name = spec
            .rsplit_once("::")
            .or_else(|| spec.rsplit_once('.'))
            .map_or(spec, |(_, n)| n);
        // a név: pontos egyezés (`down`, `authService.destroy`), a modulnévvel (`my-svc::authService.destroy`),
        // az `Osztály::név` / `Osztály.név` alak, végül a pontozott név utolsó tagja (`destroy`, `handleSubmit`)
        let plain = |s: &str| s.rsplit(['\\', '.']).next().unwrap_or(s).to_owned();
        let in_class = |m: &Method, c: &str| {
            m.container
                .as_deref()
                .is_some_and(|own| own == c || plain(own) == c)
        };
        let usable: Vec<&Method> = graph
            .methods
            .iter()
            .filter(|m| !m.name.contains('<'))
            .collect();
        let split = |sep: &str| spec.rsplit_once(sep);
        let tiers: [Vec<&Method>; 4] = [
            // `Osztály::név`, a név akár pontozott (`modul::obj.tag`)
            split("::")
                .map(|(c, n)| {
                    usable
                        .iter()
                        .copied()
                        .filter(|m| m.name == n && in_class(m, c))
                        .collect()
                })
                .unwrap_or_else(|| usable.iter().copied().filter(|m| m.name == spec).collect()),
            // `Osztály.név` régi alak (az osztály a tárolója)
            if spec.contains("::") {
                Vec::new()
            } else {
                split(".")
                    .map(|(c, n)| {
                        usable
                            .iter()
                            .copied()
                            .filter(|m| m.name == n && in_class(m, &plain(c)))
                            .collect()
                    })
                    .unwrap_or_default()
            },
            // a pontozott név utolsó tagjai: `destroy` ← `authService.destroy`
            {
                let (c, n) = split("::").map_or((None, spec), |(c, n)| (Some(c), n));
                usable
                    .iter()
                    .copied()
                    .filter(|m| {
                        m.name.ends_with(&format!(".{n}")) && c.is_none_or(|c| in_class(m, c))
                    })
                    .collect()
            },
            Vec::new(),
        ];
        let candidates: Vec<&Method> = tiers
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default();
        match candidates.as_slice() {
            [one] => Ok(one),
            [] => {
                let lower = name.to_ascii_lowercase();
                let mut near: Vec<String> = graph
                    .methods
                    .iter()
                    .filter(|m| {
                        !m.name.contains('<') && m.name.to_ascii_lowercase().contains(&lower)
                    })
                    .map(display)
                    .collect();
                near.dedup();
                near.truncate(5);
                Err(if near.is_empty() {
                    bad(
                        edit,
                        format!("no method `{spec}` in this file"),
                        format!("nincs `{spec}` metódus ebben a fájlban"),
                    )
                } else {
                    bad(
                        edit,
                        format!("no method `{spec}` — did you mean {}?", near.join(", ")),
                        format!(
                            "nincs `{spec}` metódus — erre gondoltál: {}?",
                            near.join(", ")
                        ),
                    )
                })
            }
            many => {
                let list: Vec<String> = many
                    .iter()
                    .map(|m| format!("{} L{}", display(m), m.line))
                    .collect();
                Err(bad(
                    edit,
                    format!(
                        "`{spec}` is ambiguous: {} — use Class::method",
                        list.join(", ")
                    ),
                    format!(
                        "a(z) `{spec}` nem egyértelmű: {} — Osztály::metódus alakban add meg",
                        list.join(", ")
                    ),
                ))
            }
        }
    }
}

fn no_symbols(edit: &Edit) -> GenError {
    bad(
        edit,
        "this file type has no methods to address — use line numbers".to_owned(),
        "ebben a fájltípusban nincs címezhető metódus — sorszámot adj meg".to_owned(),
    )
}

/// `Osztály::metódus` (konténer nélkül a puszta név).
pub fn display(method: &Method) -> String {
    match method.container.as_deref().filter(|c| !c.is_empty()) {
        Some(class) => format!(
            "{}::{}",
            class.rsplit(['\\', '.']).next().unwrap_or(class),
            method.name
        ),
        None => method.name.clone(),
    }
}
