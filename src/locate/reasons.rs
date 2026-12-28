//! Egy fájl indoklás-sorai: az egyezések jelölt (szimbólum) szerint összevonva — ugyanaz a string több soron egy
//! sor, a hívás hívó függvényenként egy sor —, utána a fájl rangja szerinti keretből (`Budget`) annyi, amennyi
//! belefér: előnyben azok, amelyek még nem szereplő kifejezést fednek le. A lista első fájlja kapja a legtöbb sort,
//! és ott pontos definíció nem marad ki; a hátrébb álló fájl csak az új kifejezést lefedő sorait mutatja.

use super::matcher::{Hit, Kind, Symbol};
use super::terms::{Term, short_name, split_member};

/// A lista első fájljának sorkerete.
const TOP_ROWS: usize = 8;
/// A többi ★★★ / ★★ fájl sorkerete.
const MID_ROWS: usize = 3;
/// A ★ fájl sorkerete.
const LOW_ROWS: usize = 1;
/// Az első fájl pontos definíciói a kereten túl is megjelennek, de legfeljebb ennyi sorig.
const EXACT_ROWS_MAX: usize = 12;
/// A hívók mintájából ennyi név jelenik meg az első fájlban, és ennyi a többiben.
const TOP_CALLER_NAMES: usize = 5;
const CALLER_NAMES: usize = 2;
/// Az összevont azonos nevű definíciók (`also in:`) közül ennyi tulajdonos neve jelenik meg.
const ALSO_NAMES: usize = 2;

/// Egy indoklás-sor: a legerősebb fajta, az első jelölt, a lefedett kifejezések és a sorok.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reason {
    pub kind: Kind,
    pub symbol: Symbol,
    pub terms: Vec<usize>,
    pub lines: Vec<u32>,
    /// A sorokkal párhuzamosan: a string-literált tartalmazó függvény (modulszinten `None`).
    pub within: Vec<Option<String>>,
    /// Az ebbe a sorba vont, azonos nevű definíciók tulajdonosai (`also in: Rack, Device`).
    pub also: Vec<String>,
    /// Ugyanezt a célt hívó további függvények, amelyeknek a sora nem fért a keretbe (`+N callers`).
    pub more_callers: usize,
}

/// Egy fájl sorkerete a rangja szerint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    /// Legfeljebb ennyi sor.
    pub rows: usize,
    /// A keret feltölthető-e új kifejezést le nem fedő sorokkal is.
    pub fill: bool,
    /// A lista első fájlja: a pontos definíció a kereten túl is megjelenik, és több hívó-név látszik.
    pub top: bool,
}

impl Budget {
    /// A keret a fájl helye (`first`: a lista első fájlja) és a csillagai szerint: az első fájl 8 sor (és minden
    /// pontos definíciója), a többi ★★★ 3 sor, a ★★ legfeljebb 3 — de csak új kifejezést lefedő — sor, a ★ egy sor.
    pub(crate) fn of(first: bool, stars: &str) -> Self {
        let level = stars.chars().count();
        if first {
            Self {
                rows: TOP_ROWS,
                fill: true,
                top: true,
            }
        } else if level >= 3 {
            Self {
                rows: MID_ROWS,
                fill: true,
                top: false,
            }
        } else if level == 2 {
            Self {
                rows: MID_ROWS,
                fill: false,
                top: false,
            }
        } else {
            Self {
                rows: LOW_ROWS,
                fill: false,
                top: false,
            }
        }
    }

    /// Egyetlen sor, feltöltés nélkül (a `--all` hosszú listájának hátsó fájljai).
    pub(crate) fn one_row() -> Self {
        Self {
            rows: LOW_ROWS,
            fill: false,
            top: false,
        }
    }

    /// Ennyi hívó-név jelenik meg egy definíció sorában.
    pub(crate) fn caller_names(self) -> usize {
        if self.top {
            TOP_CALLER_NAMES
        } else {
            CALLER_NAMES
        }
    }
}

