//! A hívás alakja ↔ a definíció alakja: a csak név szerinti (`?::név`, feloldatlan fogadójú) illesztés szűrője.
//! A tag-hívás (`x.m()`) nem hív szabad függvényt vagy `self` nélküli társított függvényt, a függvényhívás (`m()`)
//! nem hív példány-metódust; a típuson át írt hívás (`Type::m(x)`, UFCS) bármelyiket hívhatja. Ha a mintára nem
//! illeszkedik ismert definíció (vagy a nyelvről / az alakról nincs adat), a szűrő nem dönt: marad a régi viselkedés.

use std::collections::HashMap;

use regex::Regex;

use crate::model::{CallForm, FileGraph, Method};

/// Nyelvcsalád a fájl kiterjesztéséből (a szabályok nyelvenként mások).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Rust,
    Php,
    Js,
    Other,
}

/// A kiterjesztés családja szövegként: a JS / TS / Vue / Svelte egy család, a Blade `.php`.
fn family_name(path: &str) -> &str {
    match path.rsplit('.').next().unwrap_or("") {
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" | "vue" | "svelte" => "js",
        ext if crate::lang::filetype::is_php_ext(ext) => "php",
        other => other,
    }
}

fn family(path: &str) -> Family {
    match family_name(path) {
        "rs" => Family::Rust,
        "php" => Family::Php,
        "js" => Family::Js,
        _ => Family::Other,
    }
}

/// Azonos nyelvcsaládba tartozik-e a két fájl (a név szerinti egyezés csak családon belül számít: a Vue-template
/// saját `destroy()` hívása nem a PHP-controller `destroy` metódusát hívja).
pub(crate) fn same_family(a: &str, b: &str) -> bool {
    family_name(a) == family_name(b)
}

/// Egy definíció alakja a hívhatóság szempontjából.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefShape {
    /// Példány-metódus (Rust: `self` paraméter; PHP / JS: nem statikus osztály-metódus).
    Instance,
    /// Típushoz kötött, `self` nélküli (Rust társított függvény, PHP statikus metódus).
    Assoc,
    /// Szabad függvény.
    Free,
    /// Nem eldönthető: nincs szűrés.
    Unknown,
}

impl DefShape {
    /// A definíció alakja a fájl nyelve szerint.
    pub(crate) fn of(path: &str, graph: &FileGraph, method: &Method) -> Self {
        match family(path) {
            Family::Rust => {
                if rust_takes_self(method) {
                    Self::Instance
                } else if method.is_static {
                    Self::Assoc
                } else {
                    Self::Free
                }
            }
            Family::Php => match (&method.container, method.is_static) {
                (None, _) => Self::Free,
                (Some(_), true) => Self::Assoc,
                (Some(_), false) => Self::Instance,
            },
            Family::Js => {
                let in_class = method.container.as_deref().is_some_and(|name| {
                    graph
                        .containers
                        .iter()
                        .any(|c| c.name == name && c.kind == "class")
                });
                if in_class && !method.is_static {
                    Self::Instance
                } else {
                    Self::Unknown
                }
            }
            Family::Other => Self::Unknown,
        }
    }
}

/// Rust: az első paraméter `self` (`self`, `&self`, `&mut self`, `mut self`, `self: Box<Self>`).
fn rust_takes_self(method: &Method) -> bool {
    method.params.first().is_some_and(|param| {
        let param = param.trim_start_matches('&').trim_start();
        let param = param.strip_prefix("mut ").unwrap_or(param).trim_start();
        param == "self" || param.starts_with("self:") || param.starts_with("self ")
    })
}

