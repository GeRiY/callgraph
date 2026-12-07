//! `field <Osztály>.<mező>` általános (PHP-osztály) módja: a mező deklarációja, írásai (`=`, `.=`, `??=`, `[]=`, `++`,
//! `unset` …) és olvasásai metódusonként — bármely PHP-projektben (Laravel-modellnél a modell-lista mellé az írások).
//!
//! Csak azokat a `.php` fájlokat elemzi (AST-vel: `property_sites`), amelyekben a mező vagy az osztály neve szövegként
//! előfordul. Egy hozzáférés az osztályé, ha a fogadó `$this` / `self` / `static` / `parent` az osztály családjában
//! (maga, ősei, leszármazottai, trait-jei), vagy `Osztály::$mező`; más osztály `$this->mező`-je annak saját mezője, kimarad.
//! Változón át (`$order->status`) biztos, ha a változó neve az osztályra utal (`$order`, `$newOrder`), vagy a mezőt a
//! családon kívül senki sem deklarálja és mágikus (`__get` / `__set`) osztály sincs; különben `?` jelet kap.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use super::{Hit, Site, files_under, rel_path};
use crate::lang::php::analysis::visitor::{ClassDecl, PropertySite, Receiver, property_sites};

/// Ennyi fájl írás-sora íródik ki (a többi `+N files`).
const MAX_WRITE_FILES: usize = 6;
/// Ennyi fájl olvasás-sora íródik ki.
const MAX_READ_FILES: usize = 3;
/// A „nincs ilyen osztály” válaszban legfeljebb ennyi deklaráló osztály.
const MAX_DECLARERS: usize = 6;

/// Egy fájl elemzése: az út (a gyökérhez relatívan) és az eredmény.
pub(crate) struct Parsed {
    pub file: String,
    pub classes: Vec<ClassDecl>,
    pub sites: Vec<PropertySite>,
}

/// A mező hozzáférései az osztály családjára szűrve.
pub(crate) struct Access {
    /// Az osztály deklarációi: `fájl:sor`.
    pub classes: Vec<(String, u32)>,
    /// A deklaráció: `fájl:sor` és a típus / láthatóság.
    pub declared: Option<(String, u32, String)>,
    pub writes: Vec<Hit>,
    pub reads: Vec<Hit>,
    pub write_count: usize,
    pub read_count: usize,
    /// A mezőt deklaráló osztályok (név, `fájl:sor`) — a nem talált osztály válaszához.
    pub declarers: Vec<(String, String)>,
    /// Az osztály családja (név szerint) és a családtagot deklaráló fájlok — a `uses` hívás-forrása használja.
    pub family: HashSet<String>,
    pub family_files: HashSet<String>,
}

/// A PHP-fájlok, amelyekben a mező vagy az osztály neve előfordul, elemezve.
pub(crate) fn parse_all(root: &Path, class: &str, field: &str) -> Vec<Parsed> {
    let files: Vec<PathBuf> = files_under(root, &["php"]);
    let mut parsed: Vec<Parsed> = files
        .par_iter()
        .filter_map(|path| {
            let source = std::fs::read(path).ok()?;
            let has = |word: &str| memchr_contains(&source, word.as_bytes());
            if !has(field) && !has(class) {
                return None;
            }
            let file = rel_path(root, path);
            let found = property_sites(&file, &source, field);
            Some(Parsed {
                file,
                classes: found.classes,
                sites: found.sites,
            })
        })
        .collect();
    parsed.sort_by(|a, b| a.file.cmp(&b.file));
    parsed
}