/// A jelölt összevonási kulcsa: a string értéke szerint (sorok összevonva), a hívás a hívó függvény és a cél
/// szerint (minden hívó függvény külön sor), a többi a helye szerint.
fn key(symbol: &Symbol) -> String {
    match symbol {
        Symbol::File => "file".into(),
        Symbol::Dir { name } => format!("d\0{name}"),
        Symbol::Container { name, line, .. } => format!("c\0{name}\0{line}"),
        Symbol::Method {
            container,
            name,
            line,
            ..
        } => format!("m\0{}\0{name}\0{line}", container.as_deref().unwrap_or("")),
        Symbol::Constant { name, line } => format!("k\0{name}\0{line}"),
        Symbol::Property {
            container,
            name,
            line,
        } => format!("p\0{}\0{name}\0{line}", container.as_deref().unwrap_or("")),
        Symbol::Key { name, line } => format!("j\0{name}\0{line}"),
        Symbol::Str { value, .. } => format!("s\0{value}"),
        Symbol::Call { caller, target, .. } => {
            format!("x\0{}\0{target}", caller.as_deref().unwrap_or(""))
        }
        Symbol::Package { name, .. } => format!("g\0{name}"),
        Symbol::Page { page, site, .. } => format!("i\0{page}\0{site}"),
        Symbol::Near { name, line, .. } => format!("n\0{name}\0{line}"),
        Symbol::Together { seed } => format!("t\0{seed}"),
    }
}

fn line_of(symbol: &Symbol) -> u32 {
    match symbol {
        Symbol::File | Symbol::Dir { .. } | Symbol::Together { .. } => 0,
        Symbol::Container { line, .. }
        | Symbol::Method { line, .. }
        | Symbol::Constant { line, .. }
        | Symbol::Property { line, .. }
        | Symbol::Key { line, .. }
        | Symbol::Str { line, .. }
        | Symbol::Call { line, .. }
        | Symbol::Package { line, .. }
        | Symbol::Page { line, .. }
        | Symbol::Near { line, .. } => *line,
    }
}

/// A sor helye a rendezésben: a fajta erőssége; az Inertia-oldal render-helye (string-súlyú egyezés) a
/// név-részletek elé kerül — a szűk keretű fájlban is ez a sor mondja meg, miért van a listán.
fn order(reason: &Reason) -> u8 {
    if matches!(reason.symbol, Symbol::Page { .. }) {
        Kind::FileName as u8
    } else {
        reason.kind as u8
    }
}

/// Az egyezések összevonva, fajta és sor szerint rendezve.
pub(crate) fn group<'a>(hits: impl IntoIterator<Item = &'a Hit>) -> Vec<Reason> {
    let mut keys: Vec<String> = Vec::new();
    let mut out: Vec<Reason> = Vec::new();
    for hit in hits {
        let k = key(&hit.symbol);
        let line = line_of(&hit.symbol);
        let scope = match &hit.symbol {
            Symbol::Str { caller, .. } => caller.clone(),
            _ => None,
        };
        match keys.iter().position(|existing| *existing == k) {
            Some(at) => {
                let reason = &mut out[at];
                reason.kind = reason.kind.min(hit.kind);
                if !reason.terms.contains(&hit.term) {
                    reason.terms.push(hit.term);
                }
                if line > 0 && !reason.lines.contains(&line) {
                    reason.lines.push(line);
                    reason.within.push(scope);
                }
            }
            None => {
                keys.push(k);
                let placed = line > 0;
                out.push(Reason {
                    kind: hit.kind,
                    symbol: hit.symbol.clone(),
                    terms: vec![hit.term],
                    lines: if placed { vec![line] } else { Vec::new() },
                    within: if placed { vec![scope] } else { Vec::new() },
                    also: Vec::new(),
                    more_callers: 0,
                });
            }
        }
    }
    for reason in &mut out {
        reason.terms.sort_unstable();
        // a sorok növekvően, a tartalmazó függvények velük együtt
        let mut sites: Vec<(u32, Option<String>)> = std::mem::take(&mut reason.lines)
            .into_iter()
            .zip(std::mem::take(&mut reason.within))
            .collect();
        sites.sort_by_key(|(line, _)| *line);
        let (lines, within): (Vec<u32>, Vec<Option<String>>) = sites.into_iter().unzip();
        reason.lines = lines;
        reason.within = within;
    }
    out.sort_by_key(|reason| (order(reason), reason.lines.first().copied().unwrap_or(0)));
    out
}

