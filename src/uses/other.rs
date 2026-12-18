//! A `uses` JS / TS / Vue és Python forrása: az érintések fájlonként AST-ből (`js` — oxc, `py` — tree-sitter) jönnek
//! `Event`-ekként (fajta, sor, környezet, fogadó-típus); itt dől el, melyik számít a kért névhez.
//!
//! `Osztály.x`-nél az osztály családja az `extends` / `implements` (JS / TS), illetve az alaposztályok (Python) alapján
//! számolt: maga, ősei, leszármazottai. A fogadó típusa a családban: biztos; más ismert típus: kimarad; ismeretlen
//! fogadó: `?`, de csak olyan fájlban, amely a család valamely nevét tartalmazza (különben `x.status` minden fájlban zaj).

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use rayon::prelude::*;
use regex::Regex;

use super::{Item, Kind, Query, js, py, rs};
use crate::field::{files_under, rel_path};

/// A vizsgált kiterjesztések.
const EXTS: [&str; 10] = [
    "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "vue", "py", "rs",
];
/// Az ennél nagyobb fájl (minifikált, generált) kimarad.
const MAX_BYTES: u64 = 1_000_000;

/// Egy érintés fogadójának típusa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Recv {
    /// Nem bizonyítható (nincs típus-annotáció, `new`, `self`).
    Unknown,
    /// Az osztály / interfész / típus neve.
    Type(String),
}

/// Egy érintés egy fájlban.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Event {
    pub kind: Kind,
    pub line: u32,
    pub text: String,
    pub recv: Recv,
}

impl Event {
    /// Metódus-deklaráció-e (a hívások csak akkor kerülnek be, ha a nevet valahol metódusként deklarálják).
    fn is_method_def(&self) -> bool {
        self.kind == Kind::Def
            && (self.text.ends_with(" method") || self.text == "fn" || self.text == "function")
    }
}

/// A forrás eredménye.
pub(super) struct Found {
    pub items: Vec<Item>,
    /// Az `Osztály.x` osztálya deklarált JS / TS / Python fájlban (különben a „nincs ilyen osztály” válasz marad).
    pub class_known: bool,
}

/// Egy fájl fejléc-szintű adatai (a család számolásához): a deklarált típusok és az ősök.
#[derive(Default)]
struct Header {
    /// `(név, ősök)`.
    declared: Vec<(String, Vec<String>)>,
    /// A fájl szövege tartalmazza a keresett nevet.
    candidate: bool,
}

/// Egy beolvasott fájl eseményei.
struct Scanned {
    file: String,
    events: Vec<Event>,
    /// A fájl szövege a család valamely nevét tartalmazza.
    mentions: bool,
}

static JS_DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*(?:export[ \t]+)?(?:default[ \t]+)?(?:declare[ \t]+)?(?:abstract[ \t]+)?(?:class|interface|type)[ \t]+([A-Za-z_$][\w$]*)([^\n{=]*)",
    )
    .expect("valid regex")
});

/// JS / TS objektum-konstans: `export const theme = {` (az `Osztály.x` osztálya lehet; ősei nincsenek).
static JS_OBJ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*(?:export[ \t]+)?(?:default[ \t]+)?(?:const|let|var)[ \t]+([A-Za-z_$][\w$]*)[ \t]*(?::[^=\n]+)?=[ \t]*\{",
    )
    .expect("valid regex")
});

static PY_DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*class[ \t]+(\w+)[ \t]*(?:\(([^)]*)\))?[ \t]*:").expect("valid regex")
});

/// Rust: `struct` / `enum` / `trait` / `union` / `type` deklaráció (ősök nélkül: a család csak maga a típus).
static RS_DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?(?:struct|enum|trait|union|type)[ \t]+(\w+)",
    )
    .expect("valid regex")
});

/// A `Név<T>` / `a.b.Név` / `Base[T]` lista elemeinek utolsó azonosító-szegmense.
fn parent_names(list: &str) -> Vec<String> {
    // a generikus részek (`<..>`, `[..]`) kihagyva, hogy a bennük álló vessző ne tördelje a listát
    let mut flat = String::new();
    let mut depth = 0usize;
    for c in list.chars() {
        match c {
            '<' | '[' => depth += 1,
            '>' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => flat.push(c),
            _ => {}
        }
    }
    flat.split(',')
        .map(str::trim)
        .filter(|part| !part.contains('='))
        .filter_map(|part| part.rsplit('.').next())
        .map(str::trim)
        .filter(|part| {
            !part.is_empty()
                && *part != "object"
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        })
        .map(str::to_owned)
        .collect()
}

fn read_header(text: &str, python: bool, rust: bool, name: &str) -> Header {
    let mut declared = Vec::new();
    if rust {
        for found in RS_DECL.captures_iter(text) {
            declared.push((found[1].to_owned(), Vec::new()));
        }
    } else if python {
        for found in PY_DECL.captures_iter(text) {
            let parents = found
                .get(2)
                .map_or_else(Vec::new, |m| parent_names(m.as_str()));
            declared.push((found[1].to_owned(), parents));
        }
    } else {
        for found in JS_DECL.captures_iter(text) {
            let rest = found.get(2).map_or("", |m| m.as_str());
            // `extends A, B implements C`: az `implements` ugyanúgy a család tagja (interfész-típusú változó)
            let list = match (rest.split_once("extends"), rest.split_once("implements")) {
                (Some((_, after)), _) => after.replace("implements", ","),
                (None, Some((_, after))) => after.to_owned(),
                (None, None) => String::new(),
            };
            declared.push((found[1].to_owned(), parent_names(&list)));
        }
        for found in JS_OBJ.captures_iter(text) {
            declared.push((found[1].to_owned(), Vec::new()));
        }
    }
    Header {
        declared,
        candidate: text.contains(name),
    }
}