/// Hívhatja-e az adott alakú hívás az adott alakú definíciót (a hívás fájljának nyelvén).
fn compatible(family: Family, form: CallForm, shape: DefShape) -> bool {
    match (family, form, shape) {
        (Family::Other, _, _) | (_, CallForm::Unknown, _) | (_, _, DefShape::Unknown) => true,
        // Rust: `x.m()` csak `self`-es metódust hív; `m()` / `module::m()` csak szabad függvényt
        (Family::Rust, CallForm::Dot, shape) => shape == DefShape::Instance,
        (Family::Rust, CallForm::Func, shape) => shape == DefShape::Free,
        // `Type::m(x)`: UFCS — példány-metódus is lehet
        (Family::Rust, CallForm::Static, _) => true,
        // PHP: `$x->m()` példány-metódust hív (a statikust `X::m()` / `parent::m()`: `$this->app->make()` nem a
        // projekt statikus `make`-je), `X::m()` metódust, `m()` szabad függvényt
        (Family::Php, CallForm::Dot, shape) => shape == DefShape::Instance,
        (Family::Php, CallForm::Static, shape) => shape != DefShape::Free,
        (Family::Php, CallForm::Func, shape) => shape == DefShape::Free,
        // JS / TS: a puszta `m()` nem osztály-példány metódusa; a `x.m()` modul-névtér függvénye is lehet
        (Family::Js, CallForm::Func, shape) => shape != DefShape::Instance,
        (Family::Js, CallForm::Dot | CallForm::Static, _) => true,
    }
}

struct Def {
    /// `Névtér\Konténer::név` (mint a hívó-index kulcsai), a név egyedivé tevő `@L<sor>` jelölése nélkül.
    key: String,
    family: Family,
    shape: DefShape,
    /// A definíció fájljának sorszáma (`DefShapes::files`).
    file: u32,
}

/// A hatókör definícióinak alakja név szerint (kisbetűsítve; az `@L<sor>` jelölés nélkül).
#[derive(Default)]
pub(crate) struct DefShapes {
    by_name: HashMap<String, Vec<Def>>,
    /// A definíciókat adó fájlok sorszáma (út → sorszám).
    files: HashMap<String, u32>,
}