/// Pontos definíció sora-e (tároló, metódus / függvény, konstans neve maga a kifejezés): az első fájlban ilyen sor
/// nem marad ki.
fn exact_definition(reason: &Reason) -> bool {
    reason.kind <= Kind::Definition
        && matches!(
            reason.symbol,
            Symbol::Container { .. } | Symbol::Method { .. } | Symbol::Constant { .. }
        )
}

/// A metódus / függvény neve a tulajdonosa nélkül, kisbetűvel (`api.refund` → `refund`).
fn bare_name(name: &str) -> String {
    split_member(name).1.to_lowercase()
}

/// Az azonos nevű pontos metódus-definíciók (ugyanarra a kifejezésre) egy sorba vonva: az első marad, a többi
/// tulajdonosa az `also` listájába kerül (`RackGroup.clean() … · also in: Rack, Device`). Az első fájlban nem fut:
/// ott minden pontos definíció külön sor.
fn merge_same_name(reasons: Vec<Reason>) -> Vec<Reason> {
    let mut out: Vec<Reason> = Vec::with_capacity(reasons.len());
    for reason in reasons {
        // (a puszta név, a tulajdonos a kiíráshoz) — csak pontos metódus-definíciónál
        let method = match &reason.symbol {
            Symbol::Method {
                container,
                name,
                line,
                ..
            } if exact_definition(&reason) => {
                let owner = container
                    .as_deref()
                    .map(short_name)
                    .filter(|owner| !owner.is_empty())
                    .map_or_else(|| format!("L{line}"), str::to_owned);
                Some((bare_name(name), owner))
            }
            _ => None,
        };
        let Some((bare, owner)) = method else {
            out.push(reason);
            continue;
        };
        let first = out.iter().position(|kept| {
            exact_definition(kept)
                && kept.terms == reason.terms
                && matches!(&kept.symbol, Symbol::Method { name, .. } if bare_name(name) == bare)
        });
        match first {
            Some(at) => out[at].also.push(owner),
            None => out.push(reason),
        }
    }
    out
}

/// A keretbe (`budget`) férő indoklások: előbb az új kifejezést lefedők (a rendezés sorrendjében), az első fájlban
/// utána minden pontos definíció, végül — ha a keret feltölthető — a többi: a nevek és a hívások a teljes keretig,
/// a string-sorok csak három sorig (egy string ismétlése keveset mond). A kiszorult hívás-sorok száma a megmaradt,
/// ugyanazt a célt hívó sorra kerül (`+N callers`).
#[cfg(test)]
pub(crate) fn pick(reasons: Vec<Reason>, budget: Budget) -> Vec<Reason> {
    pick_specific(reasons, budget, &[])
}