fn memchr_contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Az osztály családja: maga, ősei, leszármazottai (név szerint, a projektben) és a családtagok trait-jei.
pub(crate) fn family(class: &str, all: &[&ClassDecl]) -> HashSet<String> {
    let parent: HashMap<&str, &str> = all
        .iter()
        .filter_map(|c| Some((c.name.as_str(), c.parent.as_deref()?)))
        .collect();
    // leszármazottak (fixpontig) — csak az osztályéi: az ős (`Model`) többi leszármazottja testvér, nem családtag
    let mut set: HashSet<String> = HashSet::from([class.to_owned()]);
    loop {
        let before = set.len();
        for c in all {
            if c.parent.as_deref().is_some_and(|p| set.contains(p)) {
                set.insert(c.name.clone());
            }
        }
        if set.len() == before {
            break;
        }
    }
    // ősök
    let mut current = class;
    while let Some(up) = parent.get(current) {
        if !set.insert((*up).to_owned()) {
            break;
        }
        current = up;
    }
    // trait-ek
    let traits: Vec<String> = all
        .iter()
        .filter(|c| set.contains(&c.name))
        .flat_map(|c| c.traits.iter().cloned())
        .collect();
    set.extend(traits);
    set
}

/// A változó neve az osztályra utal-e: `$order`, `$newOrder`, `$order2` (`Order`).
pub(crate) fn names_the_class(var: &str, class: &str) -> bool {
    let var = var
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .to_ascii_lowercase();
    let class = class.to_ascii_lowercase();
    var == class || (var.len() > class.len() && var.ends_with(&class))
}

/// A `class.field` hozzáférései a `root` alatti PHP-fájlokban.
pub(crate) fn scan(root: &Path, class: &str, field: &str) -> Access {
    let parsed = parse_all(root, class, field);
    let all: Vec<&ClassDecl> = parsed.iter().flat_map(|p| p.classes.iter()).collect();
    let family = family(class, &all);
    let classes: Vec<(String, u32)> = parsed
        .iter()
        .flat_map(|p| {
            p.classes
                .iter()
                .filter(|c| c.name == class)
                .map(|c| (p.file.clone(), c.line))
        })
        .collect();
    let mut declared = None;
    let mut declarers = Vec::new();
    let mut outside = false;
    let mut magic = false;
    for p in &parsed {
        for c in &p.classes {
            let ours = family.contains(&c.name);
            if c.magic && !ours {
                magic = true;
            }
            let Some(line) = c.declares else { continue };
            declarers.push((c.name.clone(), format!("{}:{line}", p.file)));
            if ours {
                if declared.is_none() || c.name == class {
                    declared = Some((
                        p.file.clone(),
                        line,
                        c.declared_as.clone().unwrap_or_default(),
                    ));
                }
            } else {
                outside = true;
            }
        }
    }
    // változón át biztos, ha a mezőt csak a család deklarálja, és nincs idegen mágikus osztály
    let unique = declared.is_some() && !outside && !magic;

    let family_files: HashSet<String> = parsed
        .iter()
        .filter(|p| p.classes.iter().any(|c| family.contains(&c.name)))
        .map(|p| p.file.clone())
        .collect();
    let mut writes = Vec::new();
    let mut reads = Vec::new();
    let (mut write_count, mut read_count) = (0, 0);
    for p in &parsed {
        let mut w: Vec<Site> = Vec::new();
        let mut r: Vec<Site> = Vec::new();
        // írásonként és olvasásonként külön: az előző hely helye (osztály, függvény)
        let mut previous: [Option<(Option<&str>, Option<&str>)>; 2] = [None, None];
        for site in &p.sites {
            let inside = site.class.as_deref().is_some_and(|c| family.contains(c));
            let unsure = match &site.receiver {
                Receiver::This => {
                    if !inside {
                        continue;
                    }
                    false
                }
                Receiver::Class(name) => {
                    let own = matches!(
                        name.to_ascii_lowercase().as_str(),
                        "self" | "static" | "parent"
                    );
                    if (own && !inside) || (!own && !family.contains(name)) {
                        continue;
                    }
                    false
                }
                Receiver::Var(var) => !(names_the_class(var, class) || unique),
                Receiver::Expr => !unique,
            };
            // ugyanabban a metódusban a következő hely csak a műveletet írja ki
            let place = (site.class.as_deref(), site.function.as_deref());
            let slot = usize::from(site.write.is_none());
            let repeated = previous[slot] == Some(place);
            previous[slot] = Some(place);
            let mut label = match (&site.class, &site.function) {
                _ if repeated => String::new(),
                (Some(c), Some(f)) if c != class => format!("{c}::{f}"),
                (_, Some(f)) => f.clone(),
                (Some(c), None) => c.clone(),
                (None, None) => String::new(),
            };
            if let Some(op) = &site.write {
                if !label.is_empty() {
                    label.push(' ');
                }
                label.push_str(op);
                w.push(Site {
                    line: site.line,
                    label,
                    unsure,
                });
            } else {
                r.push(Site {
                    line: site.line,
                    label,
                    unsure,
                });
            }
        }
        write_count += w.len();
        read_count += r.len();
        if !w.is_empty() {
            writes.push(Hit {
                file: p.file.clone(),
                sites: w,
            });
        }
        if !r.is_empty() {
            reads.push(Hit {
                file: p.file.clone(),
                sites: r,
            });
        }
    }
    // a biztos helyek elöl: előbb a csupa-biztos fájlok
    let unsure_share =
        |h: &Hit| h.sites.iter().filter(|s| s.unsure).count() * 100 / h.sites.len().max(1);
    writes.sort_by_key(unsure_share);
    reads.sort_by_key(unsure_share);
    Access {
        classes,
        declared,
        writes,
        reads,
        write_count,
        read_count,
        declarers,
        family_files,
        family,
    }
}

