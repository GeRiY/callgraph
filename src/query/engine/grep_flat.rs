//! A `--grep` outline kompakt (hívásonként egy sor) alakja, ha az outline túl hosszú; és a találatonként egysoros
//! alak az úttal (`compact_lines`): mappa-lekérdezésnél ez az alap, egy fájlnál a `--compact` kéri.

use super::QueryResult;
use super::grep_text::{calls_in, header_line, row_runs, with_headers};
use crate::i18n::Lang;
use crate::notes::NoteMarks;
use crate::profile::{Count, LayerRun, LayerScope};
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
    defs: &[String],
) -> String {
    if compact && !rows.is_empty() {
        let runs = row_runs(rows, layers);
        // `--full`: nincs sorkorlát
        let max = (!full)
            .then(|| limit.unwrap_or_else(|| crate::query::OutputLimit::from_env(false).limit));
        return compact_lines(rows, source, lang, max, &runs, marks, defs);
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
fn compact_lines(
    rows: &[QueryResult],
    source: &SourceLines,
    lang: Lang,
    max: Option<usize>,
    runs: &[LayerRun],
    marks: &NoteMarks,
    defs: &[String],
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
            let note = marks.caller_mark(file, container, caller);
            let head = match caller.filter(|name| *name != "__top__") {
                Some(name) => {
                    let owner = container.map_or_else(String::new, |c| format!("{c}::"));
                    format!("{file}: {owner}{name}(){note}  ")
                }
                None => format!("{file}{note}: "),
            };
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
                let _ = writeln!(
                    out,
                    "{lead}{}{arrow}{}{}",
                    snippet::line_list(&site.lines),
                    if reference { snippet::REF_MARK } else { "" },
                    snippet::marks(lang, via, site.code.as_deref())
                );
                shown += 1;
            }
        }
    }
    out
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
