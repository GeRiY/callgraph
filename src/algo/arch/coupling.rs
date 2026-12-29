//! `--format arch` coupling szakasza: a névterek (PHP, 3 szegmens) / mappák (más nyelv, 2 szint) közti biztos
//! hívások száma, a saját magukra mutatók nélkül. Alapból a `MIN_WEIGHT` hívástól a `TOP` legnagyobb, `--full`-lal
//! minden legalább 2 hívásos pár.

use std::collections::HashMap;

use super::{Ctx, real};
use crate::algo::graph::Certainty;
use crate::model::FileGraph;

const TOP: usize = 8;
const MIN_WEIGHT: usize = 5;
const FULL_MIN_WEIGHT: usize = 2;

/// Egy fájl kulcsa: PHP névtérnél az első 3 szegmens, különben az első 2 mappa (gyökér-fájl: `.`).
fn key(rel: &str, namespace: Option<&str>) -> String {
    if rel.to_ascii_lowercase().ends_with(".php")
        && let Some(ns) = namespace.filter(|ns| !ns.is_empty())
    {
        return ns.split('\\').take(3).collect::<Vec<_>>().join("\\");
    }
    let mut parts: Vec<&str> = rel.split(['/', '\\']).collect();
    parts.pop();
    if parts.is_empty() {
        return ".".to_owned();
    }
    parts.truncate(2);
    parts.join("/")
}

pub(super) fn section(ctx: &Ctx<'_>) -> Vec<String> {
    let graph = ctx.graph();
    let by_path: HashMap<&str, &FileGraph> = ctx.project.facts.iter().copied().collect();
    let keys: Vec<String> = ctx
        .project
        .rels
        .iter()
        .enumerate()
        .map(|(at, rel)| {
            let namespace = by_path
                .get(graph.file(at as u32))
                .and_then(|file| file.namespace.as_deref());
            key(rel, namespace)
        })
        .collect();
    let mut pairs: HashMap<(&str, &str), usize> = HashMap::new();
    for id in graph.ids() {
        if !real(graph, id) || !ctx.in_scope(id) {
            continue;
        }
        let Some(from) = keys.get(graph.node(id).file as usize) else {
            continue;
        };
        for edge in graph.callees(id) {
            if edge.certainty != Certainty::Certain || !real(graph, edge.to) {
                continue;
            }
            let to = keys.get(graph.node(edge.to).file as usize);
            if let Some(to) = to.filter(|to| *to != from) {
                *pairs.entry((from.as_str(), to.as_str())).or_default() += 1;
            }
        }
    }
    let min = if ctx.full {
        FULL_MIN_WEIGHT
    } else {
        MIN_WEIGHT
    };
    let mut found: Vec<((&str, &str), usize)> = pairs
        .into_iter()
        .filter(|(_, count)| *count >= min)
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let lang = ctx.lang;
    let header = if ctx.full {
        crate::tfl!(lang, "coupling (≥{min} calls):", "csatolás (≥{min} hívás):")
    } else {
        crate::tfl!(
            lang,
            "coupling (top {TOP}, ≥{min} calls):",
            "csatolás (top {TOP}, ≥{min} hívás):"
        )
    };
    let shown = if ctx.full { found.len() } else { TOP };
    std::iter::once(header)
        .chain(
            found
                .into_iter()
                .take(shown)
                .map(|((from, to), count)| format!("  {from} → {to}  {count}")),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::algo::fixtures::{borrowed, class};
    use crate::algo::graph::CallGraph;
    use crate::algo::project::{Project, Scope};
    use crate::i18n::Lang;
    use crate::profile::Classifier;

    /// Egy metódus: a neve, a sora és a hívásai (cél, sor).
    type Def<'a> = (&'a str, u32, &'a [(&'a str, u32)]);

    /// Az `App\Services\A` `calls` darab metódusa hívja az `App\Models\B::y`-t.
    fn files(calls: usize) -> Vec<(String, FileGraph)> {
        let names: Vec<String> = (0..calls).map(|at| format!("m{at}")).collect();
        let target: &[(&str, u32)] = &[("App\\Models\\B::y", 4)];
        let defs: Vec<Def<'_>> = names
            .iter()
            .enumerate()
            .map(|(at, name)| (name.as_str(), 3 + 4 * at as u32, target))
            .collect();
        let mut a = class("/p/app/Services/A.php", "A", &defs);
        a.1.namespace = Some("App\\Services".to_owned());
        let mut b = class("/p/app/Models/B.php", "B", &[("y", 3, &[])]);
        b.1.namespace = Some("App\\Models".to_owned());
        vec![a, b]
    }

    fn output(files: &[(String, FileGraph)], full: bool) -> String {
        let graph = CallGraph::build(borrowed(files));
        let facts = borrowed(files);
        let project = Project::new(&graph, &facts, Path::new("/p"));
        super::super::report(
            &project,
            &Scope::all(),
            &Classifier::default(),
            Lang::En,
            full,
        )
    }

    #[test]
    fn a_pair_appears_from_five_calls_or_from_two_with_full() {
        let out = output(&files(5), false);
        assert!(out.contains("coupling (top 8, ≥5 calls):"), "{out}");
        assert!(out.contains("  App\\Services → App\\Models  5"), "{out}");
        let few = files(2);
        assert!(!output(&few, false).contains("coupling"));
        assert!(output(&few, true).contains("  App\\Services → App\\Models  2"));
    }

    #[test]
    fn keys_cut_namespaces_to_three_and_folders_to_two() {
        assert_eq!(
            key("a/b/X.php", Some("App\\Http\\Controllers\\Api")),
            "App\\Http\\Controllers"
        );
        assert_eq!(key("resources/js/pages/a.ts", None), "resources/js");
        assert_eq!(key("routes/web.php", None), "routes");
        assert_eq!(key("index.php", None), ".");
    }
}
