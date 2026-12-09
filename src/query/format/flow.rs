//! `flow` formázó: minden if/match/switch ága a sortartományával, és az ágban lévő hívások kategóriánként.
//!
//! A végén a ciklusok, amelyekben lekérdezés fut (N+1). A lekérdezés nélküli ciklus egy rövid sort kap, ha projekt-
//! metódust hív (`loop L22-24 foreach Customer::all() → no query (label())`; a fájlon kívüli hívott nincs átnézve:
//! `→ no query here (unchecked: TaxService::rate())`), vagy ha a forrása előre tölt (`→ eager with('orders'), no
//! N+1`); a hívás nélküli ciklus néma:
//! `loop L13-15 foreach Customer::all() → query L14 Order::where()`. A lekérdezés a ciklus törzsében álló
//! adatbázis-hívás (a hatás-szabályok szerint), a ciklusból hívott, fájlon belüli segédmetódusé (`query? L30
//! Order::where() via L14 $this->spent()`), vagy a ciklusváltozó relációjának elérése (`query? L23
//! $order->customer`; a fájl magában nem tudja, hogy a név reláció-e, ezért `?`). Az előre betöltött reláció
//! (`with('orders')`) és a tiszta segéd nem ad sort. A memóriabeli kollekción hívott `first` / `get` / `count` nem
//! lekérdezés (a frontend a hívást a kollekcióra oldja fel). A bizonytalan ciklus (egy ismeretlen metódus soronkénti
//! closure-je: `loop L9 column? $table → query? L9 Order::where()`) fajtája és minden lekérdezése `?`-es.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::Formatter;
use super::selection::selected;
use crate::algo::effects::{call_label, db_effect_of};
use crate::model::{Call, FileGraph, Method};
use crate::query::QueryResult;

/// Egy ciklus-sorban legfeljebb ennyi lekérdezés, a többi `… +N`.
const MAX_QUERIES: usize = 6;
/// A ciklusból hívott segédmetódusok követési mélysége (fájlon belül).
const HELPER_DEPTH: usize = 3;

/// Egy lekérdezés a ciklusban.
struct Query {
    line: u32,
    text: String,
    /// Bizonytalan (`query?`): név szerinti író ige, segéden át elért, vagy reláció-jelölt.
    unsure: bool,
    /// A ciklusbeli hívás (sor, szöveg), amelyiken át a segédmetódus lekérdezése fut.
    via: Option<(u32, String)>,
}

/// A hívás rövid szövege: `Order::where()`, `$this->spent()`, `$order->save()`.
fn call_text(call: &Call, path: &str) -> String {
    match (call.kind.as_str(), call.on.as_deref()) {
        ("method_call" | "nullsafe_method_call", Some("this")) => {
            format!("$this->{}()", call.target)
        }
        ("method_call" | "nullsafe_method_call", Some(on)) if on.starts_with('$') => {
            format!("{on}->{}()", call.target)
        }
        ("method_call" | "nullsafe_method_call", Some(on)) if on.starts_with("this->") => {
            format!("${on}->{}()", call.target)
        }
        ("method_call" | "nullsafe_method_call", _) => format!("->{}()", call.target),
        ("static_call", _) => format!("{}()", call_label(call, path)),
        ("new", _) => format!("new {}", call.target),
        _ => format!("{}()", call.target),
    }
}

/// A hívás fájlon belüli célja: `$this->m()`, `self::m()` / `static::m()` / `Osztály::m()` a saját osztályban, vagy
/// a fájl saját függvénye.
fn local_method<'g>(graph: &'g FileGraph, call: &Call) -> Option<&'g Method> {
    let own = |name: &str| {
        graph
            .methods
            .iter()
            .find(|method| method.container == call.container && method.name == name)
    };
    match call.kind.as_str() {
        "method_call" | "nullsafe_method_call" if call.on.as_deref() == Some("this") => {
            own(&call.target)
        }
        "static_call" => {
            let (class, name) = call.target.rsplit_once("::")?;
            (matches!(class, "self" | "static") || Some(class) == call.container.as_deref())
                .then(|| own(name))
                .flatten()
        }
        "func_call" => graph
            .methods
            .iter()
            .find(|method| method.container.is_none() && method.name == call.target),
        _ => None,
    }
}

