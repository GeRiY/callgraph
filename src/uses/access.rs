//! A `uses` mező-írás / -olvasás / -deklaráció forrása: a `field` parancs AST-szkennere (`crate::field::access`), egy
//! osztály családjára szűrve (`Osztály.x`), vagy szűrés nélkül minden osztályra (`x`).

use std::path::Path;

use super::{Item, Kind};
use crate::field::Hit;
use crate::field::access::{Access, parse_all, scan_in};

/// A „nincs ilyen osztály” válaszban legfeljebb ennyi deklaráló osztály.
const MAX_DECLARERS: usize = 6;

/// Egy `Osztály.x` kérés mező-oldali eredménye: a család (a szöveg-források is ezt használják) és az érintések.
pub(super) struct Member {
    pub access: Access,
    pub items: Vec<Item>,
}

fn push_hits(items: &mut Vec<Item>, kind: Kind, hits: &[Hit]) {
    for hit in hits {
        for site in &hit.sites {
            items.push(Item {
                kind,
                file: hit.file.clone(),
                line: site.line,
                text: site.label.clone(),
                unsure: site.unsure,
            });
        }
    }
}

/// `Osztály.x`: a deklaráció, az írások és az olvasások az osztály családjára szűrve; `namespace`: a teljes névvel
/// kért osztály névtere (`App\Billing\Invoice.x` → `App\Billing`), az azonos rövid nevű osztályok közül ez számít.
pub(super) fn member(root: &Path, namespace: Option<&str>, class: &str, name: &str) -> Member {
    let access = scan_in(root, namespace, class, name);
    let mut items = Vec::new();
    if let Some((file, line, what)) = &access.declared {
        items.push(Item {
            kind: Kind::Def,
            file: file.clone(),
            line: *line,
            text: format!("{what} ${name}").trim().to_owned(),
            unsure: false,
        });
    }
    push_hits(&mut items, Kind::Write, &access.writes);
    push_hits(&mut items, Kind::Read, &access.reads);
    Member { access, items }
}

/// `x`: a név minden tulajdonság-hozzáférése és -deklarációja, osztálytól függetlenül.
pub(super) fn bare(root: &Path, name: &str) -> Vec<Item> {
    let mut items = Vec::new();
    for parsed in parse_all(root, "", name) {
        for class in &parsed.classes {
            if let Some(line) = class.declares {
                items.push(Item {
                    kind: Kind::Def,
                    file: parsed.file.clone(),
                    line,
                    text: format!(
                        "{}::${name} {}",
                        class.name,
                        class.declared_as.as_deref().unwrap_or_default()
                    )
                    .trim()
                    .to_owned(),
                    unsure: false,
                });
            }
        }
        for site in &parsed.sites {
            let mut text = match (&site.class, &site.function) {
                (Some(c), Some(f)) => format!("{c}::{f}"),
                (None, Some(f)) => f.clone(),
                (Some(c), None) => c.clone(),
                (None, None) => String::new(),
            };
            if let Some(op) = &site.write {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(op);
            }
            items.push(Item {
                kind: if site.write.is_some() {
                    Kind::Write
                } else {
                    Kind::Read
                },
                file: parsed.file.clone(),
                line: site.line,
                text,
                unsure: false,
            });
        }
    }
    items
}

/// A „nincs ilyen osztály” válasz (mint a `field`-é): az osztály nincs a projektben, és hol deklarált a név.
pub(super) fn not_found(access: &Access, class: &str, name: &str) -> String {
    let mut text = crate::tf!(
        "class {class} not found in the project's PHP files\n",
        "a(z) {class} osztály nincs a projekt PHP-fájljaiban\n"
    );
    if !access.declarers.is_empty() {
        let list = access
            .declarers
            .iter()
            .take(MAX_DECLARERS)
            .map(|(owner, at)| format!("{owner} ({at})"))
            .collect::<Vec<_>>()
            .join(", ");
        text.push_str(&crate::tf!(
            "{name} is declared in: {list}\n",
            "{name} deklarálva: {list}\n"
        ));
    }
    text
}
