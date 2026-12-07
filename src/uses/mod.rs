//! `callgraph show <út> --uses <X>` (MCP: `search` `kind: "uses"`): minden, ami egy névhez nyúl, PHP-ban, egy hívásban —
//! deklaráció (`def`), írás (`write`), olvasás (`read`), metódus-hívás (`call`), tömb-kulcs / string-kulcs (`key`),
//! osztály-konstans (`const`) és Blade-sablon (`tpl`). Fajtánként egy sor `fájl:sor` + rövid környezet, fájl szerint
//! rendezve; a fajtánkénti sorok száma korlátos (`--full` oldja).
//!
//! Bemenet: `x` (név: mező / metódus / kulcs / konstans), `Osztály.x` vagy `Osztály::x` (az osztály családjának tagja:
//! maga, ősei, leszármazottai, trait-jei, mint a `field`-nél), `'x'` (idézőjelben: csak string / tömb-kulcs).
//! A mező írás/olvasás-forrása a `field` AST-szkennere (`crate::field::access`); a többi (hívás, kulcs, konstans, sablon)
//! soronkénti szöveg-keresés a PHP-fájlokon. A nem biztos egyezés (a fogadó nem bizonyíthatóan az osztály) ` ?` jelet kap.

mod access;
mod js;
mod other;
mod py;
mod render;
mod text;

use std::path::{Path, PathBuf};

use crate::field::{Target, files_under, rel_path};

/// Egy érintés fajtája (a kimenet sorrendje is).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Kind {
    /// A `field` Laravel-blokkja: migrációs oszlop, modell, validációs szabály, Resource, factory / seeder, frontend.
    Col,
    Model,
    Rule,
    Res,
    Fact,
    Def,
    Write,
    Read,
    Call,
    Key,
    Const,
    Tpl,
    Fe,
}

impl Kind {
    pub(crate) const ALL: [Kind; 13] = [
        Kind::Col,
        Kind::Model,
        Kind::Rule,
        Kind::Res,
        Kind::Fact,
        Kind::Def,
        Kind::Write,
        Kind::Read,
        Kind::Call,
        Kind::Key,
        Kind::Const,
        Kind::Tpl,
        Kind::Fe,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Col => "col",
            Kind::Model => "model",
            Kind::Rule => "rule",
            Kind::Res => "res",
            Kind::Fact => "fact",
            Kind::Fe => "fe",
            Kind::Def => "def",
            Kind::Write => "write",
            Kind::Read => "read",
            Kind::Call => "call",
            Kind::Key => "key",
            Kind::Const => "const",
            Kind::Tpl => "tpl",
        }
    }

    /// A `field` Laravel-blokkjának fajtái: fájlonként egy sorba vonva íródnak ki.
    pub(crate) fn grouped(self) -> bool {
        matches!(
            self,
            Kind::Col | Kind::Model | Kind::Rule | Kind::Res | Kind::Fact | Kind::Fe
        )
    }

    fn from_field(name: &str) -> Option<Self> {
        Some(match name {
            "col" => Kind::Col,
            "model" => Kind::Model,
            "rule" => Kind::Rule,
            "res" => Kind::Res,
            "fact" => Kind::Fact,
            "fe" => Kind::Fe,
            _ => return None,
        })
    }
}

/// Egy érintési hely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub kind: Kind,
    pub file: String,
    pub line: u32,
    /// Rövid környezet (a sor szövege, vagy metódus-név + művelet).
    pub text: String,
    pub unsure: bool,
}

/// A kért név.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Query {
    /// `x`: bármely osztály mezője / metódusa / konstansa, kulcs.
    Bare(String),
    /// `Osztály.x` / `Osztály::x`.
    Member { class: String, name: String },
    /// `'x'`: csak string-literál / tömb-kulcs.
    Quoted(String),
}

impl Query {
    pub(crate) fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        let quoted = input.len() > 2
            && ((input.starts_with('\'') && input.ends_with('\''))
                || (input.starts_with('"') && input.ends_with('"')));
        if quoted {
            let inner = &input[1..input.len() - 1];
            return (!inner.contains(['\'', '"', '\n'])).then(|| Self::Quoted(inner.to_owned()));
        }
        if let Some(target) = Target::parse(input) {
            return Some(Self::Member {
                class: target.model().to_owned(),
                name: target.field().to_owned(),
            });
        }
        let bare = input.trim_start_matches('$');
        let ident = !bare.is_empty()
            && bare.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !bare.starts_with(|c: char| c.is_ascii_digit());
        ident.then(|| Self::Bare(bare.to_owned()))
    }

    /// A keresett név (osztály nélkül).
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Bare(n) | Self::Quoted(n) => n,
            Self::Member { name, .. } => name,
        }
    }
}