/// A lekérdezés nélküli ciklus-sorban legfeljebb ennyi hívott név.
const MAX_QUIET_CALLS: usize = 3;

/// A ciklus forrásának előtöltése szó szerint (`with('orders')`, `load('items')`), ha van: a `with(` / `load(`
/// hívás a zárójel párjáig, ha string-literált kap. A forrás szövege legfeljebb 60 karakter, a levágott (pár nélküli) hívás nem számít.
fn eager_part(source: &str) -> Option<&str> {
    let at = ["::with(", "->with(", "->load("]
        .iter()
        .filter_map(|name| source.find(name).map(|at| at + 2))
        .min()?;
    let rest = &source[at..];
    let mut depth = 0usize;
    for (i, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    // relációnevet (string-literált) kapó hívás; a `->with($x)` bármi lehet
                    let call = &rest[..=i];
                    return call.contains(['\'', '"']).then_some(call);
                }
            }
            _ => {}
        }
    }
    None
}

/// A lekérdezés nélküli ciklus sorának vége (`None`: a ciklus néma). `checked`: a fájlon belüli, átnézett
/// segédek; `unchecked`: a fájlon kívüli projekt-hívások (ott lehet lekérdezés — a sor ezt nem állítja).
fn quiet_tail(source: Option<&str>, checked: &[String], unchecked: &[String]) -> Option<String> {
    let list = |names: &[String]| {
        let mut shown = names
            .iter()
            .take(MAX_QUIET_CALLS)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if names.len() > MAX_QUIET_CALLS {
            shown.push_str(&format!(", +{}", names.len() - MAX_QUIET_CALLS));
        }
        shown
    };
    let eager = source.and_then(eager_part);
    let mut tail = match (eager, unchecked.is_empty(), checked.is_empty()) {
        (Some(eager), true, _) => return Some(format!("eager {eager}, no N+1")),
        (Some(eager), false, _) => format!("eager {eager}, no query here"),
        (None, true, true) => return None,
        (None, true, false) => return Some(format!("no query ({})", list(checked))),
        (None, false, _) => "no query here".to_owned(),
    };
    tail.push_str(&format!(" (unchecked: {})", list(unchecked)));
    Some(tail)
}

/// Feloldott metódus- / függvényhívás a fájlon kívülre (nem beépített, nem keretrendszer / csomag, nem
/// hivatkozás): a törzse itt nem látszik, ott futhat lekérdezés. A kategória maga nem dönt: a konstruktorban
/// injektált szolgáltatás hívása (`$this->orders->settle()`) feloldva is `external_call`.
fn leaves_file(call: &Call) -> bool {
    call.resolved.is_some()
        && !call.is_reference()
        && matches!(
            call.kind.as_str(),
            "method_call" | "nullsafe_method_call" | "static_call" | "func_call"
        )
        && !matches!(
            call.category.as_str(),
            "framework_use" | "package_use" | "global_helper"
        )
        && !super::outline::is_std_category(&call.category)
}

/// A segédmetódus (és fájlon belüli hívottjai, `depth` mélységig) adatbázis-hívásai: (sor, szöveg). Az `outside`
/// az út közben talált, fájlon kívülre menő projekt-hívásokat gyűjti (`leaves_file`).
fn helper_queries(
    graph: &FileGraph,
    method: &Method,
    depth: usize,
    seen: &mut Vec<(Option<String>, String)>,
    outside: &mut Vec<String>,
) -> Vec<(u32, String)> {
    let key = (method.container.clone(), method.name.clone());
    if depth == 0 || seen.contains(&key) {
        return Vec::new();
    }
    seen.push(key);
    let mut out = Vec::new();
    for call in graph.calls.iter().filter(|call| {
        call.container == method.container && call.caller.as_deref() == Some(method.name.as_str())
    }) {
        if db_effect_of(call, &graph.file).is_some() {
            out.push((call.line, call_text(call, &graph.file)));
        } else if let Some(next) = local_method(graph, call) {
            out.extend(helper_queries(graph, next, depth - 1, seen, outside));
        } else if leaves_file(call) {
            let text = call_text(call, &graph.file);
            if !outside.contains(&text) {
                outside.push(text);
            }
        }
    }
    out
}

