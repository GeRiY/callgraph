//! A `uses` kimenet: fejsor (fajtánkénti darabszámok), majd fajtánként a sorok `fájl:sor környezet [?]`, korlátosan.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::{Item, Kind};

/// Fajtánként legfeljebb ennyi hely íródik ki (a többi `+N in M files`).
const MAX_SITES: usize = 4;
/// A `write` legfeljebb ennyi fájlból (és ennyi helyet) ír ki.
const MAX_WRITE_FILES: usize = 6;
const MAX_WRITE_SITES: usize = 12;

/// Hány elem íródik ki a fajta (fájl, sor szerint rendezett) csoportjából.
fn shown(kind: Kind, group: &[&Item], full: bool) -> usize {
    if full {
        return group.len();
    }
    if kind != Kind::Write {
        return group.len().min(MAX_SITES);
    }
    let mut files: Vec<&str> = Vec::new();
    let mut count = 0;
    for item in group {
        if count == MAX_WRITE_SITES {
            break;
        }
        if !files.contains(&item.file.as_str()) {
            if files.len() == MAX_WRITE_FILES {
                break;
            }
            files.push(&item.file);
        }
        count += 1;
    }
    count
}

/// A kimenet; üres találatra egy sor.
pub(super) fn render(input: &str, items: &[Item], full: bool) -> String {
    let lang = crate::i18n::lang();
    if items.is_empty() {
        return crate::tfl!(
            lang,
            "{input}: no touchpoint found\n",
            "{input}: nincs érintési pont\n"
        );
    }
    let groups: Vec<(Kind, Vec<&Item>)> = Kind::ALL
        .iter()
        .map(|kind| (*kind, items.iter().filter(|i| i.kind == *kind).collect()))
        .filter(|(_, group): &(Kind, Vec<&Item>)| !group.is_empty())
        .collect();
    let mut out = crate::tfl!(lang, "uses {input}", "használat {input}");
    for (kind, group) in &groups {
        let _ = write!(out, " · {} {}", kind.name(), group.len());
    }
    out.push('\n');
    for (kind, group) in &groups {
        if kind.grouped() {
            grouped(&mut out, *kind, group, full, lang);
            continue;
        }
        let count = shown(*kind, group, full);
        for item in &group[..count] {
            let _ = write!(out, "{:<6}{}:{}", kind.name(), item.file, item.line);
            if !item.text.is_empty() {
                let _ = write!(out, " {}", item.text);
            }
            if item.unsure {
                out.push_str(" ?");
            }
            out.push('\n');
        }
        overflow(&mut out, &group[count..], lang);
    }
    out
}

/// A `+N in M files` sor a kimaradt helyekről (nincs, ha nem maradt).
fn overflow(out: &mut String, rest: &[&Item], lang: crate::i18n::Lang) {
    if rest.is_empty() {
        return;
    }
    let files = rest
        .iter()
        .map(|i| i.file.as_str())
        .collect::<HashSet<_>>()
        .len();
    let more = rest.len();
    let line = if files == 1 {
        crate::tfl!(lang, "+{more} in 1 file", "+{more} még, 1 fájlban")
    } else {
        crate::tfl!(
            lang,
            "+{more} in {files} files",
            "+{more} még, {files} fájlban"
        )
    };
    let _ = writeln!(out, "{:<6}{line}", "");
}

/// A `field`-féle fajták (`col`, `model`, `rule` …): fájlonként egy sor (`fájl:sor címke · :sor címke`), legfeljebb
/// `MAX_SITES` fájl, fájlonként legfeljebb `MAX_SITES` hely (`+N`); a kimaradt fájlok a `+N in M files` sorban.
fn grouped(out: &mut String, kind: Kind, group: &[&Item], full: bool, lang: crate::i18n::Lang) {
    let mut files: Vec<(&str, Vec<&Item>)> = Vec::new();
    for &item in group {
        match files.last_mut() {
            Some((file, sites)) if *file == item.file => sites.push(item),
            _ => files.push((item.file.as_str(), vec![item])),
        }
    }
    let shown_files = if full {
        files.len()
    } else {
        files.len().min(MAX_SITES)
    };
    for (file, sites) in &files[..shown_files] {
        let cap = if full { sites.len() } else { MAX_SITES };
        for (i, item) in sites.iter().take(cap).enumerate() {
            if i == 0 {
                let _ = write!(out, "{:<6}{file}:{}", kind.name(), item.line);
            } else {
                let _ = write!(out, " · :{}", item.line);
            }
            if !item.text.is_empty() {
                let _ = write!(out, " {}", item.text);
            }
            if item.unsure {
                out.push('?');
            }
        }
        if sites.len() > cap {
            let _ = write!(out, " +{}", sites.len() - cap);
        }
        out.push('\n');
    }
    let rest: Vec<&Item> = files[shown_files..]
        .iter()
        .flat_map(|(_, sites)| sites.iter().copied())
        .collect();
    overflow(out, &rest, lang);
}
