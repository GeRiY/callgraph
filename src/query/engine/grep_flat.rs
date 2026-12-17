//! A `--grep` outline kompakt (hívásonként egy sor) alakja, ha az outline túl hosszú; és a találatonként egysoros
//! alak az úttal (`compact_lines`): mappa-lekérdezésnél ez az alap, egy fájlnál a `--compact` kéri; ennek túl hosszú
//! változata helyett fájlonként / mappánként egy sor (`grep_group`).

use super::QueryResult;
use super::grep_group::{GROUP_AT, grouped};
use super::grep_text::{calls_in, header_line, row_runs, with_headers};
use crate::i18n::Lang;
use crate::notes::NoteMarks;
use crate::profile::{Count, LayerRun, LayerScope};
use crate::query::format::series::{self, Series};
use crate::query::format::{grep_outline, short_php_target, shown_line};
use crate::query::snippet::{self, SourceLines};
use crate::tf;
use std::fmt::Write as _;

/// `--grep` mélység nélkül: a grep-outline; ha túl hosszú, hívásonként egy sor (`flat_lines`). `--by-layer`-rel
/// (a sorok már rétegek szerint rendezve) mindkét alakban rétegenként egy `[service]  25 calls` fejléc.
/// `compact` (mappa-lekérdezés `--full` nélkül, vagy `--compact`): az outline helyett találatonként egy sor
/// (`compact_lines`), előtte a célok definíció-sorai (`defs`: `def fájl:sor név(…)`).
// a ShowCommand kapcsolói egy az egyben (egyetlen hívóhely)
#[allow(clippy::too_many_arguments)]
pub(super) fn grep_flat(
    rows: &[QueryResult],
    source: &SourceLines,
    lang: Lang,
    full: bool,
    limit: Option<usize>,
    layers: Option<&LayerScope>,
    marks: &NoteMarks,
    compact: bool,
    bare: bool,
    defs: &[String],
    root: &std::path::Path,
) -> String {
    if compact && !rows.is_empty() {
        let runs = row_runs(rows, layers);
        // `--full`: nincs sorkorlát
        let max = (!full)
            .then(|| limit.unwrap_or_else(|| crate::query::OutputLimit::from_env(false).limit));
        let text = compact_lines(rows, source, lang, max, &runs, marks, defs, bare);
        // sok hívás-sor (a közös cél és a `def` sorok fölött): fájlonként / mappánként egy sor (`grep_group`);
        // rétegenkénti bontásnál (`--by-layer`) és `--full`-lal a sorok maradnak
        if let Some(max) = max.filter(|_| runs.is_empty()) {
            let head_len = defs.len() + usize::from(single_target(rows).is_some());
            if text.lines().count() > GROUP_AT + head_len {
                let head: String = text
                    .lines()
                    .take(head_len)
                    .map(|line| format!("{line}\n"))
                    .collect();
                return grouped(rows, source, lang, max, &head, root);
            }
        }
        return text;
    }
    let text = grep_outline(rows, lang, source, Some(marks));
    if rows.is_empty() {
        return text;
    }
    let runs = row_runs(rows, layers);
    let text = if runs.is_empty() {
        text
    } else {
        with_headers(&text, rows, &runs, lang)
    };
    let max = limit.unwrap_or_else(|| crate::query::OutputLimit::from_env(full).limit);
    if full || text.lines().count() <= max {
        return text;
    }
    let header = tf!(
        "⚠ --grep outline would be {} lines — showing 1 line per call instead (file header, then caller  L<line>  ← target │ call line; the target is stated once when it is the same everywhere; identical lines merged, at most {} per caller). Narrow it down, or --full.\n",
        "⚠ A --grep outline {} sor lenne — helyette hívásonként 1 sor (fájl-fejsor, alatta hívó  L<sor>  ← cél │ a hívás sora; ha a cél mindenhol ugyanaz, egyszer áll; az azonos sorok összevonva, hívónként legfeljebb {}). Szűkíts, vagy --full.\n",
        text.lines().count(),
        snippet::MAX_PER_METHOD
    );
    flat_lines(header, rows, source, lang, max, &runs, marks)
}

