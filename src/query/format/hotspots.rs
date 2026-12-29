//! `hotspots` formázó a megadott fájlokra: metódusonként a hívók (`in`), a hívás-célok (`out`) és a vezérlési ágak
//! (`cc`) száma, a legnagyobb 20. Csak a lekérdezett fájlokban definiált metódusok számítanak, és az `in` csak az
//! ezekből a fájlokból jövő hívókat látja (a fejsor ezt ki is mondja) — a projekt-szintű rangsor a mappa
//! `--format hotspots`-ja (`crate::algo::centrality`). A nevek rövidek (`Osztály::metódus`), a mezők szóközzel
//! tagoltak, mint a mappa-nézetben. A `depth` a metódus legmélyebb beágyazása, render-időben a forrásból
//! (`summary_metrics`); olvashatatlan forrásnál vagy nem kód-fájlnál elmarad.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::Formatter;
use super::selection::selected;
use crate::i18n::Lang;
use crate::model::{Call, FileGraph};
use crate::query::QueryResult;

/// A kiírt metódusok száma.
const TOP: usize = 20;

/// Egy saját metódus számlálói.
#[derive(Default)]
struct Degree {
    /// A kiírt név (`Osztály::metódus`, konténer nélkül a név); üres, amíg a definíciót nem láttuk.
    label: String,
    /// A definíció sora (a `rows` sorszáma) és sortartománya.
    row: usize,
    range: (u32, u32),
    /// A hívó metódusok (a megadott fájlokból) és a hívás-célok, ismétlődés nélkül.
    callers: BTreeSet<String>,
    targets: BTreeSet<String>,
    cyclomatic: usize,
    /// A definíció indexe a fájl metódusai közt (a mélység számolásához).
    method: usize,
}

impl Degree {
    fn total(&self) -> usize {
        self.callers.len() + self.targets.len() + self.cyclomatic
    }
}

/// A fájl névtér-előtagja a kulcsokhoz (`App\Services\`, névtér nélkül üres).
fn prefix(graph: &FileGraph) -> String {
    graph
        .namespace
        .as_ref()
        .filter(|ns| !ns.is_empty())
        .map(|ns| format!("{ns}\\"))
        .unwrap_or_default()
}

/// A metódus kulcsa: `Ns\Osztály::név`, konténer nélkül `Ns\__top__::név` (a feloldott hívás-célok alakja).
fn symbol(ns: &str, container: Option<&str>, name: &str) -> String {
    format!("{ns}{}::{name}", container.unwrap_or("__top__"))
}

/// A hívott saját metódus kulcsa, ha a hívás a megadott fájlok egyik definíciójára mutat: a feloldott cél; a saját
/// példányon át hívott (`$this->m()`, feloldatlan belső) a hívó konténerének metódusa; a puszta függvényhívás a
/// fájl konténer nélküli függvénye.
fn callee(ns: &str, call: &Call, known: &BTreeMap<String, Degree>) -> Option<String> {
    if let Some(resolved) = call.resolved.as_deref() {
        let key = resolved.trim_start_matches('\\').to_owned();
        return known.contains_key(&key).then_some(key);
    }
    let mut candidates = Vec::new();
    if call.category == "internal_helper" {
        candidates.push(symbol(ns, call.container.as_deref(), &call.target));
    }
    if call.kind == "func_call" {
        candidates.push(symbol(ns, None, &call.target));
    }
    candidates.into_iter().find(|key| known.contains_key(key))
}

pub struct Hotspots;

