//! `--uses <config.kulcs>` (`workflow.actions`): mit hajt egy konfig-kulcs — egy hívásban.
//!
//! `def`: a kulcs a `config/<név>.php`-ban; `cfg`: az alatta lévő kulcsok az értékükkel — osztály-értéknél
//! (`X::class`, `'X@metódus'`) az, ami mögötte fut (`cancel → OrderService::cancel app/Services/OrderService.php:48`;
//! metódus híján a `handle` / `__invoke`); `read`: a `config('…')` olvasók (a szülő-tömb vagy egy másik gyerek
//! előtagjának olvasása ` ?`); `call`: az olvasó metódus dinamikus hívásai (`app($class)->{$method}()`), ha a kulcs
//! alatt osztály-érték áll — az érték ott fut le (` ?`: a kapcsolat nem bizonyított).
//!
//! A kulcs akkor konfig-kulcs, ha pontozott, és az első szegmense egy `config/<név>.php` fájl; ha a fájl megvan, de
//! a kulcs nincs benne, a hívó (`super::run`) előbb az `Osztály.x` módot próbálja, és csak utána adja az itteni
//! „nincs ilyen kulcs” sort a létező kulcsokkal.

use std::collections::HashSet;
use std::path::Path;

use super::class::{Classes, Lines, PhpFile, with_project};
use super::config::{self, ConfigFile, Value};
use super::text::snippet;
use super::{Item, Kind};

/// A „nincs ilyen kulcs” sorban felsorolt létező kulcsok száma.
const MAX_HINT_KEYS: usize = 8;

/// A konfig-mód eredménye.
pub(super) enum Outcome {
    /// Nem konfig-kulcs (nem pontozott alak, vagy nincs `config/<név>.php`).
    No,
    Found(Vec<Item>),
    /// A fájl megvan, a kulcs nincs: a kiírandó sor.
    Unknown(String),
}

/// Konfig-olvasó hívás-e: `config(...)`, `Config::get(...)`, `$this->config->get(...)`.
fn config_call(call: &crate::model::Call) -> bool {
    call.target == "config"
        || call.target.starts_with("Config::")
        || call
            .on
            .as_deref()
            .is_some_and(|on| on.to_ascii_lowercase().contains("config"))
}

/// A `key` kulcs és a `value` string-literál viszonya egy konfig-olvasó hívásban: `Some(false)` = a kulcsot vagy egy
/// gyerekét olvassa (a `'kulcs.' . $x` is: a kulcs alatt olvas), `Some(true)` = lehet, hogy ezt (a szülő tömb, vagy a
/// kulcs egy előtagja + változó), `None` = más kulcs.
fn reads(key: &str, value: &str) -> Option<bool> {
    let below = format!("{key}.");
    if value == key || value.starts_with(&below) {
        return Some(false);
    }
    if value.ends_with('.') && below.starts_with(value) {
        return Some(true);
    }
    below.starts_with(&format!("{value}.")).then_some(true)
}

