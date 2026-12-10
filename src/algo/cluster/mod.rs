//! `show <mappa> --format clusters`: a funkció-szeletek — a fájlok közösségei a hívásgráfból (Louvain), hogy egy
//! hívás megmondja, mely fájlok alkotnak egy funkciót (rendelés-lemondás, visszatérítés).
//!
//! 1. `files`: a hatókör fájl-szintű, súlyozott, irányítatlan gráfja (hívás, bekötés, HTTP-kérés, Inertia-render);
//! 2. `louvain`: a közösségek, egész aritmetikával és rögzített (út szerinti) csomópont-sorrenddel — determinisztikus;
//! 3. `naming`: a klaszter neve a tagfájlok leggyakoribb érdemi szavából.
//!
//! Kimenet klaszterenként (a legnagyobb elöl, legfeljebb 12, `--full`: mind; fájlokból a 4 legközpontibb, `--full`:
//! mind):
//! `feature: refund (9 files) · cohesion 0.81` / a fájlok mappánként csoportosítva / `links → order (2 calls)`.
//! A kohézió a klaszter élsúlyának belső aránya (belső / (belső + kifelé menő)).

mod files;
mod louvain;
mod naming;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;

use super::project::{Project, Scope};
use crate::i18n::Lang;
use files::FileNet;

/// A kiírt klaszterek száma (`--full` nélkül).
const MAX_CLUSTERS: usize = 12;
/// Klaszterenként a kiírt fájlok száma (`--full` nélkül).
const MAX_FILES: usize = 4;
/// Klaszterenként a kiírt kapcsolatok száma (`--full` nélkül).
const MAX_LINKS: usize = 3;

/// Egy klaszter: a fájljai a központiság sorrendjében (belső súly, majd út), a belső és a kifelé menő súly.
#[derive(Debug)]
struct Cluster {
    files: Vec<usize>,
    inner: u64,
    outer: u64,
}

impl Cluster {
    fn cohesion(&self) -> f64 {
        let all = self.inner + self.outer;
        if all == 0 {
            0.0
        } else {
            self.inner as f64 / all as f64
        }
    }
}

/// A felosztás: a (legalább kétfájlos) klaszterek a megjelenítés sorrendjében, és a klaszter nélküli fájlok száma.
struct Partition {
    clusters: Vec<Cluster>,
    /// `(klaszter a, klaszter b)`, `a != b` → a köztük lévő hívások száma (mindkét irányban felvéve).
    between: BTreeMap<(usize, usize), u32>,
    alone: usize,
}

/// A fájlok felosztása a Louvain-címkékből.
fn partition(net: &FileNet, labels: &[usize]) -> Partition {
    let count = labels.iter().copied().max().map_or(0, |max| max + 1);
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (file, &label) in labels.iter().enumerate() {
        members[label].push(file);
    }
    // fájlonként a klaszteren belüli súly (a központiság), klaszterenként a belső / kifelé menő súly
    let mut strength = vec![0u64; net.paths.len()];
    let mut inner = vec![0u64; count];
    let mut outer = vec![0u64; count];
    let mut calls: BTreeMap<(usize, usize), u32> = BTreeMap::new();
    for (&(a, b), link) in &net.links {
        let (la, lb) = (labels[a], labels[b]);
        if la == lb {
            strength[a] += link.weight;
            strength[b] += link.weight;
            inner[la] += link.weight;
        } else {
            outer[la] += link.weight;
            outer[lb] += link.weight;
            *calls.entry((la, lb)).or_default() += link.calls;
            *calls.entry((lb, la)).or_default() += link.calls;
        }
    }
    let mut alone = 0;
    let mut kept: Vec<(usize, Cluster)> = Vec::new();
    for (label, mut files) in members.into_iter().enumerate() {
        if files.len() < 2 {
            alone += files.len();
            continue;
        }
        files.sort_by(|&a, &b| {
            strength[b]
                .cmp(&strength[a])
                .then(net.paths[a].cmp(&net.paths[b]))
        });
        kept.push((
            label,
            Cluster {
                files,
                inner: inner[label],
                outer: outer[label],
            },
        ));
    }
    kept.sort_by(|(_, a), (_, b)| {
        b.files
            .len()
            .cmp(&a.files.len())
            .then(b.inner.cmp(&a.inner))
            .then(net.paths[a.files[0]].cmp(&net.paths[b.files[0]]))
    });
    // a Louvain-címke → a megjelenítési sorszám
    let mut index = vec![usize::MAX; count];
    for (at, (label, _)) in kept.iter().enumerate() {
        index[*label] = at;
    }
    let between = calls
        .into_iter()
        .filter_map(|((a, b), n)| {
            let (a, b) = (index[a], index[b]);
            (a != usize::MAX && b != usize::MAX).then_some(((a, b), n))
        })
        .collect();
    Partition {
        clusters: kept.into_iter().map(|(_, cluster)| cluster).collect(),
        between,
        alone,
    }
}