/// Egy hívó metódus (konténer, név) hívásai.
type CallerCalls<'a> = (
    (Option<&'a str>, Option<&'a str>),
    Vec<&'a crate::model::Call>,
);

/// A találatok közös célja, ha az egész kimenetben ugyanaz (a `← cél` ilyenkor egyszer áll, az elején).
fn single_target(rows: &[QueryResult]) -> Option<&str> {
    let mut targets = rows
        .iter()
        .flat_map(|row| row.graph.calls.iter())
        .map(|call| call.resolved.as_deref().unwrap_or(&call.target));
    let first = targets.next()?;
    targets.all(|target| target == first).then_some(first)
}

/// A névteres cél osztály-része a vezető `\` nélkül (`App\Models\Order::save` → `App\Models\Order`); névtér
/// nélküli célnál `None`.
fn class_of(target: &str) -> Option<&str> {
    let class = target.split_once("::").map_or(target, |(class, _)| class);
    let class = class.trim_start_matches('\\');
    class.contains('\\').then_some(class)
}

/// Azok a rövid osztálynevek, amelyeket a kimenet céljai között több különböző névteres osztály visel
/// (`App\Billing\Invoice` és `App\Legacy\Invoice`): ezek célja teljes néven marad.
fn clashing_names(rows: &[QueryResult]) -> std::collections::HashSet<&str> {
    let mut seen: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    let mut clashing = std::collections::HashSet::new();
    let targets = rows
        .iter()
        .flat_map(|row| row.graph.calls.iter())
        .map(|call| call.resolved.as_deref().unwrap_or(&call.target));
    for class in targets.filter_map(class_of) {
        let short = class.rsplit('\\').next().unwrap_or(class);
        if *seen.entry(short).or_insert(class) != class {
            clashing.insert(short);
        }
    }
    clashing
}

/// A cél kiírt alakja a találat-sorban: a fájl által importált / saját névterű PHP-osztály rövid néven
/// (`short_php_target`), ha a rövid név az egész kimenetben egyetlen osztályt jelent; különben a teljes név.
fn shown_target<'t>(
    row: &QueryResult,
    target: &'t str,
    clashing: &std::collections::HashSet<&str>,
) -> &'t str {
    let short = class_of(target).and_then(|class| class.rsplit('\\').next());
    match short_php_target(&row.graph, target) {
        Some(shortened) if short.is_some_and(|name| !clashing.contains(name)) => shortened,
        _ => target,
    }
}

/// Egy fájl találat-hívásai hívó metódusonként, az első előfordulás sorrendjében.
fn caller_groups(row: &QueryResult) -> Vec<CallerCalls<'_>> {
    let mut groups: Vec<CallerCalls<'_>> = Vec::new();
    for call in &row.graph.calls {
        let key = (call.container.as_deref(), call.caller.as_deref());
        match groups.iter_mut().find(|(group, _)| *group == key) {
            Some((_, calls)) => calls.push(call),
            None => groups.push((key, vec![call])),
        }
    }
    groups
}

