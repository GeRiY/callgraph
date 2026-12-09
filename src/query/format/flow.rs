//! `flow` formázó: minden if/match/switch ága a sortartományával, és az ágban lévő hívások kategóriánként.
//!
//! A végén a ciklusok, amelyekben lekérdezés fut (N+1; a lekérdezés nélküli ciklus nem kap sort):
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

/// A segédmetódus (és fájlon belüli hívottjai, `depth` mélységig) adatbázis-hívásai: (sor, szöveg).
fn helper_queries(
    graph: &FileGraph,
    method: &Method,
    depth: usize,
    seen: &mut Vec<(Option<String>, String)>,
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
            out.extend(helper_queries(graph, next, depth - 1, seen));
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
            for (line, text) in helper_queries(graph, method, HELPER_DEPTH, &mut Vec::new()) {
                found[at].push(Query {
                    line,
                    text,
                    unsure: true,
                    via: Some(via.clone()),
                });
            }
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
    for (fact, mut queries) in loops.iter().zip(found) {
        if queries.is_empty() || !picked(&fact.caller) {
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
