//! Konstruktor-injektálási függőségek (PHP): az `A` osztály `__construct`-jának típusos paramétere (`private B $b`)
//! `A → B` él. A körük azért baj, mert egyik osztály sem példányosítható a másik nélkül (a DI-konténer sem tudja
//! feloldani). Csak a projekt saját osztályai közti, egyértelmű (nem unió / metszet) típus számít.

use std::collections::HashMap;

use super::cycles::{full_name, related};
use super::scc::{self, Adjacency};
use crate::algo::project::Facts;
use crate::index::TypeHierarchy;
use crate::model::FileGraph;

/// A konstruktor-függőségek gráfja: osztályok és a paraméter helye szerinti élek.
pub(crate) struct Ctor {
    /// Osztály: (név, a fájl abszolút útja).
    pub classes: Vec<(String, String)>,
    pub adj: Adjacency,
    /// (honnan, hová) → (a fájl útja, a paraméter sora) — az első előfordulás.
    pub sites: HashMap<(usize, usize), (String, u32)>,
}

/// Az osztály kulcsa: `névtér\Név`, kisbetűsítve (a PHP osztálynevek érzéketlenek).
fn class_key(namespace: Option<&str>, name: &str) -> String {
    match namespace {
        Some(ns) if !ns.is_empty() => format!("{ns}\\{name}").to_ascii_lowercase(),
        _ => name.to_ascii_lowercase(),
    }
}

/// A paraméter típusa és neve: `?B $b = null` → (`B`, `b`); típus nélkül, uniónál, metszetnél `None`.
pub(crate) fn param_type(param: &str) -> Option<(String, String)> {
    let head = param.split(" = ").next().unwrap_or(param);
    let mut tokens = head.split_whitespace().filter(|token| *token != "readonly");
    let ty = tokens.next()?;
    let var = tokens.next()?;
    let name = var.trim_start_matches(['&', '.']).strip_prefix('$')?;
    if ty.contains(['|', '&', '$']) {
        return None;
    }
    let ty = ty.trim_start_matches('?');
    (!ty.is_empty()).then(|| (ty.to_owned(), name.to_owned()))
}

/// A típus teljes, kisbetűs kulcsa a fájl importjai és névtere szerint.
fn resolve(graph: &FileGraph, ty: &str) -> String {
    if let Some(full) = ty.strip_prefix('\\') {
        return full.to_ascii_lowercase();
    }
    let first = ty.split('\\').next().unwrap_or(ty);
    if let Some(full) = graph.imports.get(first) {
        let rest = ty.strip_prefix(first).unwrap_or("");
        return format!("{}{rest}", full.trim_start_matches('\\')).to_ascii_lowercase();
    }
    class_key(graph.namespace.as_deref(), ty)
}

/// A projekt PHP-fájljaiból: osztályok és a konstruktor-paraméterek élei.
pub(crate) fn build(facts: &[Facts<'_>], hierarchy: &TypeHierarchy) -> Ctor {
    let mut families: HashMap<String, Vec<String>> = HashMap::new();
    let php = || facts.iter().filter(|(path, _)| path.ends_with(".php"));
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut classes: Vec<(String, String)> = Vec::new();
    for (path, graph) in php() {
        for container in graph.containers.iter().filter(|c| c.kind == "class") {
            let key = class_key(graph.namespace.as_deref(), &container.name);
            ids.entry(key).or_insert_with(|| {
                classes.push((container.name.clone(), (*path).to_owned()));
                classes.len() - 1
            });
        }
    }
    let mut adj: Adjacency = vec![Vec::new(); classes.len()];
    let mut sites: HashMap<(usize, usize), (String, u32)> = HashMap::new();
    for (path, graph) in php() {
        for method in graph
            .methods
            .iter()
            .filter(|m| m.name.eq_ignore_ascii_case("__construct"))
        {
            let Some(owner) = method.container.as_deref() else {
                continue;
            };
            let Some(&from) = ids.get(&class_key(graph.namespace.as_deref(), owner)) else {
                continue;
            };
            for param in &method.params {
                let Some((ty, name)) = param_type(param) else {
                    continue;
                };
                let Some(&to) = ids.get(&resolve(graph, &ty)) else {
                    continue;
                };
                if to == from || adj[from].contains(&to) {
                    continue;
                }
                // öröklés / interfész / trait: nem injektálási kör
                let (a, b) = (
                    full_name(graph.namespace.as_deref(), owner),
                    full_name(None, &resolve(graph, &ty)),
                );
                if related(hierarchy, &mut families, &a, &b) {
                    continue;
                }
                adj[from].push(to);
                // a promotált paraméter a saját során áll (property), egyébként a konstruktor során
                let line = graph
                    .properties
                    .iter()
                    .find(|p| p.container.as_deref() == Some(owner) && p.name == name)
                    .map_or(method.line, |p| p.line);
                sites.insert((from, to), ((*path).to_owned(), line));
            }
        }
    }
    Ctor {
        classes,
        adj,
        sites,
    }
}

impl Ctor {
    /// A legalább két osztályos körök (komponensenként egy tanú-körrel): (a komponens tagjai, kör).
    pub(crate) fn cycles(&self) -> Vec<(Vec<usize>, Vec<usize>)> {
        scc::components(&self.adj)
            .into_iter()
            .map(|members| {
                let mut cycle = scc::witness(&self.adj, &members);
                scc::rotate_to_min(&mut cycle, |c| self.classes[c].clone());
                (members, cycle)
            })
            .filter(|(_, cycle)| !cycle.is_empty())
            .collect()
    }
}
