//! A nagy `--grep` találat-lista (mappa-hatókör, mélység nélkül) tömör alakja: `GROUP_AT` hívás-sor fölött a
//! hívásonkénti kód-sorok helyett fájlonként egy sor (a hívó metódusok a sorszámokkal, kód nélkül); ha a fájl is
//! több mint `GROUP_AT`, mappánként egy sor (hívások és fájlok száma). Szűkíteni a `path` (mappa) / `layer`
//! paraméterrel lehet, minden hívás-sor a `--full`.

use super::QueryResult;
use crate::i18n::Lang;
use crate::model::Call;
use crate::query::format::shown_line;
use crate::query::snippet::SourceLines;
use crate::tfl;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

/// Egy hívó metódus (konténer, név) és a hívásai.
type CallerCalls<'a> = ((Option<&'a str>, Option<&'a str>), Vec<&'a Call>);

/// Ennyi hívás-sor fölött csoportosít (a teljes lista ilyenkor már nem olvasható egyben).
pub(super) const GROUP_AT: usize = 60;
/// Egy fájl-sorban legfeljebb ennyi hívó metódus; a többi `+N`.
const CALLERS_PER_FILE: usize = 6;
/// Egy hívónál legfeljebb ennyi sorszám; a többi `+N`.
const LINES_PER_CALLER: usize = 4;

/// A csoportosított alak: `head` (a közös cél és a `def` sorok) után a jelző sor, majd fájlonként (sok fájlnál
/// mappánként) egy sor; `max` sor után levágva. `root`: a projekt-gyökér (a mappa-nevek ehhez képest).
pub(super) fn grouped(
    rows: &[QueryResult],
    source: &SourceLines,
    lang: Lang,
    max: usize,
    head: &str,
    root: &Path,
) -> String {
    let files = rows
        .iter()
        .filter(|row| !row.graph.calls.is_empty())
        .count();
    let calls: usize = rows.iter().map(|row| row.graph.calls.len()).sum();
    let mut out = String::new();
    let body = if files > GROUP_AT {
        let dirs = per_directory(rows, root);
        out.push_str(&tfl!(
            lang,
            "⚠ {calls} calls in {files} files — 1 line per directory; narrow with path (one of these directories) / layer, or full for every call.\n",
            "⚠ {calls} hívás {files} fájlban — mappánként 1 sor; szűkíts path-szal (az egyik mappa) / layerrel, vagy full: minden hívás.\n"
        ));
        dirs.into_iter()
            .map(|(dir, (n, files))| {
                tfl!(
                    lang,
                    "{dir}  {n} calls, {files} files\n",
                    "{dir}  {n} hívás, {files} fájl\n"
                )
            })
            .collect::<Vec<_>>()
    } else {
        out.push_str(&tfl!(
            lang,
            "⚠ {calls} calls in {files} files — 1 line per file (callers and lines, no code); narrow with path (a directory) / layer, or full for every call line.\n",
            "⚠ {calls} hívás {files} fájlban — fájlonként 1 sor (hívók és sorok, kód nélkül); szűkíts path-szal (mappa) / layerrel, vagy full: minden hívás-sor.\n"
        ));
        rows.iter()
            .filter(|row| !row.graph.calls.is_empty())
            .map(|row| file_line(row, source, lang))
            .collect()
    };
    out.push_str(head);
    let total = body.len();
    for (shown, line) in body.into_iter().enumerate() {
        if shown >= max {
            out.push_str(&tfl!(
                lang,
                "⚠ … truncated at {max} of {total} lines (full shows all)\n",
                "⚠ … levágva {max} sornál ({total}-ból; a full mindet mutatja)\n"
            ));
            break;
        }
        out.push_str(&line);
    }
    out
}

/// Egy fájl sora: `út  12 calls: Osztály::a()  L10, L12; b()  L40; L3 (top) … +2 callers`.
fn file_line(row: &QueryResult, source: &SourceLines, lang: Lang) -> String {
    let file = row.graph.file.as_str();
    // hívó metódusonként (az első előfordulás sorrendjében) a sorszámok
    let mut callers: Vec<CallerCalls<'_>> = Vec::new();
    for call in &row.graph.calls {
        let key = (call.container.as_deref(), call.caller.as_deref());
        match callers.iter_mut().find(|(group, _)| *group == key) {
            Some((_, calls)) => calls.push(call),
            None => callers.push((key, vec![call])),
        }
    }
    let mut pieces: Vec<String> = Vec::new();
    for ((container, caller), calls) in callers.iter().take(CALLERS_PER_FILE) {
        let mut lines: Vec<u32> = calls
            .iter()
            .map(|call| shown_line(source, file, calls, call))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        let mut list = lines
            .iter()
            .take(LINES_PER_CALLER)
            .map(|line| format!("L{line}"))
            .collect::<Vec<_>>()
            .join(", ");
        if lines.len() > LINES_PER_CALLER {
            let _ = write!(list, " +{}", lines.len() - LINES_PER_CALLER);
        }
        let piece = match caller.filter(|name| *name != "__top__") {
            Some(name) => {
                let owner = container.map_or_else(String::new, |c| format!("{c}::"));
                format!("{owner}{name}()  {list}")
            }
            None => list,
        };
        pieces.push(piece);
    }
    let mut line = format!(
        "{file}  {}: {}",
        tfl!(lang, "{} calls", "{} hívás", row.graph.calls.len()),
        pieces.join("; ")
    );
    if callers.len() > CALLERS_PER_FILE {
        let rest = callers.len() - CALLERS_PER_FILE;
        line.push_str(&tfl!(lang, " … +{rest} callers", " … +{rest} hívó"));
    }
    line.push('\n');
    line
}

/// Mappánként a hívások és a fájlok száma, a hívások szerint csökkenő sorrendben (egyenlőnél név szerint).
fn per_directory(rows: &[QueryResult], root: &Path) -> Vec<(String, (usize, usize))> {
    let mut dirs: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for row in rows.iter().filter(|row| !row.graph.calls.is_empty()) {
        let file = Path::new(&row.graph.file);
        let relative = file.strip_prefix(root).unwrap_or(file);
        let dir = relative
            .parent()
            .map(|dir| dir.to_string_lossy().into_owned())
            .filter(|dir| !dir.is_empty())
            .unwrap_or_else(|| ".".to_owned());
        let entry = dirs.entry(dir).or_default();
        entry.0 += row.graph.calls.len();
        entry.1 += 1;
    }
    let mut dirs: Vec<(String, (usize, usize))> = dirs.into_iter().collect();
    dirs.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
    dirs
}