/// A ciklus-sorok: ciklusonként egy sor a benne futó lekérdezésekkel; `picked` a kijelölt metódusokra szűr. A
/// lekérdezés a legbelső őt tartalmazó ciklusnál áll; a biztos ciklus megelőzi a bizonytalant (egy `foreach`
/// törzsében a hívás biztosan ismétlődik, akkor is, ha egy soronkénti closure-ben áll — mint a `model::loop_guess`).
fn loop_lines(graph: &FileGraph, picked: &dyn Fn(&Option<String>) -> bool) -> Vec<String> {
    let loops = &graph.loops;
    let mut found: Vec<Vec<Query>> = loops.iter().map(|_| Vec::new()).collect();
    // a lekérdezés nélküli sorhoz: az átnézett (fájlon belüli) és az át nem nézett (fájlon kívüli) projekt-hívások
    let mut checked: Vec<Vec<String>> = loops.iter().map(|_| Vec::new()).collect();
    let mut unchecked: Vec<Vec<String>> = loops.iter().map(|_| Vec::new()).collect();
    let note = |list: &mut Vec<String>, text: String| {
        if !list.contains(&text) {
            list.push(text);
        }
    };
    let owner = |call: &Call| {
        loops
            .iter()
            .enumerate()
            .filter(|(_, fact)| fact.holds(call))
            .min_by_key(|(at, fact)| (fact.unsure, fact.end_line - fact.line, *at))
            .map(|(at, _)| at)
    };
    for call in graph.calls.iter().filter(|call| call.in_loop) {
        let Some(at) = owner(call) else {
            continue;
        };
        if let Some(unsure) = db_effect_of(call, &graph.file) {
            found[at].push(Query {
                line: call.line,
                text: call_text(call, &graph.file),
                // bizonytalan ciklusban (`->column(fn ($row) => …)`) a biztos lekérdezés is csak talán ismétlődik
                unsure: unsure || loops[at].unsure,
                via: None,
            });
        } else if let Some(method) = local_method(graph, call) {
            let via = (call.line, call_text(call, &graph.file));
            let name = call.target.rsplit("::").next().unwrap_or(&call.target);
            note(&mut checked[at], format!("{name}()"));
            let mut outside = Vec::new();
            let queries =
                helper_queries(graph, method, HELPER_DEPTH, &mut Vec::new(), &mut outside);
            for text in outside {
                note(&mut unchecked[at], text);
            }
            for (line, text) in queries {
                found[at].push(Query {
                    line,
                    text,
                    unsure: true,
                    via: Some(via.clone()),
                });
            }
        } else if leaves_file(call) {
            // feloldott projekt-hívás a fájlon kívülre: a törzse itt nem látszik
            note(&mut unchecked[at], call_text(call, &graph.file));
        }
    }
    for (at, fact) in loops.iter().enumerate() {
        for read in &fact.lazy {
            found[at].push(Query {
                line: read.line,
                text: read.text.clone(),
                unsure: true,
                via: None,
            });
        }
    }
    let mut out = Vec::new();
    for (at, (fact, mut queries)) in loops.iter().zip(found).enumerate() {
        if !picked(&fact.caller) {
            continue;
        }
        // soronként (és belépő hívásonként) egy lekérdezés: a biztos az első
        queries.sort_by_key(|query| {
            (
                query.line,
                query.via.as_ref().map(|via| via.0),
                query.unsure,
            )
        });
        queries.dedup_by(|b, a| {
            a.line == b.line && a.via.as_ref().map(|via| via.0) == b.via.as_ref().map(|via| via.0)
        });
        let range = if fact.end_line > fact.line {
            format!("L{}-{}", fact.line, fact.end_line)
        } else {
            format!("L{}", fact.line)
        };
        let kind = if fact.unsure {
            format!("{}?", fact.kind)
        } else {
            fact.kind.clone()
        };
        let head = match &fact.source {
            Some(source) => format!("{kind} {source}"),
            None => kind,
        };
        if queries.is_empty() {
            // a lekérdezés nélküli, bizonytalan ciklus (talán nem is ciklus) néma marad
            if !fact.unsure
                && let Some(tail) = quiet_tail(fact.source.as_deref(), &checked[at], &unchecked[at])
            {
                out.push(format!("loop {range} {head} → {tail}"));
            }
            continue;
        }
        let shown: Vec<String> = queries
            .iter()
            .take(MAX_QUERIES)
            .map(|query| {
                let mark = if query.unsure { "?" } else { "" };
                let via = match &query.via {
                    Some((line, text)) => format!(" via L{line} {text}"),
                    None => String::new(),
                };
                format!("query{mark} L{} {}{via}", query.line, query.text)
            })
            .collect();
        let mut line = format!("loop {range} {head} → {}", shown.join(" · "));
        if queries.len() > MAX_QUERIES {
            line.push_str(&format!(" … +{}", queries.len() - MAX_QUERIES));
        }
        out.push(line);
    }
    out
}

