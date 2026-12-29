//! `field` folyam-sorai a tárolt adatfolyam-tényekből (`FileGraph::flows`):
//! `request   OrderController::update L44 $request->validated('status') → $order->status (L47)`.
//! `request   PUT /orders/{order} · OrderController::update L44 $request->validated('status') → $order->status (L47)`.
//! Az útvonal csak akkor áll ott, ha a metódusnak pontosan egy route-ja van. `?`: ismeretlen / csak a családbeli
//! fogadó-típus, feltételes él, vagy nem biztosan validált kulcs.

use std::collections::HashSet;
use std::path::Path;

use super::rel_path;
use crate::analysis::Analyzer;
use crate::index::ReturnTable;
use crate::locate::ProjectSource;
use crate::model::{FileGraph, FlowFact, FlowSource};
use crate::packages::frameworks::laravel::{Action, Route, rule_sources, short_class};
use crate::packages::frameworks::{DiskProjectFiles, Laravel};

/// Ennyi sor íródik ki (a többi `+N more`).
const MAX_ROWS: usize = 6;

#[derive(Default)]
pub(super) struct Flows {
    pub lines: Vec<String>,
    /// Van-e `?` nélküli sor.
    pub sure: bool,
}

struct Wanted<'a> {
    class: &'a str,
    field: &'a str,
    table: Option<&'a str>,
    family: &'a HashSet<String>,
}

impl Wanted<'_> {
    /// A nyelő fogadója a kért osztály-e: `Some(bizonytalan)`.
    fn receiver(&self, fact: &FlowFact, returns: Option<&ReturnTable>) -> Option<bool> {
        let Some(ty) = fact.ty.as_deref() else {
            // reláció-lánc (`->contacts()->create()`): a reláció célmodellje dönt
            if let Some(targets) = relation_name(fact)
                .and_then(|name| returns.and_then(|table| table.relation_targets(name)))
            {
                return self.among(&targets);
            }
            // ismeretlen fogadó: csak a név szerint egyező kulcs, `?` jellel
            let named = !fact.prop.is_empty() && matches!(fact.src, FlowSource::Key(_));
            return named.then_some(true);
        };
        if let Some(table) = ty.strip_prefix("table:") {
            return (self.table == Some(table)).then_some(false);
        }
        let name = short_class(ty);
        if name == self.class {
            Some(false)
        } else {
            self.family.contains(name).then_some(true)
        }
    }

    /// A reláció-célok közt: mind a kért osztály → biztos, egyik sem (a családja sem) → nem ide tartozik.
    fn among(&self, targets: &[&str]) -> Option<bool> {
        let mine = |target: &&str| short_class(target) == self.class;
        if targets.iter().all(mine) {
            return Some(false);
        }
        targets
            .iter()
            .any(|target| mine(target) || self.family.contains(short_class(target)))
            .then_some(true)
    }
}

/// A nyelő fogadója reláció-hívás alakú-e (`contacts()`): a metódus neve.
fn relation_name(fact: &FlowFact) -> Option<&str> {
    fact.on.strip_suffix("()").filter(|name| !name.is_empty())
}

/// Szerepel-e a mező a szabályok közt; `None`: nem olvasható ki (nincs szabály-forrás, `...parent::rules()`).
fn listed(text: &str, field: &str, mine: impl Fn(Option<&str>, &str) -> bool) -> Option<bool> {
    let nested = format!("{field}.");
    let mut seen = false;
    let mut open = false;
    for source in rule_sources(text) {
        if !mine(source.container.as_deref(), &source.method) {
            continue;
        }
        seen = true;
        for rule in &source.fields {
            if rule.field == field || rule.field.starts_with(&nested) {
                return Some(true);
            }
            open |= rule.field.is_empty();
        }
    }
    (seen && !open).then_some(false)
}

/// A kérés-adat egészéből jut-e a mezőbe: `Some(bizonytalan)`.
fn through_bulk(
    fact: &FlowFact,
    field: &str,
    file: &Path,
    files: &[(&Path, &FileGraph)],
) -> Option<bool> {
    let FlowSource::All {
        form,
        validated,
        except,
    } = &fact.src
    else {
        return None;
    };
    if except.iter().any(|key| key == field) || super::AUTO_COLUMNS.contains(&field) {
        return None;
    }
    let found = match form {
        Some(form) => files
            .iter()
            .find(|(_, graph)| graph.containers.iter().any(|c| c.name == *form))
            .and_then(|(path, _)| crate::io::read_source_lossy(path).ok())
            .and_then(|text| listed(&text, field, |class, _| class == Some(form.as_str()))),
        None => crate::io::read_source_lossy(file).ok().and_then(|text| {
            listed(&text, field, |class, method| {
                class == fact.container.as_deref() && method == fact.caller
            })
        }),
    };
    match found {
        Some(true) => Some(!validated),
        Some(false) => None,
        None => Some(true),
    }
}