impl Formatter for Hotspots {
    fn format(&self, rows: &[QueryResult], lang: Lang) -> String {
        let graphs: Vec<Cow<'_, FileGraph>> = rows.iter().map(selected).collect();
        // a BTreeMap kódpont szerint rendezett: holtversenynél a stabil rendezés ezt a sorrendet tartja
        let mut degrees: BTreeMap<String, Degree> = BTreeMap::new();
        for (row, graph) in graphs.iter().enumerate() {
            let ns = prefix(graph);
            for (at, m) in graph.methods.iter().enumerate() {
                let entry = degrees
                    .entry(symbol(&ns, m.container.as_deref(), &m.name))
                    .or_default();
                if entry.label.is_empty() {
                    entry.label = match m.container.as_deref() {
                        Some(container) => format!("{container}::{}", m.name),
                        None => m.name.clone(),
                    };
                    entry.row = row;
                    entry.method = at;
                    entry.range = (m.line, m.end_line.unwrap_or(m.line));
                }
            }
        }
        for graph in &graphs {
            let ns = prefix(graph);
            for call in graph.calls.iter().filter(|call| !call.is_dynamic()) {
                let caller = symbol(
                    &ns,
                    call.container.as_deref(),
                    call.caller.as_deref().unwrap_or(""),
                );
                if let Some(key) = callee(&ns, call, &degrees).filter(|key| *key != caller)
                    && let Some(entry) = degrees.get_mut(&key)
                {
                    entry.callers.insert(caller.clone());
                }
                if let Some(entry) = degrees.get_mut(&caller) {
                    let target = call.resolved.as_deref().unwrap_or(&call.target);
                    entry.targets.insert(target.to_owned());
                }
            }
            for flow in &graph.control_flow {
                let id = symbol(
                    &ns,
                    flow.container.as_deref(),
                    flow.caller.as_deref().unwrap_or(""),
                );
                if let Some(entry) = degrees.get_mut(&id) {
                    entry.cyclomatic += flow.branches.len();
                }
            }
        }
        let mut ranked: Vec<&Degree> = degrees
            .values()
            .filter(|degree| !degree.label.is_empty() && degree.total() > 0)
            .collect();
        if ranked.is_empty() {
            return String::new();
        }
        ranked.sort_by_key(|degree| std::cmp::Reverse(degree.total()));
        let (shown, total) = (ranked.len().min(TOP), ranked.len());
        // egy fájlnál az út egyszer, a fejsorban áll; több fájlnál soronként (`fájl:sor-sor`)
        let single = rows.len() == 1;
        let scope = if single {
            rows[0].graph.file.clone()
        } else {
            let n = rows.len();
            crate::tfl!(lang, "{n} files", "{n} fájl")
        };
        // a kiírt metódusok mélysége és kognitív bonyolultsága a fájlok forrásából (fájlonként egyszer olvasva)
        let mut sources: BTreeMap<usize, Option<String>> = BTreeMap::new();
        let measured: Vec<(Option<usize>, Option<usize>)> = ranked
            .iter()
            .take(TOP)
            .map(|degree| {
                let graph = &graphs[degree.row];
                let source = sources
                    .entry(degree.row)
                    .or_insert_with(|| super::summary_metrics::read_source(&graph.file));
                let (Some(m), Some(source)) = (graph.methods.get(degree.method), source.as_deref())
                else {
                    return (None, None);
                };
                (
                    super::summary_metrics::method_depth(&graph.file, source, m),
                    crate::core::cognitive::cognitive(
                        &graph.file,
                        source,
                        degree.range.0,
                        degree.range.1,
                        &m.name,
                    ),
                )
            })
            .collect();
        let mut legend = String::new();
        if measured.iter().any(|(depth, _)| depth.is_some()) {
            legend.push_str(lang.pick(
                ", depth = deepest nesting",
                ", depth = legmélyebb beágyazás",
            ));
        }
        if measured.iter().any(|(_, cog)| cog.is_some()) {
            legend.push_str(lang.pick(", cog = cognitive", ", cog = kognitív"));
        }
        let mut out = crate::tfl!(
            lang,
            "hotspots in {scope}, top {shown} of {total} (in = callers in the listed files only, out = distinct call targets, cc = branches{legend})\n",
            "hotspotok itt: {scope}, a {shown} legnagyobb a {total}-ból (in = csak a megadott fájlok hívói, out = különböző hívás-célok, cc = ágak{legend})\n"
        );
        for (degree, (depth, cog)) in ranked.into_iter().take(TOP).zip(measured) {
            let (start, end) = degree.range;
            let place = if single {
                format!("L{start}-{end}")
            } else {
                format!("{}:{start}-{end}", rows[degree.row].graph.file)
            };
            let depth = depth.map(|d| format!(" depth:{d}")).unwrap_or_default();
            let cog = cog.map(|c| format!(" cog:{c}")).unwrap_or_default();
            out.push_str(&format!(
                "{}  {place}  in:{} out:{} cc:{}{depth}{cog}\n",
                degree.label,
                degree.callers.len(),
                degree.targets.len(),
                degree.cyclomatic
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn php(path: &str, text: &str) -> QueryResult {
        let graph = crate::lang::php::PhpBackend::with_defaults()
            .analyze_source(path, text.as_bytes())
            .graph;
        QueryResult::new(graph, None)
    }

    const SERVICE: &str = "<?php\nnamespace App;\n\nclass Service\n{\n    public function place(Order $order): void\n    {\n        $this->settle($order);\n        $this->settle($order);\n        $order->save();\n    }\n\n    public function settle(Order $order): void\n    {\n        if ($order->paid) {\n            return;\n        }\n        $order->pay();\n    }\n\n    public function idle(): void\n    {\n    }\n}\n";

    #[test]
    fn a_file_lists_short_names_with_local_callers_and_space_separated_fields() {
        let out = Hotspots.format(&[php("/p/app/Service.php", SERVICE)], Lang::En);
        let lines: Vec<&str> = out.lines().collect();
        assert!(
            lines[0].starts_with("hotspots in /p/app/Service.php, top 2 of 2 (in = callers in"),
            "{out}"
        );
        // a `$this->settle()` a saját osztály metódusát hívja: egy hívó (a két hívás egy metódusból jön)
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("Service::settle  L13-19  in:1 out:1 cc:")),
            "{out}"
        );
        assert!(
            lines.contains(&"Service::place  L6-11  in:0 out:2 cc:0"),
            "{out}"
        );
        // hívás és ág nélküli metódus nincs a listán; nincs tabulátor és névtér
        assert!(!out.contains("idle"), "{out}");
        assert!(!out.contains('\t') && !out.contains("App\\"), "{out}");
    }

    #[test]
    fn several_files_carry_the_file_on_each_line() {
        let rows = [
            php("/p/app/Service.php", SERVICE),
            php(
                "/p/app/Job.php",
                "<?php\nnamespace App;\n\nclass Job\n{\n    public function handle(Service $service, Order $order): void\n    {\n        $service->settle($order);\n    }\n}\n",
            ),
        ];
        let out = Hotspots.format(&rows, Lang::En);
        assert!(out.starts_with("hotspots in 2 files, top 3 of 3 "), "{out}");
        // a másik fájl hívója is számít: a `settle` két különböző metódusból hívott
        assert!(
            out.contains("Service::settle  /p/app/Service.php:13-19  in:2 out:1 cc:"),
            "{out}"
        );
        assert!(
            out.contains("Job::handle  /p/app/Job.php:6-9  in:0 out:1 cc:0\n"),
            "{out}"
        );
    }
}