/// A `write` / `read` sorok (a `field` kimenet formájában), legfeljebb `MAX_WRITE_FILES` / `MAX_READ_FILES` fájllal.
pub(super) fn lines(access: &Access, out: &mut Vec<String>) {
    super::push(out, "write", &access.writes, MAX_WRITE_FILES);
    super::push(out, "read", &access.reads, MAX_READ_FILES);
}

/// Az általános (nem Laravel-modell) válasz.
pub(super) fn report(root: &Path, class: &str, field: &str) -> String {
    let access = scan(root, class, field);
    if access.classes.is_empty() {
        let mut text = crate::tf!(
            "class {class} not found in the project's PHP files\n",
            "a(z) {class} osztály nincs a projekt PHP-fájljaiban\n"
        );
        if !access.declarers.is_empty() {
            let list = access
                .declarers
                .iter()
                .take(MAX_DECLARERS)
                .map(|(name, at)| format!("{name} ({at})"))
                .collect::<Vec<_>>()
                .join(", ");
            text.push_str(&crate::tf!(
                "{field} is declared in: {list}\n",
                "{field} deklarálva: {list}\n"
            ));
        }
        return text;
    }
    let (file, line) = &access.classes[0];
    let mut head = crate::tf!(
        "{class}.{field} · class {file}:{line}",
        "{class}.{field} · osztály: {file}:{line}"
    );
    match &access.declared {
        Some((at, decl_line, what)) => {
            let place = if at == file {
                format!(":{decl_line}")
            } else {
                format!("{at}:{decl_line}")
            };
            let what = if what.is_empty() {
                String::new()
            } else {
                format!(" {what}")
            };
            head.push_str(&crate::tf!(
                " · declared {place}{what}",
                " · deklarálva: {place}{what}"
            ));
        }
        None => head.push_str(crate::t!(
            " · not declared (dynamic / magic)",
            " · nincs deklarálva (dinamikus / mágikus)"
        )),
    }
    head.push_str(&crate::tf!(
        " · writes {}, reads {}",
        " · írás {}, olvasás {}",
        access.write_count,
        access.read_count
    ));
    let mut out = vec![head];
    if access.write_count + access.read_count == 0 {
        out.push(crate::t!("no access found", "nincs hozzáférés").to_owned());
    }
    lines(&access, &mut out);
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ideiglenes projekt a fájlokkal (a teszt végén törlődik).
    struct Project(PathBuf);

    impl Project {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn project(files: &[(&str, &str)]) -> Project {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-field-access-{}-{nanos}-{n}",
            std::process::id()
        ));
        for (path, text) in files {
            let full = dir.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        }
        Project(dir)
    }

    const ORDER: &str = "<?php\nclass Order extends Base\n{\n    protected string $status = 'new';\n    public function cancel() { $this->status = 'cancelled'; }\n    public function label() { return $this->status; }\n}\n";
    const BASE: &str = "<?php\nabstract class Base\n{\n    public function reset() { $this->status = 'new'; }\n}\n";
    const SERVICE: &str = "<?php\nclass Billing\n{\n    public function close(Order $order, $item) {\n        $order->status = 'closed';\n        $item->status .= '!';\n    }\n}\n";
    const OTHER: &str = "<?php\nclass Ticket\n{\n    private string $status;\n    public function open() { $this->status = 'open'; }\n}\n";

    #[test]
    fn lists_the_writes_and_reads_of_a_plain_php_class_field() {
        let dir = project(&[
            ("src/Order.php", ORDER),
            ("src/Base.php", BASE),
            ("src/Billing.php", SERVICE),
        ]);
        let text = report(dir.path(), "Order", "status");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "Order.status · class src/Order.php:2 · declared :4 protected string · writes 4, reads 1"
        );
        assert!(
            text.contains("write     src/Base.php:4 Base::reset ="),
            "{text}"
        );
        assert!(
            text.contains("write     src/Order.php:5 cancel ="),
            "{text}"
        );
        // a mezőt csak a család deklarálja: a változón át írás is biztos
        assert!(
            text.contains("write     src/Billing.php:5 Billing::close = · :6 .=\n"),
            "{text}"
        );
        assert!(text.contains("read      src/Order.php:6 label"), "{text}");
    }

    #[test]
    fn another_classes_own_field_is_left_out_and_untyped_receivers_get_a_mark() {
        let dir = project(&[
            ("src/Order.php", ORDER),
            ("src/Base.php", BASE),
            ("src/Billing.php", SERVICE),
            ("src/Ticket.php", OTHER),
        ]);
        let text = report(dir.path(), "Order", "status");
        assert!(!text.contains("Ticket.php"), "{text}");
        // a Ticket is deklarál `status`-t: a `$item` már bizonytalan, az `$order` a neve miatt biztos
        assert!(
            text.contains("src/Billing.php:5 Billing::close = · :6 .=?"),
            "{text}"
        );
    }

    #[test]
    fn an_unknown_class_names_the_declarers() {
        let dir = project(&[("src/Ticket.php", OTHER)]);
        assert_eq!(
            report(dir.path(), "Ordr", "status"),
            "class Ordr not found in the project's PHP files\nstatus is declared in: Ticket (src/Ticket.php:4)\n"
        );
    }

    #[test]
    fn a_sibling_with_the_same_parent_is_not_family() {
        // a Base másik leszármazottja (testvér) saját `status`-a nem az Order írása
        const SIBLING: &str = "<?php\nclass Ticket extends Base\n{\n    public function open() { $this->status = 'open'; }\n}\n";
        let dir = project(&[
            ("src/Order.php", ORDER),
            ("src/Base.php", BASE),
            ("src/Ticket.php", SIBLING),
        ]);
        let text = report(dir.path(), "Order", "status");
        assert!(!text.contains("Ticket.php"), "{text}");
        // az ős saját írása továbbra is az Order családjáé
        assert!(text.contains("src/Base.php:4 Base::reset ="), "{text}");
    }

    #[test]
    fn variable_names_refer_to_the_class() {
        assert!(names_the_class("order", "Order"));
        assert!(names_the_class("newOrder", "Order"));
        assert!(names_the_class("order2", "Order"));
        assert!(!names_the_class("orders", "Order"));
        assert!(!names_the_class("item", "Order"));
    }
}