/// A fájlok mappánként csoportosítva, az első előfordulás sorrendjében:
/// `app/Refunds/{RefundService.php, RefundRepository.php} · app/Http/Controllers/RefundController.php`.
fn grouped(paths: &[&str]) -> String {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for path in paths {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        match groups.iter_mut().find(|(known, _)| *known == dir) {
            Some((_, names)) => names.push(name),
            None => groups.push((dir, vec![name])),
        }
    }
    groups
        .into_iter()
        .map(|(dir, names)| match (dir, names.as_slice()) {
            ("", _) => names.join(" · "),
            (_, [one]) => format!("{dir}/{one}"),
            _ => format!("{dir}/{{{}}}", names.join(", ")),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A szöveges jelentés a kész fájl-gráfból.
fn render(net: &FileNet, lang: Lang, full: bool) -> String {
    let labels = louvain::communities(&net.adjacency());
    let part = partition(net, &labels);
    if part.clusters.is_empty() {
        return crate::tfl!(
            lang,
            "clusters: no files in scope call each other\n",
            "klaszterek: a hatókör fájljai nem hívják egymást\n"
        );
    }
    let ranked: Vec<Vec<&str>> = part
        .clusters
        .iter()
        .map(|cluster| {
            cluster
                .files
                .iter()
                .map(|&file| net.paths[file].as_str())
                .collect()
        })
        .collect();
    let names = naming::unique_names(&ranked);
    let shown = if full {
        part.clusters.len()
    } else {
        MAX_CLUSTERS.min(part.clusters.len())
    };
    let mut lines: Vec<String> = Vec::new();
    for (at, cluster) in part.clusters.iter().enumerate().take(shown) {
        let size = cluster.files.len();
        let cohesion = cluster.cohesion();
        lines.push(crate::tfl!(
            lang,
            "feature: {} ({size} files) · cohesion {cohesion:.2}",
            "funkció: {} ({size} fájl) · kohézió {cohesion:.2}",
            names[at]
        ));
        let limit = if full { size } else { MAX_FILES.min(size) };
        let rest = if limit < size {
            format!(" · +{}", size - limit)
        } else {
            String::new()
        };
        lines.push(format!("  {}{rest}", grouped(&ranked[at][..limit])));
        let mut links: Vec<(usize, u32)> = part
            .between
            .iter()
            .filter(|((from, _), _)| *from == at)
            .map(|((_, to), n)| (*to, *n))
            .collect();
        links.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        if !full {
            links.truncate(MAX_LINKS);
        }
        let shown_links: Vec<String> = links
            .iter()
            .enumerate()
            .map(|(nth, &(to, n))| match (nth, n) {
                (0, 1) => crate::tfl!(lang, "{} (1 call)", "{} (1 hívás)", names[to]),
                (0, _) => crate::tfl!(lang, "{} ({n} calls)", "{} ({n} hívás)", names[to]),
                _ => format!("{} ({n})", names[to]),
            })
            .collect();
        if !shown_links.is_empty() {
            lines.push(crate::tfl!(
                lang,
                "  links → {}",
                "  kapcsolat → {}",
                shown_links.join(", ")
            ));
        }
    }
    let more = part.clusters.len() - shown;
    if more > 0 {
        lines.push(crate::tfl!(
            lang,
            "+{more} more clusters (--full)",
            "+{more} további klaszter (--full)"
        ));
    }
    match part.alone {
        0 => {}
        1 => lines.push(crate::tfl!(
            lang,
            "unclustered: 1 file (no calls to other files in scope)",
            "klaszter nélkül: 1 fájl (nem hív más hatókörbeli fájlt)"
        )),
        alone => lines.push(crate::tfl!(
            lang,
            "unclustered: {alone} files (no calls to other files in scope)",
            "klaszter nélkül: {alone} fájl (nem hív más hatókörbeli fájlt)"
        )),
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// A jelentés a megnyitott projektről (a tárolt gráfnál a gráf élettartamára megjegyezve).
pub(crate) fn report(project: &Project<'_>, scope: &Scope, lang: Lang, full: bool) -> String {
    let compute = || {
        let _timing = crate::timing::span("clusters");
        render(&FileNet::build(project, scope), lang, full)
    };
    match project.cache() {
        Some(cache) => cache.report(
            &format!(
                "clusters\u{0}{:?}\u{0}{scope:?}\u{0}{lang:?}\u{0}{full}",
                project.root()
            ),
            compute,
        ),
        None => compute(),
    }
}

/// A belépő: a projekt megnyitása és a jelentés; `None`, ha a projekt nem olvasható.
pub(crate) fn run(root: &Path, scope: &Scope, lang: Lang, full: bool) -> Option<String> {
    super::project::open(root, &|project| report(project, scope, lang, full))
}
