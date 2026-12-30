//! `field <Osztály>.<mező>` általános (PHP-osztály) módja: a mező deklarációja, írásai (`=`, `.=`, `??=`, `[]=`, `++`,
//! `unset` …) és olvasásai metódusonként — bármely PHP-projektben (Laravel-modellnél a modell-lista mellé az írások).
//!
//! Csak azokat a `.php` fájlokat elemzi (AST-vel: `property_sites`), amelyekben a mező vagy az osztály neve szövegként
//! előfordul. Egy hozzáférés az osztályé, ha a fogadó `$this` / `self` / `static` / `parent` az osztály családjában
//! (maga, ősei, leszármazottai, trait-jei), vagy `Osztály::$mező`; más osztály `$this->mező`-je annak saját mezője, kimarad.
//! Változón / kifejezésen át (`$order->status`, `$this->current->status`) a fogadó típusa dönt, ha ismert (típusos
//! paraméter, promotált konstruktor-paraméter, típusos / `@var` property, `new X`): az osztály vagy leszármazottja →
//! biztos; deklaráltan más osztály → nem az osztály mezője, kimarad. Ismeretlen típusnál biztos, ha a változó neve az
//! osztályra utal (`$order`, `$newOrder`), vagy a mezőt a családon kívül senki sem deklarálja és mágikus (`__get` /
//! `__set`) osztály sincs; különben `?` jelet kap.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use super::{Hit, Site, files_under, rel_path};
use crate::lang::php::analysis::visitor::{ClassDecl, PropertySite, Receiver, property_sites};

/// Ennyi fájl írás-sora íródik ki (a többi `+N files`).
const MAX_WRITE_FILES: usize = 6;
/// Ennyi fájl olvasás-sora íródik ki.
const MAX_READ_FILES: usize = 4;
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
    /// A deklarációk teljes neve (`App\Billing\Invoice`), a `classes`-szal párhuzamosan.
    pub fqns: Vec<String>,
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
    let _timing = crate::timing::span("php_sites");
    let files: Vec<PathBuf> = files_under(root, crate::lang::filetype::PHP_EXTENSIONS);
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

/// Az osztály és leszármazottai (név szerint, fixpontig) — csak az osztályéi: az ős (`Model`) többi leszármazottja
/// testvér, nem családtag.
fn descendants(class: &str, all: &[&ClassDecl]) -> HashSet<String> {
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
    set
}

/// Az osztály családja: maga, ősei, leszármazottai (név szerint, a projektben) és a családtagok trait-jei.
pub(crate) fn family(class: &str, all: &[&ClassDecl]) -> HashSet<String> {
    let parent: HashMap<&str, &str> = all
        .iter()
        .filter_map(|c| Some((c.name.as_str(), c.parent.as_deref()?)))
        .collect();
    let mut set = descendants(class, all);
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

/// Azonos névtér-e (kis-/nagybetű-függetlenül, vezető `\` nélkül); a névtér nélküli fájl névtere üres.
fn same_namespace(have: Option<&str>, wanted: &str) -> bool {
    have.unwrap_or("")
        .trim_matches('\\')
        .eq_ignore_ascii_case(wanted.trim_matches('\\'))
}

/// A fogadó ismert típusának viszonya az osztályhoz.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Typed {
    /// Az osztály vagy leszármazottja: a hely biztosan az osztályé.
    Ours,
    /// Deklaráltan más osztály: a hely nem az osztály mezője.
    Foreign,
    /// Nincs típus, vagy nem dönt (ős, a család interfésze, csak következtetett idegen típus).
    Unknown,
}

/// A `class.field` hozzáférései a `root` alatti PHP-fájlokban.
pub(crate) fn scan(root: &Path, class: &str, field: &str) -> Access {
    scan_in(root, None, class, field)
}