/// A parancs használata.
pub(crate) fn usage() -> &'static str {
    crate::t!(
        "callgraph show [<path>] --uses <X> [--full]  (everything touching X in PHP / JS / TS / Vue / Python: def, write, read, call, key, const, tpl (Blade, Vue template); X = name | Class.x | 'key'; ? = uncertain; --full lifts the per-kind caps)",
        "callgraph show [<út>] --uses <X> [--full]  (minden, ami X-hez nyúl PHP-ban / JS-ben / TS-ben / Vue-ban / Pythonban: def, write, read, call, key, const, tpl (Blade, Vue template); X = név | Osztály.x | 'kulcs'; ? = bizonytalan; --full leveszi a fajtánkénti korlátot)"
    )
}

/// A `root` projektben a `scope` (fájl vagy mappa) alatti érintések listája; mindig rövid szöveg.
pub(crate) fn run(root: &Path, scope: &Path, input: &str, full: bool) -> String {
    let Some(query) = Query::parse(input) else {
        return format!("{}\n", usage());
    };
    // a hatókör a gyökéren kívül: a hatókör maga a gyökér
    let (root, scope_rel): (PathBuf, String) = match scope.strip_prefix(root) {
        Ok(_) => (root.to_path_buf(), rel_path(root, scope)),
        Err(_) => (
            if scope.is_file() {
                scope.parent().unwrap_or(scope).to_path_buf()
            } else {
                scope.to_path_buf()
            },
            String::new(),
        ),
    };
    let scope_rel = if scope_rel == "." {
        String::new()
    } else {
        scope_rel
    };
    let in_scope = |file: &str| {
        scope_rel.is_empty()
            || file == scope_rel
            || file
                .strip_prefix(scope_rel.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    };

    let mut items: Vec<Item> = Vec::new();
    let mut family = None;
    let mut laravel: Vec<Item> = Vec::new();
    // JS / TS / Vue és Python: AST-ből, fájlonként (a PHP-tól függetlenül)
    let others = other::scan(&root, &query);
    // az `Osztály.x` osztálya PHP-ban vagy valamely másik nyelven létezik-e (különben a PHP-s „nincs ilyen osztály”)
    let mut php = true;
    match &query {
        Query::Member { class, name } => {
            let found = access::member(&root, class, name);
            if found.access.classes.is_empty() {
                if !others.class_known {
                    return access::not_found(&found.access, class, name);
                }
                php = false;
            }
            if php {
                items.extend(found.items);
                family = Some(found.access);
                // Laravel-modellnél a `field` érintési pontjai is: ami ugyanazon a fájl:soron áll, csak egyszer szerepel
                if let Some(kinds) = crate::field::laravel_touchpoints(&root, class, name) {
                    for (label, hits) in kinds {
                        let Some(kind) = Kind::from_field(label) else {
                            continue;
                        };
                        for hit in hits {
                            for site in hit.sites {
                                laravel.push(Item {
                                    kind,
                                    file: hit.file.clone(),
                                    line: site.line,
                                    text: site.label,
                                    unsure: site.unsure,
                                });
                            }
                        }
                    }
                }
            }
        }
        Query::Bare(name) => items.extend(access::bare(&root, name)),
        Query::Quoted(_) => {}
    }
    if php {
        let files = files_under(&root, &["php"]);
        items.extend(text::scan(&root, &files, &query, family.as_ref()));
    }
    items.extend(others.items);

    let seen: std::collections::HashSet<(String, u32)> = laravel
        .iter()
        .map(|item| (item.file.clone(), item.line))
        .collect();
    items.retain(|item| !seen.contains(&(item.file.clone(), item.line)));
    items.extend(laravel);
    items.retain(|item| in_scope(&item.file));
    items.sort_by(|a, b| {
        (a.kind, &a.file, a.line, a.unsure).cmp(&(b.kind, &b.file, b.line, b.unsure))
    });
    items.dedup_by(|b, a| a.kind == b.kind && a.file == b.file && a.line == b.line);
    render::render(input.trim(), &items, full)
}