fn collect(
    root: &Path,
    files: &[PhpFile<'_>],
    file: &ConfigFile,
    path: &[String],
    key: &str,
) -> Vec<Item> {
    let classes = Classes::build(files);
    let mut items: Vec<Item> = Vec::new();
    let mut targets = false;
    for entry in file.under(path) {
        let exact = entry.path.len() == path.len();
        let (value, unsure) = match (&entry.value, entry.target()) {
            (_, Some((class, method))) => {
                targets = true;
                match classes.runs(class, method) {
                    Some((runs, unsure)) => (format!(" → {runs}"), unsure),
                    // az osztály nincs a projektben: az érték, ahogy a konfig írja
                    None => match method {
                        Some(method) => (format!(" → {class}@{method}"), true),
                        None => (format!(" → {class}"), true),
                    },
                }
            }
            (Value::Text(text), _) => (format!(" = '{}'", snippet(text)), false),
            // a beágyazott tömb az elemeivel szerepel
            (Value::Array, _) if !exact => continue,
            _ => (String::new(), false),
        };
        let name = if exact {
            entry.path.last().cloned().unwrap_or_default()
        } else {
            entry.path[path.len()..].join(".")
        };
        items.push(Item {
            kind: if exact { Kind::Def } else { Kind::Cfg },
            file: file.file.clone(),
            line: entry.line,
            text: format!("{name}{value}"),
            unsure,
        });
    }

    let mut lines = Lines::default();
    for (rel, graph) in files {
        let config_lines: HashSet<u32> = graph
            .calls
            .iter()
            .filter(|call| config_call(call))
            .map(|call| call.line)
            .collect();
        if config_lines.is_empty() {
            continue;
        }
        for lit in &graph.strings {
            if !config_lines.contains(&lit.line) {
                continue;
            }
            let Some(unsure) = reads(key, lit.value.trim()) else {
                continue;
            };
            items.push(Item {
                kind: Kind::Read,
                file: rel.clone(),
                line: lit.line,
                text: lines.snippet(root, rel, lit.line),
                unsure,
            });
            // az olvasó metódus dinamikus hívásai: ott fut le a kulcs alatti osztály-érték
            if !targets || lit.caller.is_none() {
                continue;
            }
            for call in &graph.calls {
                if call.is_dynamic()
                    && call.container == lit.container
                    && call.caller == lit.caller
                    && call.line >= lit.line
                {
                    items.push(Item {
                        kind: Kind::Call,
                        file: rel.clone(),
                        line: call.line,
                        text: lines.snippet(root, rel, call.line),
                        unsure: true,
                    });
                }
            }
        }
    }
    items
}

/// A „nincs ilyen kulcs” sor: a leghosszabb létező előtag közvetlen gyerekeivel.
fn unknown(file: &ConfigFile, path: &[String], key: &str) -> String {
    let mut known = path.len() - 1;
    while known > 0 && file.under(&path[..known]).next().is_none() {
        known -= 1;
    }
    let children: Vec<&str> = file
        .under(&path[..known])
        .filter(|entry| entry.path.len() == known + 1)
        .filter_map(|entry| entry.path.last().map(String::as_str))
        .collect();
    let mut list = children
        .iter()
        .take(MAX_HINT_KEYS)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if children.len() > MAX_HINT_KEYS {
        list.push_str(&format!(", +{}", children.len() - MAX_HINT_KEYS));
    }
    let mut parent = file.name.clone();
    for part in &path[..known] {
        parent.push('.');
        parent.push_str(part);
    }
    let place = &file.file;
    let lang = crate::i18n::lang();
    if children.is_empty() {
        return crate::tfl!(
            lang,
            "{key}: no such key in {place} (no literal keys under {parent})\n",
            "{key}: nincs ilyen kulcs itt: {place} (nincs literál kulcs ez alatt: {parent})\n"
        );
    }
    crate::tfl!(
        lang,
        "{key}: no such key in {place} · keys under {parent}: {list}\n",
        "{key}: nincs ilyen kulcs itt: {place} · kulcsok ez alatt: {parent}: {list}\n"
    )
}

/// A `--uses <config.kulcs>` találatai.
pub(super) fn run(root: &Path, input: &str) -> Outcome {
    let key = input.trim();
    // a dokumentált `config.app.name` / `config:app.name` alak is: a `config.` előtag nélkül keres
    let stripped = key
        .strip_prefix("config.")
        .or_else(|| key.strip_prefix("config:"))
        .filter(|rest| !rest.is_empty());
    let first = run_key(root, key);
    match (first, stripped) {
        (Outcome::No, Some(rest)) => run_key(root, rest),
        (first, _) => first,
    }
}

fn run_key(root: &Path, key: &str) -> Outcome {
    let Some((name, path)) = config::split_key(key) else {
        return Outcome::No;
    };
    let Some(file) = ConfigFile::load(root, name) else {
        return Outcome::No;
    };
    if file.under(&path).next().is_none() {
        return Outcome::Unknown(unknown(&file, &path, key));
    }
    // ha a projekt nem olvasható: a konfig-fájl magában (olvasók és feloldás nélkül)
    let items = with_project(root, |files| collect(root, files, &file, &path, key))
        .unwrap_or_else(|| collect(root, &[], &file, &path, key));
    Outcome::Found(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_certain_at_or_below_the_key_and_unsure_above_it() {
        // a kulcs maga, egy gyereke, és a `'kulcs.' . $x` előtag-olvasás: a kulcs alatt olvas
        assert_eq!(reads("workflow.actions", "workflow.actions"), Some(false));
        assert_eq!(
            reads("workflow.actions", "workflow.actions.cancel"),
            Some(false)
        );
        assert_eq!(reads("workflow.actions", "workflow.actions."), Some(false));
        // egy gyerek-kulcsnál az előtag + változó lehet, hogy ezt olvassa
        assert_eq!(
            reads("workflow.actions.cancel", "workflow.actions."),
            Some(true)
        );
        // a szülő tömb olvasása
        assert_eq!(reads("workflow.actions", "workflow"), Some(true));
        assert_eq!(reads("workflow.actions", "workflow."), Some(true));
        // más kulcs, hasonló kezdet
        assert_eq!(reads("workflow.actions", "workflow.actionsx"), None);
        assert_eq!(reads("workflow.actions", "workflow.other"), None);
        assert_eq!(reads("workflow.actions", "work"), None);
    }

    #[test]
    fn the_unknown_key_line_lists_the_siblings() {
        let file = ConfigFile::parse(
            "payment",
            "config/payment.php",
            "<?php\nreturn [\n 'default' => 'card',\n 'drivers' => [\n  'card' => 'x',\n  'bank' => 'y',\n ],\n];\n",
        );
        let path =
            |parts: &[&str]| -> Vec<String> { parts.iter().map(|p| (*p).to_owned()).collect() };
        let line = unknown(
            &file,
            &path(&["drivers", "crypto"]),
            "payment.drivers.crypto",
        );
        assert!(line.starts_with("payment.drivers.crypto: "), "{line}");
        assert!(line.contains("config/payment.php"), "{line}");
        assert!(line.contains("payment.drivers: card, bank"), "{line}");
        let top = unknown(&file, &path(&["nope"]), "payment.nope");
        assert!(top.contains("payment: default, drivers"), "{top}");
    }
}