/// Mint a `pick`, de a túl általános kifejezések (`general`: indexek) gyenge sorai nélkül: ha a fájlnak van
/// pontosabb kifejezésre illő sora, a csak általános kifejezést lefedő név-részlet / string / hívás / mappa sor
/// kimarad (ne ezek vigyék el a keretet); az általános kifejezés pontos definíciója és fájlneve megmarad. A csak
/// általános kifejezésre illő fájl sorai változatlanok.
pub(crate) fn pick_specific(
    mut reasons: Vec<Reason>,
    budget: Budget,
    general: &[usize],
) -> Vec<Reason> {
    let only_general = |reason: &Reason| reason.terms.iter().all(|term| general.contains(term));
    if !general.is_empty() && reasons.iter().any(|reason| !only_general(reason)) {
        reasons.retain(|reason| reason.kind <= Kind::FileName || !only_general(reason));
    }
    let reasons = if budget.top {
        reasons
    } else {
        merge_same_name(reasons)
    };
    let mut covered: Vec<usize> = Vec::new();
    let mut chosen: Vec<usize> = Vec::new();
    for (at, reason) in reasons.iter().enumerate() {
        if chosen.len() < budget.rows && reason.terms.iter().any(|t| !covered.contains(t)) {
            covered.extend(reason.terms.iter().copied());
            chosen.push(at);
        }
    }
    if budget.top {
        for (at, reason) in reasons.iter().enumerate() {
            if chosen.len() >= EXACT_ROWS_MAX {
                break;
            }
            if exact_definition(reason) && !chosen.contains(&at) {
                chosen.push(at);
            }
        }
    }
    if budget.fill {
        // előbb a nevek és a hívások; új kifejezést nem hozó string-sor csak a régi három sorig tölt
        for strings in [false, true] {
            let limit = if strings {
                budget.rows.min(MID_ROWS)
            } else {
                budget.rows
            };
            for (at, reason) in reasons.iter().enumerate() {
                if chosen.len() >= limit {
                    break;
                }
                let string = matches!(reason.symbol, Symbol::Str { .. });
                if string == strings && !chosen.contains(&at) {
                    chosen.push(at);
                }
            }
        }
    }
    chosen.sort_unstable();
    // a kiszorult hívó függvények célonként
    let target_of = |reason: &Reason| match &reason.symbol {
        Symbol::Call { target, .. } => Some(target.clone()),
        _ => None,
    };
    let mut cut: Vec<(String, usize)> = Vec::new();
    for (at, reason) in reasons.iter().enumerate() {
        if chosen.contains(&at) {
            continue;
        }
        if let Some(target) = target_of(reason) {
            match cut.iter().position(|(name, _)| *name == target) {
                Some(known) => cut[known].1 += 1,
                None => cut.push((target, 1)),
            }
        }
    }
    let mut picked: Vec<Reason> = reasons
        .into_iter()
        .enumerate()
        .filter(|(at, _)| chosen.contains(at))
        .map(|(_, reason)| reason)
        .collect();
    for (target, count) in cut {
        // a cél utolsó megmaradt sorára (ha egy sem maradt, a hívások egyszerűen kiszorultak, mint bármely sor)
        if let Some(last) = picked
            .iter_mut()
            .rev()
            .find(|reason| target_of(reason).as_deref() == Some(target.as_str()))
        {
            last.more_callers = count;
        }
    }
    picked
}

/// A definíció hívói a sor végére: `callers: 12 (fbeta_score, precision_score, … +7 tests)` — legfeljebb `names`
/// név (a fájl saját hívói elöl, tesztek nélkül), a tesztből jövő hívók csak megszámolva. Hívó nélkül `callers: 0`,
/// ha az index tudja, hogy nincs (`uncalled`); a csak névegyezésből sejtett hívók: `· +1 name-only ?`.
fn callers_text(callers: &super::callers::Callers, names: usize) -> String {
    let mut text = String::new();
    if callers.count > 0 {
        let shown: Vec<&str> = callers
            .sample
            .iter()
            .take(names)
            .map(String::as_str)
            .collect();
        let hidden = callers
            .count
            .saturating_sub(callers.tests)
            .saturating_sub(shown.len());
        let mut inner = shown.join(", ");
        if hidden > 0 {
            inner.push_str(", …");
        }
        if callers.tests > 0 {
            if inner.is_empty() {
                inner.push_str(crate::t!("tests", "tesztek"));
            } else {
                inner.push_str(&crate::tf!(" +{} tests", " +{} teszt", callers.tests));
            }
        }
        text.push_str(&crate::tf!(
            "  callers: {} ({})",
            "  hívók: {} ({})",
            callers.count,
            inner
        ));
    } else if callers.guessed > 0 || callers.uncalled {
        // a hívó-index tudja, hogy nincs hívó (`uncalled`), vagy csak név szerint sejtett hívó van
        text.push_str(crate::t!("  callers: 0", "  hívók: 0"));
    }
    if callers.guessed > 0 {
        // a csak névegyezésből sejtett hívók: a fogadó típusa ismeretlen, és más típus is definiálja a nevet
        text.push_str(&crate::tf!(
            " · +{} name-only ?",
            " · +{} csak név ?",
            callers.guessed
        ));
    }
    text
}