impl DefShapes {
    /// A gráfok (út, gráf) metódus-definícióiból; `only`: csak az ilyen nevűek (olcsóbb, ha a minta neve ismert).
    pub(crate) fn from_graphs<'a>(
        graphs: impl IntoIterator<Item = (&'a str, &'a FileGraph)>,
        only: Option<&str>,
    ) -> Self {
        let mut by_name: HashMap<String, Vec<Def>> = HashMap::new();
        let mut files: HashMap<String, u32> = HashMap::new();
        for (path, graph) in graphs {
            let family = family(path);
            if family == Family::Other {
                continue;
            }
            let next = files.len() as u32;
            let file = *files.entry(path.to_owned()).or_insert(next);
            let namespace = graph.namespace.as_deref().unwrap_or("");
            for method in &graph.methods {
                // az egyedivé tett név (`save@L5`: a fájl második `save` definíciója) a hívásokban `save`
                let name = super::anchor::plain_name(&method.name);
                if only.is_some_and(|wanted| !wanted.eq_ignore_ascii_case(name)) {
                    continue;
                }
                by_name
                    .entry(name.to_ascii_lowercase())
                    .or_default()
                    .push(Def {
                        key: super::query::symbol_key(namespace, method.container.as_deref(), name),
                        family,
                        shape: DefShape::of(path, graph, method),
                        file,
                    });
            }
        }
        Self { by_name, files }
    }

    /// A `key` kulcsú (`Konténer::név`), `name` nevű definíciót adó fájlok száma, és hogy a `file` köztük van-e.
    /// A modulhoz kötött (nem egyedi nevű: `tests::helper`) definíció hívóinak szétválasztásához.
    pub(crate) fn definers(&self, key: &str, name: &str, file: &str) -> (usize, bool) {
        let Some(defs) = self.by_name.get(&name.to_ascii_lowercase()) else {
            return (0, false);
        };
        let mut seen: Vec<u32> = Vec::new();
        for def in defs.iter().filter(|def| def.key == key) {
            if !seen.contains(&def.file) {
                seen.push(def.file);
            }
        }
        let own = self.files.get(file).is_some_and(|at| seen.contains(at));
        (seen.len(), own)
    }

    /// A `name` nevű definíciók kulcsai (`Névtér\Konténer::név`): a név deklaráló típusai.
    pub(crate) fn declarers(&self, name: &str) -> Vec<&str> {
        self.by_name
            .get(&name.to_ascii_lowercase())
            .map(|defs| defs.iter().map(|def| def.key.as_str()).collect())
            .unwrap_or_default()
    }

    /// Illeszkedhet-e név szerint a `file` fájl `form` alakú, `name` nevű hívása a `pattern` mintára: a mintára
    /// illeszkedő kulcsú, a hívás nyelvén írt, `name` nevű definíciók közül legalább egy hívható így. Ha nincs
    /// ilyen ismert definíció, a válasz igen (nincs adat: a régi viselkedés).
    pub(crate) fn allows(&self, pattern: &Regex, file: &str, name: &str, form: CallForm) -> bool {
        self.check(file, name, form, |key| pattern.is_match(key))
    }

    /// Ugyanez minta nélkül: a név bármely definíciója számít.
    pub(crate) fn allows_name(&self, file: &str, name: &str, form: CallForm) -> bool {
        self.check(file, name, form, |_| true)
    }

    /// Ugyanez egy pontos definíció-kulcsra (`Névtér\Konténer::név`).
    pub(crate) fn allows_key(&self, key: &str, file: &str, name: &str, form: CallForm) -> bool {
        self.check(file, name, form, |candidate| candidate == key)
    }

    fn check(&self, file: &str, name: &str, form: CallForm, wanted: impl Fn(&str) -> bool) -> bool {
        if form == CallForm::Unknown {
            return true;
        }
        let family = family(file);
        if family == Family::Other {
            return true;
        }
        let Some(defs) = self.by_name.get(&name.to_ascii_lowercase()) else {
            return true;
        };
        let mut known = false;
        for def in defs
            .iter()
            .filter(|def| def.family == family && wanted(&def.key))
        {
            if compatible(family, form, def.shape) {
                return true;
            }
            known = true;
        }
        !known
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Container, FileGraphBuilder};

    fn method(container: Option<&str>, name: &str, params: &[&str], is_static: bool) -> Method {
        Method {
            container: container.map(str::to_owned),
            name: name.to_owned(),
            line: 1,
            end_line: Some(2),
            visibility: None,
            is_static,
            is_abstract: false,
            kind: None,
            params: params.iter().map(|p| (*p).to_owned()).collect(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        }
    }

    fn graph(file: &str, methods: Vec<Method>, classes: &[&str]) -> FileGraph {
        let mut builder = FileGraphBuilder::new(file);
        for name in classes {
            builder.container(Container {
                kind: "class".to_owned(),
                name: (*name).to_owned(),
                line: 1,
                end_line: 9,
                is_abstract: None,
                is_final: None,
                extends: None,
                implements: None,
                traits: None,
                doc: None,
            });
        }
        for m in methods {
            builder.method(m);
        }
        builder.build()
    }

    fn regex(pattern: &str) -> Regex {
        regex::RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
            .unwrap()
    }

    #[test]
    fn rust_shapes_follow_the_self_parameter() {
        let g = graph("a.rs", Vec::new(), &[]);
        let shape = |m: Method| DefShape::of("a.rs", &g, &m);
        assert_eq!(
            shape(method(Some("T"), "m", &["&self"], false)),
            DefShape::Instance
        );
        assert_eq!(
            shape(method(Some("T"), "m", &["&mut self", "x: u8"], false)),
            DefShape::Instance
        );
        assert_eq!(
            shape(method(Some("T"), "m", &["mut self"], false)),
            DefShape::Instance
        );
        assert_eq!(
            shape(method(Some("T"), "m", &["self: Box<Self>"], false)),
            DefShape::Instance
        );
        assert_eq!(
            shape(method(Some("T"), "new", &["x: u8"], true)),
            DefShape::Assoc
        );
        assert_eq!(
            shape(method(Some("rank"), "rank", &["selfish: u8"], false)),
            DefShape::Free
        );
    }

    #[test]
    fn a_dot_call_never_matches_a_free_or_associated_function() {
        let rank = graph(
            "/p/rank.rs",
            vec![method(Some("rank"), "rank", &["files: Vec<u8>"], false)],
            &[],
        );
        let role = graph(
            "/p/role.rs",
            vec![
                method(Some("Role"), "rank", &["&self"], false),
                method(Some("Help"), "text", &[], true),
            ],
            &[],
        );
        let shapes = DefShapes::from_graphs([("/p/rank.rs", &rank), ("/p/role.rs", &role)], None);
        // `x.rank()` nem a `rank::rank` szabad függvény hívása, de a `Role::rank` metódusé lehet
        assert!(!shapes.allows(&regex("rank::rank$"), "/p/x.rs", "rank", CallForm::Dot));
        assert!(shapes.allows(&regex("Role::rank$"), "/p/x.rs", "rank", CallForm::Dot));
        // `label.text()` nem a `self` nélküli `Help::text()` hívása
        assert!(!shapes.allows(&regex("Help::text$"), "/p/x.rs", "text", CallForm::Dot));
        // a puszta `rank()` szabad függvényt hív, példány-metódust nem
        assert!(shapes.allows(&regex("rank::rank$"), "/p/x.rs", "rank", CallForm::Func));
        assert!(!shapes.allows(&regex("Role::rank$"), "/p/x.rs", "rank", CallForm::Func));
        // UFCS (`Role::rank(x)`) és az ismeretlen alak: nincs szűrés
        assert!(shapes.allows(&regex("Role::rank$"), "/p/x.rs", "rank", CallForm::Static));
        assert!(shapes.allows(&regex("rank::rank$"), "/p/x.rs", "rank", CallForm::Unknown));
        // ismeretlen definíció, más nyelv: marad a régi viselkedés
        assert!(shapes.allows(&regex("Gone::rank$"), "/p/x.rs", "rank", CallForm::Dot));
        assert!(shapes.allows(&regex("rank::rank$"), "/p/x.py", "rank", CallForm::Dot));
        assert!(shapes.allows(&regex("rank::rank$"), "/p/x.php", "rank", CallForm::Dot));
        // minta nélkül a név minden definíciója számít: van köztük metódus és szabad függvény is
        assert!(shapes.allows_name("/p/x.rs", "rank", CallForm::Dot));
        assert!(shapes.allows_name("/p/x.rs", "rank", CallForm::Func));
        assert!(!shapes.allows_name("/p/x.rs", "text", CallForm::Dot));
        // pontos kulcsra
        assert!(!shapes.allows_key("rank::rank", "/p/x.rs", "rank", CallForm::Dot));
        assert!(shapes.allows_key("Role::rank", "/p/x.rs", "rank", CallForm::Dot));
    }

    #[test]
    fn php_and_js_rules() {
        let php = graph(
            "/p/a.php",
            vec![
                method(None, "helper", &[], false),
                method(Some("Order"), "cancel", &[], false),
                method(Some("Order"), "make", &[], true),
            ],
            &["Order"],
        );
        let js = graph(
            "/p/a.ts",
            vec![
                method(Some("Cart"), "total", &[], false),
                method(None, "sum", &[], false),
            ],
            &["Cart"],
        );
        let shapes = DefShapes::from_graphs([("/p/a.php", &php), ("/p/a.ts", &js)], None);
        // PHP: `$x->helper()` nem a `helper()` függvény; `$x->make()` nem a statikus `Order::make`
        assert!(!shapes.allows_name("/p/b.php", "helper", CallForm::Dot));
        assert!(shapes.allows_name("/p/b.php", "helper", CallForm::Func));
        assert!(!shapes.allows_name("/p/b.php", "make", CallForm::Dot));
        assert!(shapes.allows_name("/p/b.php", "make", CallForm::Static));
        assert!(shapes.allows_name("/p/b.php", "cancel", CallForm::Dot));
        assert!(!shapes.allows_name("/p/b.php", "cancel", CallForm::Func));
        // JS: a puszta `total()` nem a `Cart` példány-metódusa; a `x.sum()` modul-függvény is lehet
        assert!(!shapes.allows_name("/p/b.vue", "total", CallForm::Func));
        assert!(shapes.allows_name("/p/b.vue", "total", CallForm::Dot));
        assert!(shapes.allows_name("/p/b.js", "sum", CallForm::Dot));
        assert!(shapes.allows_name("/p/b.js", "sum", CallForm::Func));
    }

    #[test]
    fn only_limits_the_collected_names() {
        let g = graph(
            "/p/a.rs",
            vec![
                method(Some("a"), "rank", &[], false),
                method(Some("a"), "other", &[], false),
            ],
            &[],
        );
        let shapes = DefShapes::from_graphs([("/p/a.rs", &g)], Some("rank"));
        assert!(!shapes.allows_name("/p/x.rs", "rank", CallForm::Dot));
        // a kihagyott névről nincs adat
        assert!(shapes.allows_name("/p/x.rs", "other", CallForm::Dot));
    }

    #[test]
    fn families() {
        assert!(same_family("a.vue", "b.ts"));
        assert!(same_family("a.blade.php", "b.php"));
        assert!(!same_family("a.rs", "b.php"));
        assert!(same_family("a.py", "b.py"));
    }
}