const EMPTY_EN: &str = "(no if/match/switch branches in the selected part — for the body: --format outline, then a targeted Read)\n";
const EMPTY_HU: &str = "(nincs if/match/switch elágazás a kiválasztott részben — a törzshöz: --format outline, utána célzott Read)\n";

pub struct Flow;

impl Formatter for Flow {
    fn format(&self, rows: &[QueryResult], lang: crate::i18n::Lang) -> String {
        let mut out = String::new();
        for row in rows {
            let graph = selected(row);
            let picked = |caller: &Option<String>| {
                row.methods.as_ref().is_none_or(|names| {
                    caller.as_ref().is_some_and(|caller| names.contains(caller))
                })
            };
            // a teljes gráfból: a ciklusból hívott segédmetódus hívásai a kijelölésen kívül is kellenek
            let loops = loop_lines(&row.graph, &picked);
            if graph.control_flow.is_empty() && loops.is_empty() {
                continue;
            }
            writeln!(
                out,
                "FILE  {}{}",
                graph.file,
                crate::io::protect_mark(&graph.file)
            )
            .unwrap();
            out.push_str(&super::parse_error_lines(&graph, lang));
            for cf in &graph.control_flow {
                writeln!(
                    out,
                    "{} ({})  {}::{}  L{}",
                    cf.kind,
                    cf.cond.as_deref().unwrap_or(""),
                    cf.container.as_deref().unwrap_or(""),
                    cf.caller.as_deref().unwrap_or(""),
                    cf.line
                )
                .unwrap();
                for b in &cf.branches {
                    let fall = if b.fall_through == Some(true) {
                        " [fall-through]"
                    } else {
                        ""
                    };
                    writeln!(out, "  {}  L{}-{}{fall}", b.label, b.start_line, b.end_line).unwrap();
                    let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
                    for call in graph.calls.iter().filter(|c| {
                        c.caller == cf.caller
                            && c.container == cf.container
                            && c.line >= b.start_line
                            && c.line <= b.end_line
                    }) {
                        let target = call.resolved.as_deref().unwrap_or(&call.target);
                        groups.entry(&call.category).or_default().push(target);
                    }
                    let mut groups: Vec<_> = groups.into_iter().collect();
                    groups.sort_by_key(|(category, _)| crate::model::category_rank(category));
                    for (category, mut targets) in groups {
                        targets.sort_unstable();
                        targets.dedup();
                        writeln!(out, "    {category} {}", targets.join(", ")).unwrap();
                    }
                }
            }
            for line in loops {
                writeln!(out, "{line}").unwrap();
            }
        }
        // A callgraph a kimenet végi üres sorokat levágja ($(cat)), és egy sortöréssel zár.
        let trimmed = out.trim_end_matches('\n');
        if trimmed.is_empty() {
            lang.pick(EMPTY_EN, EMPTY_HU).to_string()
        } else {
            format!("{trimmed}\n")
        }
    }
}