/// Az `class` családja: maga, ősei és leszármazottai (az `(név, ősök)` élekből).
fn class_family(class: &str, edges: &[(String, Vec<String>)]) -> HashSet<String> {
    let mut set: HashSet<String> = HashSet::from([class.to_owned()]);
    loop {
        let before = set.len();
        for (name, parents) in edges {
            if set.contains(name) {
                set.extend(parents.iter().cloned());
            } else if parents.iter().any(|p| set.contains(p)) {
                set.insert(name.clone());
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

fn is_python(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("py")
}

fn is_rust(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("rs")
}

/// A JS / TS / Vue és Python fájlok érintései `root` alatt (a hatókör-szűrés a hívóé).
pub(super) fn scan(root: &Path, query: &Query) -> Found {
    let name = query.name();
    let bare = matches!(query, Query::Bare(_));
    let name = query.name();
    let files: Vec<_> = files_under(root, &EXTS)
        .into_iter()
        .filter(|path| std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_BYTES))
        .collect();
    let member = match query {
        Query::Member { class, .. } => Some(class.as_str()),
        _ => None,
    };
    // 1. fázis: a típus-hierarchia (Osztály.x-nél minden fájlból) és a névre jelölt fájlok
    let headers: Vec<(&Path, Header)> = files
        .par_iter()
        .filter_map(|path| {
            let bytes = std::fs::read(path).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            let header = if member.is_some() {
                read_header(&text, is_python(path), is_rust(path), name)
            } else {
                Header {
                    declared: Vec::new(),
                    candidate: text.contains(name)
                        || (bare && path.file_stem().is_some_and(|stem| stem == name)),
                }
            };
            (header.candidate || !header.declared.is_empty()).then_some((path.as_path(), header))
        })
        .collect();
    let mut edges: Vec<(String, Vec<String>)> = Vec::new();
    let mut declared: HashSet<&str> = HashSet::new();
    for (_, header) in &headers {
        for (class, parents) in &header.declared {
            declared.insert(class.as_str());
            if !parents.is_empty() {
                edges.push((class.clone(), parents.clone()));
            }
        }
    }
    let family = member.map(|class| class_family(class, &edges));
    let class_known = member.is_some_and(|class| declared.contains(class));
    let quoted = matches!(query, Query::Quoted(_));
    // 2. fázis: a névre jelölt fájlok AST-je
    let scanned: Vec<Scanned> = headers
        .par_iter()
        .filter(|(_, header)| header.candidate)
        .filter_map(|(path, _)| {
            let bytes = std::fs::read(path).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            let events = if is_python(path) {
                py::scan(&text, name, quoted)
            } else if is_rust(path) {
                if quoted {
                    Vec::new()
                } else {
                    rs::scan(&text, name, member)
                }
            } else {
                js::scan(path, &text, name, quoted, member, bare)
            };
            let mentions = family
                .as_ref()
                .is_some_and(|set| set.iter().any(|class| text.contains(class.as_str())));
            Some(Scanned {
                file: rel_path(root, path),
                events,
                mentions,
            })
        })
        .collect();
    let any_method = scanned
        .iter()
        .any(|file| file.events.iter().any(Event::is_method_def));
    let mut items = Vec::new();
    for file in scanned {
        for event in file.events {
            if event.kind == Kind::Call && !any_method && !bare {
                continue;
            }
            let Some(unsure) = judge(&event, family.as_ref(), file.mentions) else {
                continue;
            };
            items.push(Item {
                kind: event.kind,
                file: file.file.clone(),
                line: event.line,
                text: event.text,
                unsure,
            });
        }
    }
    Found { items, class_known }
}

/// `None`: az érintés nem a kért osztályé; `Some(bizonytalan)` egyébként.
fn judge(event: &Event, family: Option<&HashSet<String>>, mentions: bool) -> Option<bool> {
    let Some(family) = family else {
        return Some(false);
    };
    match (&event.kind, &event.recv) {
        (Kind::Def, Recv::Unknown) => None,
        (Kind::Key, Recv::Unknown) => mentions.then_some(false),
        (_, Recv::Type(owner)) => family.contains(owner).then_some(false),
        (_, Recv::Unknown) => mentions.then_some(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_are_the_last_identifier_segments() {
        assert_eq!(
            parent_names("Base<T, U>, ns.Mixin, metaclass=Meta"),
            ["Base", "Mixin"]
        );
        assert_eq!(parent_names("object"), Vec::<String>::new());
    }

    #[test]
    fn the_family_spans_ancestors_and_descendants() {
        let edges = vec![
            ("Order".to_owned(), vec!["Base".to_owned()]),
            ("Rush".to_owned(), vec!["Order".to_owned()]),
            ("Ticket".to_owned(), vec!["Other".to_owned()]),
        ];
        let set = class_family("Order", &edges);
        assert!(set.contains("Base") && set.contains("Rush") && !set.contains("Ticket"));
    }

    #[test]
    fn headers_read_extends_and_python_bases() {
        let ts = read_header("export interface A extends B, C {\n}\n", false, false, "x");
        assert_eq!(ts.declared[0].1, ["B", "C"]);
        let py = read_header("class A(B, metaclass=M):\n    pass\n", true, false, "x");
        assert_eq!(py.declared[0], ("A".to_owned(), vec!["B".to_owned()]));
    }
}