/// Egy indoklás-sor szövege (a behúzás nélkül); `names`: ennyi hívó-név fér egy definíció sorába.
pub(crate) fn describe(reason: &Reason, terms: &[Term], names: usize) -> String {
    let what = match &reason.symbol {
        Symbol::File => crate::t!("file name", "fájlnév").to_owned(),
        Symbol::Dir { name } => crate::tf!("dir {name}/", "mappa {name}/"),
        Symbol::Container {
            kind,
            name,
            line,
            end,
        } => format!("{kind} {name}  L{line}-{end}"),
        Symbol::Method {
            container,
            name,
            line,
            end,
            callable,
            callers,
            sep,
        } => {
            let parens = if *callable { "()" } else { "" };
            // a belső tároló rövid neve (nem FQCN): `Osztály::metódus()`; szabad függvény névtelen marad
            let owner = container
                .as_deref()
                .map(|c| c.rsplit(['\\', '.', ':']).next().unwrap_or(c))
                .filter(|c| !c.is_empty() && !c.starts_with("__"));
            let name = match owner {
                Some(owner) if *callable && !sep.is_empty() => format!("{owner}{sep}{name}"),
                _ => name.clone(),
            };
            let mut text = format!("{name}{parens}  L{line}-{end}");
            text.push_str(&callers_text(callers, names));
            text
        }
        Symbol::Constant { name, line } => format!("const {name}  L{line}"),
        Symbol::Property { name, line, .. } => format!("property {name}  L{line}"),
        Symbol::Key { name, line } => format!("{name}  L{line}"),
        Symbol::Str { value, .. } => format!(
            "'{}'  {}",
            clip(value, 60),
            sites(&reason.lines, &reason.within)
        ),
        Symbol::Package { label, .. } => format!("pkg {label}  {}", lines(&reason.lines)),
        Symbol::Page { site, .. } => format!("page ← {site}  {}", lines(&reason.lines)),
        Symbol::Near {
            name, line, end, ..
        } => format!("{name}()  L{line}-{end}"),
        Symbol::Together { seed } => {
            crate::tf!("co-change with {seed}", "együtt változik: {seed}")
        }
        Symbol::Call { caller, target, .. } => {
            let at = lines(&reason.lines);
            let mut text = match caller {
                Some(caller) => crate::tf!(
                    "{caller}()  {at}  calls {target}",
                    "{caller}()  {at}  hívja: {target}"
                ),
                None => crate::tf!("{at}  calls {target}", "{at}  hívja: {target}"),
            };
            if reason.more_callers > 0 {
                text.push_str(&crate::tf!(
                    "  +{} callers",
                    "  +{} hívó",
                    reason.more_callers
                ));
            }
            text
        }
    };
    let quoted: Vec<String> = reason
        .terms
        .iter()
        .filter_map(|&t| terms.get(t))
        .map(|term| format!("\"{}\"", term.raw))
        .collect();
    let fuzzy = matches!(
        reason.kind,
        Kind::NamePart | Kind::RoleName | Kind::Graph | Kind::StringPart
    ) && !matches!(reason.symbol, Symbol::Package { .. });
    let arrow = if fuzzy { "~" } else { "←" };
    let mut text = format!("{what}  {arrow} {} ({})", quoted.join(", "), label(reason));
    if !reason.also.is_empty() {
        let mut list = reason
            .also
            .iter()
            .take(ALSO_NAMES)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if reason.also.len() > ALSO_NAMES {
            let more = reason.also.len() - ALSO_NAMES;
            list.push_str(&format!(" +{more}"));
        }
        text.push_str(&crate::tf!(" · also in: {list}", " · még itt: {list}"));
    }
    text
}