/// A metódus route-ja (`PUT /contacts/{contact}`), ha pontosan egy van.
fn route_of(routes: &[Route], class: &str, method: &str) -> Option<String> {
    let mut found = routes.iter().filter(|route| {
        matches!(&route.action, Action::Controller { class: c, method: m }
            if short_class(c) == class && m == method)
    });
    let route = found.next()?;
    found
        .next()
        .is_none()
        .then(|| format!("{} {}", route.verb, route.uri))
}

fn row(fact: &FlowFact, file: &str, field: &str, unsure: bool, routes: &[Route]) -> String {
    let place = match &fact.container {
        Some(class) => match route_of(routes, class, &fact.caller) {
            Some(route) => format!("{route} · {class}::{}", fact.caller),
            None => format!("{class}::{}", fact.caller),
        },
        None => file.to_owned(),
    };
    let sink = if fact.via.is_empty() {
        format!("{}->{}", fact.on, fact.prop)
    } else {
        let arrow = if fact.on.starts_with('$') || fact.on.ends_with("()") || fact.on == "…" {
            "->"
        } else {
            "::"
        };
        format!("{}{arrow}{}[{field}]", fact.on, fact.via)
    };
    let mut out = format!(
        "{:<10}{place} L{} {} → {sink} (L{})",
        "request", fact.line, fact.text, fact.to
    );
    if unsure {
        out.push('?');
    }
    out
}

/// A `class.field` mezőbe futó kérés-adatok sorai (csak Laravel-projektben).
pub(super) fn rows(
    root: &Path,
    class: &str,
    field: &str,
    table: Option<&str>,
    family: &HashSet<String>,
) -> Flows {
    if !crate::packages::open(root)
        .frameworks()
        .contains(&"laravel")
    {
        return Flows::default();
    }
    let _timing = crate::timing::span("field::flow");
    let wanted = Wanted {
        class,
        field,
        table,
        family,
    };
    ProjectSource::new(root, Analyzer::shared())
        .with_files(|files| {
            let php: Vec<(&Path, &FileGraph)> = files
                .iter()
                .filter(|f| f.code && f.path.extension().is_some_and(|e| e == "php"))
                .map(|f| (f.path, f.graph))
                .collect();
            collect(root, &wanted, &php)
        })
        .unwrap_or_default()
}

/// A route-tábla a PHP-fájlokból (ugyanaz a tény-forrás, mint a `trace`-é).
fn route_scan(root: &Path, php: &[(&Path, &FileGraph)]) -> Laravel {
    let mut laravel = Laravel::new(root);
    laravel.scan(php.iter().copied(), &DiskProjectFiles, false);
    laravel.load_psr4(&DiskProjectFiles);
    laravel
}
fn collect(root: &Path, wanted: &Wanted<'_>, php: &[(&Path, &FileGraph)]) -> Flows {
    // (bizonytalan, fájl, sor, szöveg)
    let mut found: Vec<(bool, String, u32, String)> = Vec::new();
    // a reláció-tábla csak akkor kell, ha van ismeretlen típusú reláció-láncos nyelő
    let chained = php.iter().any(|(_, graph)| {
        graph
            .flows
            .iter()
            .any(|fact| fact.ty.is_none() && relation_name(fact).is_some())
    });
    let returns = chained.then(|| {
        let paths: Vec<(String, &FileGraph)> = php
            .iter()
            .map(|(path, graph)| (path.to_string_lossy().into_owned(), *graph))
            .collect();
        let records: Vec<(&str, &FileGraph)> = paths
            .iter()
            .map(|(path, graph)| (path.as_str(), *graph))
            .collect();
        ReturnTable::build(&records)
    });
    // a route-tábla csak akkor épül, ha van mit kiírni (egyszer)
    let mut laravel: Option<Laravel> = None;
    for &(path, graph) in php {
        for fact in &graph.flows {
            let Some(mut unsure) = wanted.receiver(fact, returns.as_ref()) else {
                continue;
            };
            if fact.prop.is_empty() {
                match through_bulk(fact, wanted.field, path, php) {
                    Some(doubt) => unsure |= doubt,
                    None => continue,
                }
            } else if fact.prop != wanted.field {
                continue;
            }
            unsure |= fact.maybe;
            unsure |= fact.maybe;
            let file = rel_path(root, path);
            let routes = laravel
                .get_or_insert_with(|| route_scan(root, php))
                .route_table();
            let line = row(fact, &file, wanted.field, unsure, routes);
            found.push((unsure, file, fact.line, line));
        }
    }
    found.sort();
    found.dedup();
    let sure = found.iter().any(|(unsure, ..)| !unsure);
    let more = found.len().saturating_sub(MAX_ROWS);
    let mut lines: Vec<String> = found
        .into_iter()
        .take(MAX_ROWS)
        .map(|(.., line)| line)
        .collect();
    if let Some(last) = lines.last_mut().filter(|_| more > 0) {
        last.push_str(&format!(" · +{more} more"));
    }
    Flows { lines, sure }
}
