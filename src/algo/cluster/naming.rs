//! A klaszter neve: a tagfájlok nevének (és közvetlen mappájának) leggyakoribb érdemi szava, egyes számban,
//! kisbetűvel (`RefundController`, `RefundService`, `Pages/Refunds/Create.vue` → `refund`). A szerep-szavak
//! (`controller`, `service`, `index` …) nem nevek. Pontozás: a fájlnévben 2, csak a mappanévben 1 pont fájlonként;
//! döntetlennél a központibb fájlban előbb álló szó, végül az ábécé nyer.

use std::collections::BTreeMap;

/// Szerep- és keret-szavak: nem neveznek meg funkciót.
const STOP: [&str; 81] = [
    "abstract",
    "action",
    "api",
    "app",
    "base",
    "blade",
    "cast",
    "channel",
    "client",
    "command",
    "common",
    "component",
    "composable",
    "concern",
    "config",
    "console",
    "contract",
    "controller",
    "core",
    "create",
    "data",
    "database",
    "default",
    "destroy",
    "dto",
    "edit",
    "entity",
    "enum",
    "event",
    "exception",
    "factory",
    "facade",
    "form",
    "get",
    "handler",
    "helper",
    "http",
    "impl",
    "index",
    "interface",
    "job",
    "layout",
    "lib",
    "list",
    "listener",
    "mail",
    "main",
    "manager",
    "middleware",
    "migration",
    "model",
    "module",
    "new",
    "notification",
    "observer",
    "page",
    "partial",
    "policy",
    "provider",
    "repository",
    "request",
    "resource",
    "route",
    "rule",
    "seeder",
    "service",
    "set",
    "shared",
    "show",
    "src",
    "store",
    "support",
    "table",
    "test",
    "trait",
    "type",
    "update",
    "use",
    "util",
    "view",
    "twig",
];

/// Naiv egyes szám: `repositories` → `repository`, `orders` → `order`; az `-ss`, `-us`, `-is` végű szó marad.
fn singular(word: &str) -> String {
    if let Some(stem) = word.strip_suffix("ies")
        && stem.len() >= 2
    {
        return format!("{stem}y");
    }
    if word.len() > 3
        && word.ends_with('s')
        && !(word.ends_with("ss") || word.ends_with("us") || word.ends_with("is"))
    {
        return word[..word.len() - 1].to_owned();
    }
    word.to_owned()
}

/// Egy név szavai: CamelCase-, `_`, `-`, `.`, számjegy-határon vágva, kisbetűvel, egyes számban; a rövid (< 3) és a
/// szerep-szavak nélkül.
pub(super) fn words(name: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for ch in name.chars() {
        if !ch.is_alphabetic() {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if ch.is_uppercase() && previous_lower && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
        }
        previous_lower = ch.is_lowercase();
        current.extend(ch.to_lowercase());
    }
    if !current.is_empty() {
        parts.push(current);
    }
    let mut out: Vec<String> = Vec::new();
    for part in parts {
        let word = singular(&part);
        if word.chars().count() >= 3 && !STOP.contains(&word.as_str()) && !out.contains(&word) {
            out.push(word);
        }
    }
    out
}

/// A fájlnév kiterjesztés nélkül és a közvetlen mappa neve.
fn stem_and_dir(path: &str) -> (&str, &str) {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or(path);
    let dir = parts.next().unwrap_or("");
    let stem = file.split('.').next().unwrap_or(file);
    (stem, dir)
}

/// A jelölt nevek a legjobbtól kezdve (a fájlok a központiság sorrendjében).
pub(super) fn candidates(paths: &[&str]) -> Vec<String> {
    // szó → (pont, első előfordulás helye a sorrendben)
    let mut score: BTreeMap<String, (u32, usize)> = BTreeMap::new();
    let mut order = 0usize;
    for path in paths {
        let (stem, dir) = stem_and_dir(path);
        let from_stem = words(stem);
        for word in &from_stem {
            let entry = score.entry(word.clone()).or_insert((0, order));
            entry.0 += 2;
            order += 1;
        }
        for word in words(dir) {
            if from_stem.contains(&word) {
                continue;
            }
            let entry = score.entry(word).or_insert((0, order));
            entry.0 += 1;
            order += 1;
        }
    }
    let mut ranked: Vec<(String, (u32, usize))> = score.into_iter().collect();
    ranked.sort_by(|a, b| {
        b.1.0
            .cmp(&a.1.0)
            .then(a.1.1.cmp(&b.1.1))
            .then(a.0.cmp(&b.0))
    });
    ranked.into_iter().map(|(word, _)| word).collect()
}

/// A klaszterek egyedi neve (a megjelenítés sorrendjében): a legjobb jelölt; ha az már foglalt, `jelölt/Fájlnév` a
/// legközpontibb fájllal (`order/OrderController`), végül sorszámmal (`order-2`).
pub(super) fn unique_names(clusters: &[Vec<&str>]) -> Vec<String> {
    let mut taken: Vec<String> = Vec::new();
    for paths in clusters {
        let stem = paths
            .first()
            .map(|path| stem_and_dir(path).0)
            .unwrap_or_default();
        let base = candidates(paths)
            .into_iter()
            .next()
            .unwrap_or_else(|| stem.to_lowercase());
        let base = if base.is_empty() {
            "cluster".to_owned()
        } else {
            base
        };
        let options = [base.clone(), format!("{base}/{stem}")];
        let name = options
            .into_iter()
            .find(|name| !taken.contains(name))
            .unwrap_or_else(|| {
                (2..)
                    .map(|n| format!("{base}-{n}"))
                    .find(|name| !taken.contains(name))
                    .unwrap_or_default()
            });
        taken.push(name);
    }
    taken
}
