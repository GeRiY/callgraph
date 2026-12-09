//! Az egész osztály nem használt: nincs hivatkozás az osztályra a saját fájlján kívülről (import, `new`, `X::`,
//! `X::class`, típusjelzés, öröklés, a nevét tartalmazó string), egyik metódusát sem hívják, és nem keretrendszer-osztály.
//!
//! Külön szabály a soha nem példányosított megvalósítás (`never_instantiated`): konkrét osztály, amelynek minden őse
//! projektbeli (interfész / szülő-osztály), és amelyre a saját fájlján kívül semmi sem hivatkozik — a metódusai
//! interfész-megvalósítások, ezért a metódus-szintű jelentésből kimaradnak, pedig az osztály holt.

use std::collections::{HashMap, HashSet};

use super::rules::{framework_folder, is_php_source};
use crate::algo::graph::Certainty;
use crate::algo::project::{Project, Scope};
use crate::index::{normalize_type, plain_name};
use crate::locate::rank::is_test_path;
use crate::model::Container;

/// Az azonosító-szerű darabok (kisbetűvel) egy szövegből: a `\`, `:`, `>`, `$`, szóköz … elválaszt.
fn tokens(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Kisbetűs osztálynév → a fájlok sorszámai (a `facts` listában), amelyek hivatkoznak rá. Csak a `classes` nevei.
pub(super) fn references(
    project: &Project<'_>,
    classes: &HashSet<String>,
) -> HashMap<String, HashSet<usize>> {
    let mut found: HashMap<String, HashSet<usize>> = HashMap::new();
    let mut note = |text: &str, index: usize| {
        for token in tokens(text) {
            if classes.contains(&token) {
                found.entry(token).or_default().insert(index);
            }
        }
    };
    for (index, (_, graph)) in project.facts.iter().enumerate() {
        for (alias, full) in graph.imports.parts().0 {
            note(alias, index);
            note(full, index);
        }
        for container in &graph.containers {
            for parent in [&container.extends, &container.implements, &container.traits]
                .into_iter()
                .flatten()
                .flatten()
            {
                note(parent, index);
            }
        }
        for method in &graph.methods {
            for param in &method.params {
                note(param, index);
            }
            if let Some(ret) = &method.return_type {
                note(ret, index);
            }
        }
        for call in &graph.calls {
            note(&call.target, index);
            if let Some(resolved) = &call.resolved {
                note(resolved, index);
            }
        }
        for lit in &graph.strings {
            // mondat nem hivatkozás; az osztálynév-string (`App\Billing\X`, `X@m`) igen
            if !lit.value.contains(' ') {
                note(&lit.value, index);
            }
        }
    }
    found
}

/// Egy soha nem példányosított konkrét osztály.
pub(super) struct Orphan {
    /// A fájl sorszáma a `facts` listában.
    pub file: usize,
    pub class: String,
    /// A projekthez viszonyított út és a deklaráció sora.
    pub rel: String,
    pub line: u32,
    /// A közvetlen szülők rövid nevei (`PaymentGateway`).
    pub parents: Vec<String>,
    /// Az osztály metódusainak száma.
    pub methods: usize,
}

/// A konténer közvetlen szülei (extends, implements, trait).
fn parents_of(container: &Container) -> impl Iterator<Item = &String> {
    [&container.extends, &container.implements, &container.traits]
        .into_iter()
        .flatten()
        .flatten()
}

/// A hatókör konkrét PHP-osztályai, amelyeket semmi sem példányosíthat: van szülőjük (interfész / osztály), minden
/// (tranzitív) ősük projektbeli — vendor-ős esetén a keretrendszer példányosíthatja —, a saját fájljukon kívül
/// nincs rájuk hivatkozás (import, `new`, `X::class`, statikus hívás, típusjelzés, öröklés, osztálynév-string /
/// konfig-érték), és egyik metódusukat sem hívják biztosan kívülről. Teszt- és keretrendszer-felfedezésű mappa kimarad.
pub(super) fn never_instantiated(project: &Project<'_>, scope: &Scope) -> Vec<Orphan> {
    // normalizált teljes név → a konténer
    let mut declared: HashMap<String, &Container> = HashMap::new();
    for (path, graph) in project.facts {
        if !is_php_source(path) {
            continue;
        }
        let namespace = graph.namespace.as_deref().unwrap_or("");
        for container in &graph.containers {
            let name = plain_name(&container.name);
            let full = if namespace.is_empty() {
                name.to_owned()
            } else {
                format!("{namespace}\\{name}")
            };
            declared.entry(normalize_type(&full)).or_insert(container);
        }
    }
    // minden ős projektbeli-e (a bejárás a szülőkön felfelé)
    let all_local = |container: &Container| {
        let mut seen: HashSet<String> = HashSet::new();
        let mut stack: Vec<String> = parents_of(container)
            .map(|parent| normalize_type(parent))
            .collect();
        while let Some(key) = stack.pop() {
            let Some(parent) = declared.get(&key) else {
                return false;
            };
            if seen.insert(key) {
                stack.extend(parents_of(parent).map(|parent| normalize_type(parent)));
            }
        }
        true
    };
    let mut found: Vec<Orphan> = Vec::new();
    for (index, (path, graph)) in project.facts.iter().enumerate() {
        let rel = project.rel(path);
        if !is_php_source(path)
            || !scope.contains(&rel)
            || is_test_path(&rel)
            || framework_folder(&rel)
        {
            continue;
        }
        for container in &graph.containers {
            let concrete = container.kind == "class" && container.is_abstract != Some(true);
            let parents: Vec<String> = [&container.extends, &container.implements]
                .into_iter()
                .flatten()
                .flatten()
                .map(|parent| parent.rsplit('\\').next().unwrap_or(parent).to_owned())
                .collect();
            if !concrete || parents.is_empty() || !all_local(container) {
                continue;
            }
            found.push(Orphan {
                file: index,
                class: plain_name(&container.name).to_owned(),
                rel: rel.clone(),
                line: container.line,
                parents,
                methods: graph
                    .methods
                    .iter()
                    .filter(|method| {
                        graph.owns(container, method.container.as_deref(), method.line)
                    })
                    .count(),
            });
        }
    }
    if found.is_empty() {
        return found;
    }
    let names: HashSet<String> = found
        .iter()
        .map(|orphan| orphan.class.to_ascii_lowercase())
        .collect();
    let refs = references(project, &names);
    found.retain(|orphan| {
        !refs
            .get(&orphan.class.to_ascii_lowercase())
            .is_some_and(|files| files.iter().any(|other| *other != orphan.file))
    });
    // biztos hívó az osztályon kívülről: az osztály él (a `Via` él az interfészen át nem bizonyít példányt)
    let graph = project.graph;
    let index: HashMap<&str, usize> = project
        .facts
        .iter()
        .enumerate()
        .map(|(at, (path, _))| (*path, at))
        .collect();
    let mut called: HashSet<(usize, String)> = HashSet::new();
    for id in graph.ids() {
        let info = graph.node(id);
        let (Some(container), Some(&file)) =
            (info.container.as_deref(), index.get(graph.file(info.file)))
        else {
            continue;
        };
        let class = plain_name(container);
        if !found
            .iter()
            .any(|orphan| orphan.file == file && orphan.class == class)
        {
            continue;
        }
        let outside = graph.callers(id).any(|(from, edge)| {
            let caller = graph.node(from);
            edge.certainty == Certainty::Certain
                && !(caller.file == info.file && caller.container.as_deref() == Some(container))
        });
        if outside {
            called.insert((file, class.to_owned()));
        }
    }
    found.retain(|orphan| !called.contains(&(orphan.file, orphan.class.clone())));
    found
}