/// A kompakt alak mélység nélkül: találatonként egy sor, az úttal — `út: Osztály::metódus()  L23  ← cél │ kód` (a
/// `--depth N --compact` fájl-sorainak alakja, de a hívás sorával és kódjával; a `via X` és a `(ref)` jelölés
/// megmarad). Az elején a célok definíció-sorai (`defs`: `def fájl:sor név(…)`, a sorkorlátba nem számítanak). A
/// soronkénti cél az importált / saját névterű PHP-osztálynál rövid néven áll (`shown_target`).
/// Ha a cél az egész kimenetben ugyanaz, a `← cél` egyszer áll az elején; a metóduson kívüli
/// (`__top__`) hívásnál nincs név (`út: L12 │ kód`); egy hívó azonos (cél, `via`, kód) hívásai összevonva
/// (`L10, L12`). `max` sor után levágva (`--full`: `None`). `runs` (`--by-layer`): a rétegcsoportok fejléce.
/// `bare` (kifejezett `--compact`): a hívás-sor kódja nélkül — csak fájl, hívó és sorszám.
#[allow(clippy::too_many_arguments)]
fn compact_lines(
    rows: &[QueryResult],
    source: &SourceLines,
    lang: Lang,
    max: Option<usize>,
    runs: &[LayerRun],
    marks: &NoteMarks,
    defs: &[String],
    bare: bool,
) -> String {
    let mut out = String::new();
    let single = single_target(rows);
    if let Some(target) = single {
        let _ = writeln!(out, "← {target}");
    }
    for def in defs {
        let _ = writeln!(out, "{def}");
    }
    let clashing = clashing_names(rows);
    let mut shown = 0usize;
    for (at, row) in rows.iter().enumerate() {
        if let Some(run) = runs.iter().find(|run| run.range.start == at) {
            let n = calls_in(rows, run);
            out.push_str(&header_line("", &run.label, n, Count::Calls, lang));
        }
        let file = row.graph.file.as_str();
        let groups: Vec<CallerSites<'_>> = caller_groups(row)
            .into_iter()
            .map(|(who, calls)| {
                let sites = snippet::merge(calls.iter().map(|call| {
                    let target = call.resolved.as_deref().unwrap_or(&call.target);
                    let line = shown_line(source, &row.graph.file, &calls, call);
                    (
                        line,
                        (target, row.via_of(call), call.is_reference()),
                        source.get(&row.graph.file, line),
                    )
                }));
                // kód nélkül (`bare`) a kód nem választja szét a helyeket: kulcsonként egy sor, minden sorszámmal
                let sites = if bare { merge_bare(sites) } else { sites };
                (who, sites)
            })
            .collect();
        // `--full` (nincs sorkorlát): minden hívó külön sorban
        let series = if max.is_some() {
            caller_series(&groups)
        } else {
            Vec::new()
        };
        for (nth_group, ((container, caller), sites)) in groups.iter().enumerate() {
            let (container, caller) = (*container, *caller);
            let run = series.iter().find(|run| run.alike.contains(&nth_group));
            if run.is_some_and(|run| run.alike.first() != Some(&nth_group)) {
                continue;
            }
            let note = marks.caller_mark(file, container, caller);
            let head = match caller.filter(|name| *name != "__top__") {
                Some(name) => {
                    let owner = container.map_or_else(String::new, |c| format!("{c}::"));
                    let name = run.map_or(name, |run| run.label.as_str());
                    format!("{file}: {owner}{name}(){note}  ")
                }
                None => format!("{file}{note}: "),
            };
            // a sorozat sora: az első és az utolsó tag hívás-sora, a végén a tagok száma
            let span = run.map(|run| {
                let line = |at: &usize| {
                    let site = groups[*at].1.first()?;
                    site.lines.first().copied()
                };
                let first = run.alike.first().and_then(line).unwrap_or(0);
                let last = run.alike.last().and_then(line).unwrap_or(first);
                (format!("L{first}-{last}"), run.note(lang))
            });
            // egy hívónál a `fájl: Osztály::metódus()` fej csak az első sorban, a többi behúzva (ne ismétlődjön)
            for (nth, site) in sites.iter().enumerate() {
                if max.is_some_and(|max| shown >= max) {
                    let max = max.unwrap_or(shown);
                    out.push_str(&tf!(
                        "⚠ … truncated at {max} lines (--full shows all)\n",
                        "⚠ … levágva {max} sornál (--full mindet mutatja)\n"
                    ));
                    return out;
                }
                let (target, via, reference) = site.key;
                let arrow = if single.is_some() {
                    String::new()
                } else {
                    format!("  ← {}", shown_target(row, target, &clashing))
                };
                let lead = if nth == 0 { head.as_str() } else { "  " };
                let (lines, tail) = match &span {
                    Some((lines, tail)) => (lines.clone(), tail.as_str()),
                    None => (snippet::line_list(&site.lines), ""),
                };
                let _ = writeln!(
                    out,
                    "{lead}{lines}{arrow}{}{}{tail}",
                    if reference { snippet::REF_MARK } else { "" },
                    snippet::marks(lang, via, site.code.as_deref().filter(|_| !bare))
                );
                shown += 1;
            }
        }
    }
    out
}