/// A `scan` névtérrel szűkítve (`App\Billing\Invoice`): az azonos rövid nevű, más névterű osztály idegen.
pub(crate) fn scan_in(root: &Path, namespace: Option<&str>, class: &str, field: &str) -> Access {
    let parsed = parse_all(root, class, field);
    // teljes névvel kérve: a más névterű, azonos nevű osztály nem a kért osztály
    let alien = |c: &ClassDecl| {
        c.name == class && namespace.is_some_and(|ns| !same_namespace(c.namespace.as_deref(), ns))
    };
    let all: Vec<&ClassDecl> = parsed
        .iter()
        .flat_map(|p| p.classes.iter())
        .filter(|&c| !alien(c))
        .collect();
    let family = family(class, &all);
    let down = descendants(class, &all);
    // a család interfészei: az ilyen típusú fogadó lehet az osztály (nem dönt)
    let contracts: HashSet<&str> = all
        .iter()
        .filter(|c| family.contains(&c.name))
        .flat_map(|c| c.implements.iter().map(String::as_str))
        .collect();
    let typed = |site: &PropertySite| -> Typed {
        let Some(full) = site.receiver_type.as_deref() else {
            return Typed::Unknown;
        };
        let full = full.trim_start_matches('\\');
        let (ns, name) = match full.rsplit_once('\\') {
            Some((ns, name)) => (Some(ns), name),
            None => (None, full),
        };
        if name == class {
            return match namespace {
                Some(wanted) if !same_namespace(ns, wanted) => Typed::Foreign,
                _ => Typed::Ours,
            };
        }
        if down.contains(name) {
            Typed::Ours
        } else if family.contains(name) || contracts.contains(name) || site.inferred {
            Typed::Unknown
        } else {
            Typed::Foreign
        }
    };
    let own: Vec<(&Parsed, &ClassDecl)> = parsed
        .iter()
        .flat_map(|p| p.classes.iter().map(move |c| (p, c)))
        .filter(|&(_, c)| c.name == class && !alien(c))
        .collect();
    let classes: Vec<(String, u32)> = own.iter().map(|(p, c)| (p.file.clone(), c.line)).collect();
    let fqns: Vec<String> = own
        .iter()
        .map(|(_, c)| match c.namespace.as_deref() {
            Some(ns) => format!("{ns}\\{}", c.name),
            None => c.name.clone(),
        })
        .collect();
    let mut declared = None;
    let mut declarers = Vec::new();
    let mut outside = false;
    let mut magic = false;
    for p in &parsed {
        for c in &p.classes {
            let ours = family.contains(&c.name) && !alien(c);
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
        .filter(|p| {
            p.classes
                .iter()
                .any(|c| family.contains(&c.name) && !alien(c))
        })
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
        // a fájl azonos nevű osztálya idegen (más névtér): a benne álló `$this->mező` nem a kért osztályé
        let alien_file = p.classes.iter().any(&alien);
        for site in &p.sites {
            let inside = site
                .class
                .as_deref()
                .is_some_and(|c| family.contains(c) && !(alien_file && c == class));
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
                Receiver::Var(var) => match typed(site) {
                    Typed::Ours => false,
                    Typed::Foreign => continue,
                    Typed::Unknown => !(names_the_class(var, class) || unique),
                },
                Receiver::Expr => match typed(site) {
                    Typed::Ours => false,
                    Typed::Foreign => continue,
                    Typed::Unknown => !unique,
                },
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
        fqns,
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
    out.extend(super::flow::rows(root, class, field, None, &access.family).lines);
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
    fn a_typed_receiver_decides_before_the_name_and_uniqueness_rules() {
        const DESK: &str = "<?php\nclass Desk\n{\n    /** @var Order */\n    private $current;\n    public function close(Ticket $ticket, Order $o) {\n        $ticket->status = 'closed';\n        $o->status = 'done';\n        return $this->current->status;\n    }\n}\n";
        let dir = project(&[
            ("src/Order.php", ORDER),
            ("src/Base.php", BASE),
            ("src/Ticket.php", OTHER),
            ("src/Desk.php", DESK),
        ]);
        let text = report(dir.path(), "Order", "status");
        // `Ticket $ticket`: a Ticket mezője — nem `?`, hanem kimarad
        assert!(!text.contains("Desk.php:7"), "{text}");
        // `Order $o` és a `@var Order` property: biztos, bár a Ticket is deklarál `status`-t
        assert!(
            text.contains("write     src/Desk.php:8 Desk::close =\n"),
            "{text}"
        );
        assert!(text.contains("src/Desk.php:9 Desk::close\n"), "{text}");
    }

    #[test]
    fn a_full_name_leaves_out_the_same_named_class_of_another_namespace() {
        const BILLING: &str = "<?php\nnamespace App\\Billing;\nclass Invoice\n{\n    public $total;\n    public function add() { $this->total = 1; }\n}\n";
        const LEGACY: &str = "<?php\nnamespace App\\Legacy;\nclass Invoice\n{\n    public $total;\n    public function add() { $this->total = 2; }\n}\n";
        let dir = project(&[
            ("app/Billing/Invoice.php", BILLING),
            ("app/Legacy/Invoice.php", LEGACY),
        ]);
        let both = scan(dir.path(), "Invoice", "total");
        assert_eq!(
            both.fqns,
            vec![
                "App\\Billing\\Invoice".to_owned(),
                "App\\Legacy\\Invoice".to_owned()
            ]
        );
        assert_eq!(both.write_count, 2);
        let one = scan_in(dir.path(), Some("App\\Billing"), "Invoice", "total");
        assert_eq!(one.classes, vec![("app/Billing/Invoice.php".to_owned(), 3)]);
        assert_eq!(one.write_count, 1);
        assert_eq!(one.writes[0].file, "app/Billing/Invoice.php");
        assert!(one.family_files.contains("app/Billing/Invoice.php"));
        assert!(!one.family_files.contains("app/Legacy/Invoice.php"));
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