/// A fajta címkéje zárójelben (`exact class`, `name part`, `string` …).
fn label(reason: &Reason) -> String {
    if matches!(reason.symbol, Symbol::Package { .. }) {
        return crate::t!("package", "csomag").to_owned();
    }
    if matches!(reason.symbol, Symbol::Page { .. }) {
        return crate::t!("Inertia page", "Inertia-oldal").to_owned();
    }
    match reason.kind {
        // a `route::név` definíciója (`->name('név')` a `routes/*.php`-ban)
        Kind::Definition if matches!(reason.symbol, Symbol::Str { .. }) => {
            crate::t!("route definition", "útvonal-definíció").to_owned()
        }
        // az összefűzött kifejezésekkel kiadott fájlnév
        Kind::Whole if matches!(reason.symbol, Symbol::File) => {
            crate::t!("file name", "fájlnév").to_owned()
        }
        Kind::Whole | Kind::Definition => {
            let what = match &reason.symbol {
                Symbol::Container { kind, .. } => kind.clone(),
                Symbol::Method {
                    container: None, ..
                } => crate::t!("function", "függvény").to_owned(),
                Symbol::Method { .. } => crate::t!("method", "metódus").to_owned(),
                Symbol::Key { .. } => crate::t!("JSON key", "JSON-kulcs").to_owned(),
                Symbol::Property { .. } => crate::t!("property", "property").to_owned(),
                _ => crate::t!("constant", "konstans").to_owned(),
            };
            crate::tf!("exact {what}", "pontos {what}")
        }
        Kind::FileName => crate::t!("file name", "fájlnév").to_owned(),
        Kind::RoleName => crate::t!("name + role", "név + szerep").to_owned(),
        Kind::PathPart => crate::t!("path", "útvonal").to_owned(),
        Kind::NamePart => crate::t!("name part", "név-részlet").to_owned(),
        Kind::StringLit => crate::t!("string", "string").to_owned(),
        Kind::StringPart => crate::t!("string, part of a word", "string, szórészlet").to_owned(),
        Kind::Call => crate::t!("call", "hívás").to_owned(),
        // a gráf-közeli definíció: a szomszédos egyező definícióval (`called by X` / `calls X`), ha van
        Kind::Graph => match &reason.symbol {
            Symbol::Near {
                via: Some(via),
                calls: true,
                ..
            } => crate::tf!("calls {via}", "hívja: {via}"),
            Symbol::Near { via: Some(via), .. } => {
                crate::tf!("called by {via}", "hívója: {via}")
            }
            Symbol::Together { .. } => crate::t!("git history", "git-történet").to_owned(),
            _ => crate::t!("graph-near", "gráf-közeli").to_owned(),
        },
    }
}

/// Sorszámok: `L33, L57`, háromnál több után `+N`.
fn lines(lines: &[u32]) -> String {
    let mut text = lines
        .iter()
        .take(3)
        .map(|line| format!("L{line}"))
        .collect::<Vec<_>>()
        .join(", ");
    if lines.len() > 3 {
        text.push_str(&format!(" +{}", lines.len() - 3));
    }
    text
}

/// Egy string sorai a tartalmazó függvénnyel: `L96 in _yield_non_meta_checks()`; több függvénynél függvényenként
/// (`L12, L15 in load(), L40 in save()`), a függvényen kívüli (modulszintű) sorok a végén, függvény nélkül
/// (`L96 in check(), L24`). Háromnál több sor után `+N`.
fn sites(lines: &[u32], within: &[Option<String>]) -> String {
    let mut groups: Vec<(Option<&str>, Vec<u32>)> = Vec::new();
    for (at, line) in lines.iter().take(3).enumerate() {
        let scope = within.get(at).and_then(|scope| scope.as_deref());
        match groups.iter().position(|(known, _)| *known == scope) {
            Some(known) => groups[known].1.push(*line),
            None => groups.push((scope, vec![*line])),
        }
    }
    // a függvényen kívüli sorok a végére: így az `in f()` egyértelműen az előtte álló sorokra vonatkozik
    groups.sort_by_key(|(scope, _)| scope.is_none());
    let parts: Vec<String> = groups
        .iter()
        .map(|(scope, list)| {
            let at = list
                .iter()
                .map(|line| format!("L{line}"))
                .collect::<Vec<_>>()
                .join(", ");
            match scope {
                Some(scope) => crate::tf!("{at} in {scope}()", "{at} itt: {scope}()"),
                None => at,
            }
        })
        .collect();
    let mut text = parts.join(", ");
    if lines.len() > 3 {
        text.push_str(&format!(" +{}", lines.len() - 3));
    }
    text
}

/// Hosszú string rövidítve (karakterhatáron), egy sorba.
fn clip(value: &str, max: usize) -> String {
    let flat = value.replace(['\n', '\r'], " ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max).collect();
    out.push('…');
    out
}