/// A kód nélküli (`--compact`) alak: az azonos kulcsú helyek egy sorba, a sorszámok sorrendben, kód nélkül.
fn merge_bare<K: PartialEq>(sites: Vec<snippet::Site<K>>) -> Vec<snippet::Site<K>> {
    let mut out: Vec<snippet::Site<K>> = Vec::new();
    for site in sites {
        match out.iter_mut().find(|known| known.key == site.key) {
            Some(known) => known.lines.extend(site.lines),
            None => out.push(snippet::Site {
                lines: site.lines,
                key: site.key,
                code: None,
            }),
        }
    }
    for site in &mut out {
        site.lines.sort_unstable();
        site.lines.dedup();
    }
    out
}

/// Egy hívó metódus (konténer, név) összevont hívás-helyei; a hely kulcsa (cél, `via`, hivatkozás-e).
type CallerSites<'a> = (
    (Option<&'a str>, Option<&'a str>),
    Vec<snippet::Site<(&'a str, Option<&'a str>, bool)>>,
);

/// A számozott testvér-sorozatok a hívók között (`buildSection001` … `buildSection140`, lásd `format::series`):
/// azok a hívók, amelyeknek egyetlen hívás-helyük van, ugyanabban a konténerben, ugyanarra a célra, ugyanazzal a
/// kódsorral. Egy sorozatból egy sor lesz.
fn caller_series(groups: &[CallerSites<'_>]) -> Vec<Series> {
    let members: Vec<(&str, Option<String>)> = groups
        .iter()
        .map(|((container, caller), sites)| {
            let name = caller.unwrap_or_default();
            let key = match sites.as_slice() {
                [site] if site.lines.len() == 1 && name != "__top__" => {
                    let (target, via, reference) = site.key;
                    site.code.as_deref().map(|code| {
                        format!(
                            "{}\u{0}{target}\u{0}{}\u{0}{reference}\u{0}{code}",
                            container.unwrap_or_default(),
                            via.unwrap_or_default()
                        )
                    })
                }
                _ => None,
            };
            (name, key)
        })
        .collect();
    series::find(&members)
}

/// A túl hosszú `--grep` outline helyett: hívó metódusonként a hívások egy-egy sorban
/// fájlonként egy fejsor alatt (`  Osztály::metódus  L12, L40  ← cél │ kód`; ha a cél az egész kimenetben
/// ugyanaz, a `← cél` egyszer áll az elején), az azonos (cél, `via`, kód) hívások összevonva, legfeljebb
/// `snippet::MAX_PER_METHOD` sor, a többi `… +N more: L55, L61`; `max` sor után levágva. `runs` (`--by-layer`):
/// a rétegcsoportok első sora előtt a `[service]  25 calls` fejléc.
fn flat_lines(
    mut out: String,
    rows: &[QueryResult],
    source: &SourceLines,
    lang: crate::i18n::Lang,
    max: usize,
    runs: &[LayerRun],
    marks: &NoteMarks,
) -> String {
    // egyetlen cél esetén a `← cél` egyszer, a fejlécben
    let single = single_target(rows);
    if let Some(target) = single {
        let line = format!("← {target}\n");
        if push_limited(&mut out, &line, max) {
            return out;
        }
    }
    for (at, row) in rows.iter().enumerate() {
        if let Some(run) = runs.iter().find(|run| run.range.start == at) {
            let n = calls_in(rows, run);
            let line = header_line("", &run.label, n, Count::Calls, lang);
            if push_limited(&mut out, &line, max) {
                return out;
            }
        }
        if !row.graph.calls.is_empty() {
            let line = format!("{}\n", row.graph.file);
            if push_limited(&mut out, &line, max) {
                return out;
            }
        }
        // hívó metódusonként, az első előfordulás sorrendjében
        for ((container, caller), calls) in caller_groups(row) {
            let sites = snippet::merge(calls.iter().map(|call| {
                let target = call.resolved.as_deref().unwrap_or(&call.target);
                let line = shown_line(source, &row.graph.file, &calls, call);
                (
                    line,
                    (target, row.via_of(call), call.is_reference()),
                    source.get(&row.graph.file, line),
                )
            }));
            let (shown, rest) = snippet::cap(sites);
            let prefix = format!(
                "  {}::{}{}",
                container.unwrap_or("__top__"),
                caller.unwrap_or("__top__"),
                marks.caller_mark(&row.graph.file, container, caller)
            );
            for site in &shown {
                let (target, via, reference) = site.key;
                let arrow = if single.is_some() {
                    String::new()
                } else {
                    format!("  ← {target}")
                };
                let line = format!(
                    "{prefix}  {}{arrow}{}{}\n",
                    snippet::line_list(&site.lines),
                    if reference { snippet::REF_MARK } else { "" },
                    snippet::marks(lang, via, site.code.as_deref())
                );
                if push_limited(&mut out, &line, max) {
                    return out;
                }
            }
            if !rest.is_empty() {
                let line = format!("{prefix}  {}\n", snippet::more(lang, &rest));
                if push_limited(&mut out, &line, max) {
                    return out;
                }
            }
        }
    }
    out
}

/// Hozzáfűz egy sort; ha a kimenet elérte a korlátot, a levágás jelzésével `true`.
fn push_limited(out: &mut String, line: &str, max: usize) -> bool {
    out.push_str(line);
    if out.lines().count() < max + 2 {
        return false;
    }
    out.push_str(&tf!(
        "⚠ … truncated at {max} lines\n",
        "⚠ … levágva {max} sornál\n"
    ));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group<'a>(caller: &'a str, line: u32, code: &str) -> CallerSites<'a> {
        (
            (Some("Mega"), Some(caller)),
            vec![snippet::Site {
                lines: vec![line],
                key: ("Mega::normalize", None, false),
                code: Some(code.to_owned()),
            }],
        )
    }

    #[test]
    fn numbered_sibling_callers_with_the_same_call_are_one_series() {
        let names: Vec<String> = (1..=6).map(|n| format!("build{n:02}")).collect();
        let mut groups: Vec<CallerSites<'_>> = names
            .iter()
            .zip(1u32..)
            .map(|(name, n)| group(name, n * 10, "return $this->normalize($out);"))
            .collect();
        groups.push(group("other", 90, "return $this->normalize($out);"));
        let found = caller_series(&groups);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].alike, [0, 1, 2, 3, 4, 5]);
        assert_eq!(found[0].label, "build01…06");
        // eltérő kódsor: az a tag kimarad a sorozatból (a saját sorában marad)
        groups[2] = group("build03", 30, "$this->normalize([]);");
        let found = caller_series(&groups);
        assert_eq!(found[0].alike, [0, 1, 3, 4, 5]);
        assert_eq!(found[0].differ, ["03"]);
        // több hívás-hely egy hívóban: nem sorozat-tag
        for entry in &mut groups {
            entry.1[0].lines.push(99);
        }
        assert!(caller_series(&groups).is_empty());
    }
}
