//! A `uses` kimenet: fejsor (fajtánkénti darabszámok), majd fajtánként a sorok `fájl:sor környezet [?]`, korlátosan.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::{Item, Kind};

/// Fajtánként legfeljebb ennyi hely íródik ki (a többi `+N in M files`).
const MAX_SITES: usize = 4;
/// A `cfg` (a konfig-kulcs gyerekei) és az `impl` (megvalósítók) sorokból ennyi: ezek maguk a válasz.
const MAX_LISTED: usize = 12;
/// A `write` legfeljebb ennyi fájlból (és ennyi helyet) ír ki.
const MAX_WRITE_FILES: usize = 6;
const MAX_WRITE_SITES: usize = 12;

/// Twig-sablonok `tpl` / `import` sorai: az egyetlen kimaradó sor is kiíródik (a `+1` sor ugyanannyiba kerül), és a
/// korlátnál a hívás-sorok előzik meg az `import` / `from` / `use` / `macro` sorokat.
fn twig_shown(group: &[&Item]) -> Vec<bool> {
    let mut order: Vec<usize> = (0..group.len()).collect();
    if group.len() > MAX_SITES + 1 {
        order.sort_by_key(|&at| {
            ["{% import", "{% from", "{% use", "{% macro"]
                .iter()
                .any(|binding| group[at].text.starts_with(binding))
        });
        order.truncate(MAX_SITES);
    }
    let mut picked = vec![false; group.len()];
    for at in order {
        picked[at] = true;
    }
    picked
}

/// Mely elemek íródnak ki a fajta (fájl, sor szerint rendezett) csoportjából. A `MAX_SITES` hely előbb fájlonként
/// egyet kap (egy fájl sok helye ne szorítsa ki egy másik fájl egyetlen helyét), a maradék sorban töltődik fel.
fn shown(kind: Kind, group: &[&Item], full: bool) -> Vec<bool> {
    if full {
        return vec![true; group.len()];
    }
    if matches!(kind, Kind::Tpl | Kind::Import) && group.iter().all(|i| i.file.ends_with(".twig")) {
        return twig_shown(group);
    }
    let mut picked = vec![false; group.len()];
    if kind != Kind::Write {
        let mut left = if matches!(kind, Kind::Cfg | Kind::Impl) {
            MAX_LISTED
        } else {
            MAX_SITES
        };
        let mut last: Option<&str> = None;
        for (slot, item) in picked.iter_mut().zip(group) {
            if left == 0 {
                break;
            }
            if last != Some(item.file.as_str()) {
                *slot = true;
                left -= 1;
            }
            last = Some(item.file.as_str());
        }
        for slot in picked.iter_mut().filter(|slot| !**slot).take(left) {
            *slot = true;
        }
        return picked;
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
    for slot in picked.iter_mut().take(count) {
        *slot = true;
    }
    picked
}

/// A kimenet; üres találatra egy sor.
pub(super) fn render(input: &str, items: &[Item], full: bool, php: bool, tests: bool) -> String {
    let lang = crate::i18n::lang();
    // alapból a tesztfájlok érintései kimaradnak (egy számláló sor jelzi); `--full` / `--tests`: mind. Ha minden
    // érintés tesztfájlban van, azok maradnak (a kérdező nyilván ott keres)
    let (items, hidden): (Vec<Item>, Vec<Item>) = if tests
        || items
            .iter()
            .all(|item| crate::locate::rank::is_test_path(&item.file))
    {
        (items.to_vec(), Vec::new())
    } else {
        items
            .iter()
            .cloned()
            .partition(|item| !crate::locate::rank::is_test_path(&item.file))
    };
    let items = items.as_slice();
    if items.is_empty() {
        let kinds = "def, import, write, read, call, key, tpl";
        let langs = if php {
            "PHP, JS / TS / Vue, Python, Rust"
        } else {
            "JS / TS / Vue, Python, Rust"
        };
        return crate::tfl!(
            lang,
            "{input}: no touchpoint found (searched {kinds} in {langs})\n",
            "{input}: nincs érintési pont (keresve: {kinds}; {langs})\n"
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
        let picked = shown(*kind, group, full);
        let mut rest: Vec<&Item> = Vec::new();
        for (&item, keep) in group.iter().zip(&picked) {
            if !*keep {
                rest.push(item);
                continue;
            }
            // legalább egy szóköz a fajta után (`static` hat betű)
            let _ = write!(out, "{:<5} {}:{}", kind.name(), item.file, item.line);
            if !item.text.is_empty() {
                let _ = write!(out, " {}", item.text);
            }
            if item.unsure {
                out.push_str(" ?");
            }
            out.push('\n');
        }
        overflow(&mut out, &rest, lang);
    }
    if !hidden.is_empty() {
        let n = hidden.len();
        let files: std::collections::HashSet<&str> =
            hidden.iter().map(|item| item.file.as_str()).collect();
        let m = files.len();
        let (hits_word, files_word) = (
            if n == 1 { "hit" } else { "hits" },
            if m == 1 { "file" } else { "files" },
        );
        out.push_str(&crate::tfl!(
            lang,
            "(tests: {n} {hits_word} in {m} {files_word} — add --tests)\n",
            "(tesztek: {n} találat {m} fájlban — add --tests)\n"
        ));
    }
    // csupasz névnél a lezáró sor: a „nincs több régi hivatkozás” ellenőrzés megbízhatóan olvasható
    let bare = !input.is_empty()
        && input
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !input.starts_with(|c: char| c.is_ascii_digit());
    if bare {
        let unsure = items.iter().filter(|i| i.unsure).count();
        if unsure == 0 {
            out.push_str("0 other references\n");
        } else {
            let _ = writeln!(out, "{unsure} name-only (?) references");
        }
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
        crate::tfl!(
            lang,
            "+{more} in 1 file (--full / full: true lists all)",
            "+{more} még, 1 fájlban (--full / full: true: mind)"
        )
    } else {
        crate::tfl!(
            lang,
            "+{more} in {files} files (--full / full: true lists all)",
            "+{more} még, {files} fájlban (--full / full: true: mind)"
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
