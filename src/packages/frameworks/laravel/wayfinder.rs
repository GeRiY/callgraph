//! Laravel Wayfinder: a generált TypeScript route-függvények (`resources/js/actions/**`, `resources/js/routes/**`)
//! kötése a controller-akcióhoz és a nevesített route-hoz. A JS / Vue kód nem `route('név')`-et hív, hanem a generált
//! függvényt importálja (`import { store } from '@/actions/App/Http/Controllers/ClientController'`, `import { edit }
//! from '@/routes/profile'`), és azt adja a küldésnek (`form.post(store().url)`, `store.url()`, `store.form()`).
//!
//! Két forrás köti a hívást a controllerhez: az `actions` import útja maga a teljes osztálynév (`App/Http/Controllers/
//! ClientController` → `App\Http\Controllers\ClientController`, az export a metódus), és a generált fájl
//! megjegyzése (`@see \App\..\ClientController::store`, `@route '/clients'`, `methods: ["post"]`) — a `routes`
//! importnál csak ez. Ebből dolgozik az űrlap-szerződés (`forms.rs`), a `ziggy` nézet (`mod.rs`: hivatkozott
//! route-nevek) és a hívó-index (`crate::index::PhpWiring`). Ha a generált mappák nincsenek meg, semmi nem változik.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::super::files::ProjectFiles;
use super::routes::{Action, Route};
use super::{Laravel, has_verb};
use crate::core::srcscan::{self, Dialect};
use crate::model::Imports;

/// A JS-források gyökere (a `@/` alias célja a Laravel-projektekben).
const JS_ROOT: &str = "resources/js/";
/// A Wayfinder által generált mappák a JS-gyökér alatt (a `wayfinder` a futásidejű segédkód).
const GENERATED: [&str; 3] = ["actions", "routes", "wayfinder"];
/// A normalizált küldés-cél előtagja az űrlap-küldés `arg` mezőjében.
const ARG_PREFIX: &str = "wayfinder:";
/// A generált függvény segéd-tagjai (`store.url()`, `store.form()`, `store.post()`): nem controller-metódusok.
const HELPERS: [&str; 10] = [
    "url",
    "form",
    "definition",
    "get",
    "post",
    "put",
    "patch",
    "delete",
    "head",
    "options",
];

/// A generált mappa (`resources/js/actions` …), amelyikben az út áll; más út: `None`. Az út `/`-es, a gyökérhez
/// relatív vagy abszolút (a `resources/js/` szegmenstől számít).
pub(crate) fn generated_dir(path: &str) -> Option<String> {
    let at = path
        .match_indices(JS_ROOT)
        .map(|(at, _)| at)
        .find(|&at| at == 0 || path.as_bytes().get(at - 1) == Some(&b'/'))?;
    let rest = &path[at + JS_ROOT.len()..];
    let (dir, _) = rest.split_once('/')?;
    GENERATED
        .contains(&dir)
        .then(|| format!("{}{dir}", &path[..at + JS_ROOT.len()]))
}

/// Wayfinder-projekt-e a gyökér: van generált `actions` / `routes` mappa, és mellette a `wayfinder` segédmappa vagy
/// a `laravel/wayfinder` csomag a `composer.json`-ban. Egy kézzel írt `resources/js/routes` (vue-router) nem az.
pub(crate) fn active(root: &Path) -> bool {
    let js = root.join("resources/js");
    (js.join("actions").is_dir() || js.join("routes").is_dir())
        && (js.join("wayfinder").is_dir()
            || std::fs::read_to_string(root.join("composer.json"))
                .is_ok_and(|text| text.contains("laravel/wayfinder")))
}

/// Melyik generált mappából jön az import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// `@/actions/App/Http/Controllers/X`: az út a controller teljes neve.
    Actions,
    /// `@/routes/clients`: a nevesített route-ok a név-szegmensek szerinti mappában.
    Routes,
}

/// Egy generált függvényre mutató hivatkozás a JS / Vue kódban.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Ref {
    pub kind: Kind,
    /// Az import útja a generált mappán belül (`App/Http/Controllers/ClientController`, `clients`; a `@/routes`: üres).
    pub tail: String,
    /// Default import (`import ClientController from ..`): a tag a metódus; különben a tag maga az export neve.
    pub default: bool,
    /// Az export / a metódus neve (`store`); default importnál hiányozhat (invokálható controller).
    pub member: Option<String>,
}

/// Az import-specifikátor generált mappája és az azon belüli út: `@/actions/App/X` → (`Actions`, `App/X`); a relatív
/// (`../actions/App/X`) és a `paths` alias szerint fájlra feloldott (`resources/js/actions/App/X.ts`) alak is. Más
/// specifikátor: `None`.
fn spec_kind(spec: &str) -> Option<(Kind, &str)> {
    let rest = if let Some(at) = spec.find(JS_ROOT) {
        &spec[at + JS_ROOT.len()..]
    } else if let Some(rest) = spec.strip_prefix("@/").or_else(|| spec.strip_prefix("~/")) {
        rest
    } else {
        let mut rest = spec;
        while let Some(next) = rest.strip_prefix("./").or_else(|| rest.strip_prefix("../")) {
            rest = next;
        }
        if rest.len() == spec.len() {
            return None;
        }
        rest
    };
    let rest = rest
        .strip_suffix(".ts")
        .or_else(|| rest.strip_suffix(".js"))
        .unwrap_or(rest);
    let rest = rest.strip_suffix("/index").unwrap_or(rest);
    let rest = rest.trim_end_matches('/');
    if let Some(tail) = rest.strip_prefix("actions/") {
        return (!tail.is_empty()).then_some((Kind::Actions, tail));
    }
    if rest == "routes" {
        return Some((Kind::Routes, ""));
    }
    rest.strip_prefix("routes/")
        .map(|tail| (Kind::Routes, tail))
}

/// Importál-e a fájl generált Wayfinder-modult (olcsó előszűrő a hívások végigjárása előtt).
pub(crate) fn imports_any(imports: &Imports) -> bool {
    imports.parts().0.iter().any(|(_, full)| {
        let spec = full
            .split_once("::")
            .map_or(full.as_str(), |(spec, _)| spec);
        spec_kind(spec).is_some()
    })
}

/// A gráf feloldott hívás-céljából (`@/actions/..ClientController::store.url`, default importnál
/// `@/actions/..ClientController::ClientController.store`) a hivatkozás; nem Wayfinder-import: `None`.
pub(crate) fn reference(resolved: &str, imports: &Imports) -> Option<Ref> {
    let (spec, path) = resolved.split_once("::").unwrap_or((resolved, ""));
    let (kind, tail) = spec_kind(spec)?;
    let mut members = path.split('.').filter(|part| !part.is_empty());
    let first = members.next();
    // default importnál a feloldott út az alias-szal kezdődik (az import teljes neve maga a specifikátor)
    let default = first.is_none_or(|alias| imports.get(alias) == Some(spec));
    let member = if default { members.next() } else { first };
    Some(Ref {
        kind,
        tail: tail.to_owned(),
        default,
        member: member.map(str::to_owned),
    })
}

/// A küldés forrásbeli céljából (`storeClient().url`, `update.url(id)`, `ClientController.store()`, `store()`) a
/// hivatkozás, a fájl importjai szerint; más alak (literál, `route('x')`, számított kifejezés): `None`.
pub(crate) fn arg_reference(arg: &str, imports: &Imports) -> Option<Ref> {
    let arg = arg.trim();
    let end = arg
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.')))
        .unwrap_or(arg.len());
    let chain = &arg[..end];
    // a lánc után legfeljebb egy hívás és az `.url` olvasása állhat
    let rest = arg[end..].trim();
    if !rest.is_empty() {
        if !rest.starts_with('(') {
            return None;
        }
        let close = srcscan::matching(rest, 0, rest.len(), Dialect::Js)?;
        let after = rest.get(close + 1..)?.trim();
        let url_call = after
            .strip_prefix(".url(")
            .is_some_and(|inner| inner.ends_with(')'));
        if !(after.is_empty() || after == ".url" || url_call) {
            return None;
        }
    }
    let mut parts = chain.split('.').filter(|part| !part.is_empty());
    let alias = parts.next()?;
    let full = imports.get(alias)?;
    let (spec, export) = match full.split_once("::") {
        Some((spec, export)) => (spec, Some(export)),
        None => (full, None),
    };
    let (kind, tail) = spec_kind(spec)?;
    let member = match export {
        Some(export) => Some(export.to_owned()),
        None => parts.next().map(str::to_owned),
    };
    Some(Ref {
        kind,
        tail: tail.to_owned(),
        default: export.is_none(),
        member,
    })
}

impl Ref {
    /// Az export lehetséges nevei a generált fájlban (és a metódus nevei a controllerben): a tag, és a foglalt
    /// szavak miatt `Method` utótaggal exportált név (`deleteMethod`) az utótag nélkül is.
    fn names(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(member) = &self.member {
            out.push(member.clone());
            if let Some(base) = member.strip_suffix("Method").filter(|b| !b.is_empty()) {
                out.push(base.to_owned());
            }
        }
        out
    }

    /// Az invokálható controller default exportja lehet-e: nincs tag, vagy csak egy segéd-tag (`X.url()`).
    fn invokable(&self) -> bool {
        self.default
            && self
                .member
                .as_deref()
                .is_none_or(|member| HELPERS.contains(&member))
    }

    /// Az `actions` import útjából a controller teljes neve (`App\Http\Controllers\ClientController`).
    pub(crate) fn class(&self) -> Option<String> {
        (self.kind == Kind::Actions).then(|| self.tail.replace('/', "\\"))
    }

    /// A controller-metódus lehetséges nevei, a keresés sorrendjében (invokálhatónál a végén `__invoke`).
    pub(crate) fn methods(&self) -> Vec<String> {
        let mut out = self.names();
        if self.invokable() {
            out.push("__invoke".to_owned());
        }
        out
    }

    /// A generált fájl lehetséges útjai a gyökérhez relatívan (`X.ts`, `X/index.ts`, majd ugyanez `.js`-sel).
    pub(crate) fn files(&self) -> Vec<String> {
        let dir = match self.kind {
            Kind::Actions => "actions",
            Kind::Routes => "routes",
        };
        let stem = if self.tail.is_empty() {
            format!("{JS_ROOT}{dir}")
        } else {
            format!("{JS_ROOT}{dir}/{}", self.tail)
        };
        let mut out = Vec::new();
        for ext in ["ts", "js"] {
            if !self.tail.is_empty() {
                out.push(format!("{stem}.{ext}"));
            }
            out.push(format!("{stem}/index.{ext}"));
        }
        out
    }

    /// A normalizált küldés-cél (`wayfinder:actions/App/Http/Controllers/ClientController::store`; default
    /// importnál a tag előtt `*`): az űrlap-küldés `arg` mezőjébe kerül, így a lemezes cache is ezt tárolja.
    pub(crate) fn to_arg(&self) -> String {
        let dir = match self.kind {
            Kind::Actions => "actions",
            Kind::Routes => "routes",
        };
        let mark = if self.default { "*" } else { "" };
        format!(
            "{ARG_PREFIX}{dir}/{}::{mark}{}",
            self.tail,
            self.member.as_deref().unwrap_or("")
        )
    }

    /// A [`Self::to_arg`] párja; más szöveg: `None`.
    pub(crate) fn from_arg(arg: &str) -> Option<Self> {
        let (path, member) = arg.strip_prefix(ARG_PREFIX)?.split_once("::")?;
        let (kind, tail) = match path.strip_prefix("actions/") {
            Some(tail) => (Kind::Actions, tail),
            None => (Kind::Routes, path.strip_prefix("routes/")?),
        };
        let (default, member) = match member.strip_prefix('*') {
            Some(member) => (true, member),
            None => (false, member),
        };
        Some(Self {
            kind,
            tail: tail.to_owned(),
            default,
            member: (!member.is_empty()).then(|| member.to_owned()),
        })
    }
}

/// Egy generált route-függvény: a neve a fájlban, a controller-akció (`@see`), az URI (`@route`) és az igék.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Export {
    pub name: String,
    /// A controller teljes neve vezető `\` nélkül, és a metódus.
    pub class: String,
    pub method: String,
    pub uri: String,
    /// Nagybetűs igék (`GET`, `HEAD`), a generált `methods: [..]` sorrendjében.
    pub verbs: Vec<String>,
}

impl Export {
    /// A küldés igéje, ha a hívás maga nem mondja meg (`form.submit(store())`): az első nem `HEAD` / `OPTIONS` ige.
    pub(crate) fn send_verb(&self) -> String {
        self.verbs
            .iter()
            .find(|verb| !matches!(verb.as_str(), "HEAD" | "OPTIONS"))
            .cloned()
            .unwrap_or_else(|| "POST".to_owned())
    }
}

/// Egy generált fájl route-függvényei és a default export neve.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Generated {
    exports: Vec<Export>,
    default: Option<String>,
}

impl Generated {
    fn by_name(&self, name: &str) -> Option<&Export> {
        self.exports.iter().find(|export| export.name == name)
    }

    /// A hivatkozás exportja: a tag neve szerint, invokálható controllernél a default export.
    pub(crate) fn find(&self, reference: &Ref) -> Option<&Export> {
        let named = reference
            .names()
            .iter()
            .find_map(|name| self.by_name(name.as_str()));
        if named.is_some() {
            return named;
        }
        if reference.invokable() {
            return self.by_name(self.default.as_deref()?);
        }
        None
    }
}

/// Egy generált fájl (`text`: a forrása) route-függvényei: a `const név = (` deklaráció az előtte álló docblock
/// `@see \Osztály::metódus` és `@route '/uri'` sorával, és az utána következő `methods: [..]` igéivel. Docblock
/// nélküli deklaráció (gyűjtő objektum, `index.ts`) kimarad.
pub(crate) fn parse_generated(text: &str) -> Generated {
    static SEE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*\*\s*@see\s+\\?([A-Za-z_][\w\\]*)::(\w+)\s*$").expect("valid regex")
    });
    static ROUTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^\s*\*\s*@route\s+['"]([^'"]*)['"]"#).expect("valid regex"));
    static DECL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:export\s+)?const\s+([A-Za-z_$][\w$]*)\s*=\s*\(").expect("valid regex")
    });
    static METHODS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*methods:\s*\[([^\]]*)\]").expect("valid regex"));
    static DEFAULT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^export\s+default\s+([A-Za-z_$][\w$]*)").expect("valid regex")
    });
    let mut out = Generated::default();
    let mut see: Option<(String, String)> = None;
    let mut uri: Option<String> = None;
    for line in text.lines() {
        if let Some(found) = SEE.captures(line) {
            see = Some((found[1].to_owned(), found[2].to_owned()));
        } else if let Some(found) = ROUTE.captures(line) {
            uri = Some(found[1].to_owned());
        } else if let Some(found) = DECL.captures(line) {
            if let Some((class, method)) = see.take() {
                out.exports.push(Export {
                    name: found[1].to_owned(),
                    class,
                    method,
                    uri: uri.take().unwrap_or_default(),
                    verbs: Vec::new(),
                });
            }
        } else if let Some(found) = METHODS.captures(line) {
            // az igék a legutóbbi deklarációé (`név.definition = { methods: [..], url: .. }`)
            if let Some(last) = out.exports.last_mut().filter(|e| e.verbs.is_empty()) {
                last.verbs = found[1]
                    .split(',')
                    .map(|verb| verb.trim().trim_matches(['"', '\'']).to_ascii_uppercase())
                    .filter(|verb| !verb.is_empty())
                    .collect();
            }
        } else if let Some(found) = DEFAULT.captures(line) {
            out.default = Some(found[1].to_owned());
        }
    }
    out
}

/// A generált fájlok olvasója egy menetre: egy fájl egyszer olvasódik és értelmeződik.
pub(crate) struct Reader<'a> {
    root: &'a Path,
    files: &'a dyn ProjectFiles,
    cache: HashMap<String, Option<Generated>>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(root: &'a Path, files: &'a dyn ProjectFiles) -> Self {
        Self {
            root,
            files,
            cache: HashMap::new(),
        }
    }

    /// A hivatkozás exportja az első létező generált fájlból; nincs ilyen fájl / export: `None`.
    pub(crate) fn export(&mut self, reference: &Ref) -> Option<Export> {
        let (root, files) = (self.root, self.files);
        for rel in reference.files() {
            let parsed = self.cache.entry(rel).or_insert_with_key(|rel| {
                files
                    .read(&root.join(rel))
                    .map(|text| parse_generated(&text))
            });
            if let Some(found) = parsed.as_ref().and_then(|file| file.find(reference)) {
                return Some(found.clone());
            }
        }
        None
    }
}

impl Laravel {
    /// A generált export route-ja a táblában: az URI és az ige szerint (`verb`: a küldés igéje; `None`: az export
    /// bármelyik igéje), ha így nincs, a controller-akció szerint. A táblán kívüli (csomag-) route: `None`.
    pub(super) fn wayfinder_route(&self, export: &Export, verb: Option<&str>) -> Option<&Route> {
        let fits = |route: &Route| match verb {
            Some(verb) => has_verb(&route.verb, verb),
            None => export.verbs.iter().any(|v| has_verb(&route.verb, v)),
        };
        let routes = &self.table.routes;
        let by_uri = routes
            .iter()
            .find(|route| fits(route) && route.uri == export.uri);
        by_uri.or_else(|| {
            routes.iter().find(|route| {
                fits(route)
                    && matches!(&route.action, Action::Controller { class, method }
                        if class.trim_start_matches('\\') == export.class
                            && *method == export.method)
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{MemFiles, call, graph, root};
    use super::*;
    use crate::i18n::Lang;
    use crate::model::{Call, FileGraph};
    use std::path::PathBuf;

    const ACTIONS: &str = "@/actions/App/Http/Controllers/ClientController";

    /// Egy generált route-függvény a Wayfinder alakjában.
    fn generated_fn(
        name: &str,
        export: bool,
        class: &str,
        method: &str,
        uri: &str,
        verbs: &str,
    ) -> String {
        let export = if export { "export " } else { "" };
        format!(
            "/**\n* @see \\{class}::{method}\n* @see app/Http/Controllers/X.php:22\n* @route '{uri}'\n*/\n{export}const {name} = (options?: RouteQueryOptions): RouteDefinition<'get'> => ({{\n    url: {name}.url(options),\n    method: 'get',\n}})\n\n{name}.definition = {{\n    methods: [{verbs}],\n    url: '{uri}',\n}} satisfies RouteDefinition<[{verbs}]>\n\n/**\n* @see \\{class}::{method}\n* @route '{uri}'\n*/\n{name}.url = (options?: RouteQueryOptions) => {{\n    return {name}.definition.url + queryParams(options)\n}}\n\n"
        )
    }

    const CLIENTS: &str = "App\\Http\\Controllers\\ClientController";

    fn client_actions() -> String {
        format!(
            "import {{ queryParams }} from './../../../../wayfinder'\n{}{}{}\nconst ClientController = {{ index, store, update }}\n\nexport default ClientController",
            generated_fn(
                "index",
                true,
                CLIENTS,
                "index",
                "/clients",
                "\"get\",\"head\""
            ),
            generated_fn("store", true, CLIENTS, "store", "/clients", "\"post\""),
            generated_fn(
                "update",
                true,
                CLIENTS,
                "update",
                "/clients/{client}",
                "\"put\""
            ),
        )
    }

    fn imports(list: &[(&str, &str)]) -> Imports {
        let mut map = Imports::default();
        for (alias, full) in list {
            map.insert((*alias).to_owned(), (*full).to_owned());
        }
        map
    }

    #[test]
    fn generated_dirs_are_recognised_under_the_js_root_only() {
        assert_eq!(
            generated_dir("resources/js/actions/App/Http/Controllers/X.ts").as_deref(),
            Some("resources/js/actions")
        );
        assert_eq!(
            generated_dir("/p/resources/js/routes/index.ts").as_deref(),
            Some("/p/resources/js/routes")
        );
        assert_eq!(
            generated_dir("resources/js/wayfinder/index.ts").as_deref(),
            Some("resources/js/wayfinder")
        );
        assert_eq!(generated_dir("resources/js/pages/routes/Index.vue"), None);
        assert_eq!(generated_dir("resources/js/routes.ts"), None);
        assert_eq!(generated_dir("src/routes/index.ts"), None);
    }

    #[test]
    fn the_generated_file_gives_action_uri_and_verbs() {
        let parsed = parse_generated(&client_actions());
        let names: Vec<&str> = parsed.exports.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["index", "store", "update"]);
        let store = &parsed.exports[1];
        assert_eq!(
            (
                store.class.as_str(),
                store.method.as_str(),
                store.uri.as_str()
            ),
            (CLIENTS, "store", "/clients")
        );
        assert_eq!(store.verbs, vec!["POST".to_owned()]);
        assert_eq!(
            parsed.exports[0].verbs,
            vec!["GET".to_owned(), "HEAD".to_owned()]
        );
        assert_eq!(parsed.default.as_deref(), Some("ClientController"));
        assert_eq!(parsed.exports[0].send_verb(), "GET");
    }

    #[test]
    fn an_invokable_default_export_is_found_without_a_member() {
        let text = format!(
            "{}export default PingController",
            generated_fn(
                "PingController",
                false,
                "App\\Http\\Controllers\\PingController",
                "__invoke",
                "/ping",
                "\"post\""
            )
        );
        let parsed = parse_generated(&text);
        let map = imports(&[("Ping", "@/actions/App/Http/Controllers/PingController")]);
        let direct =
            reference("@/actions/App/Http/Controllers/PingController::Ping", &map).unwrap();
        assert!(direct.default && direct.member.is_none());
        assert_eq!(parsed.find(&direct).map(|e| e.uri.as_str()), Some("/ping"));
        assert_eq!(direct.methods(), vec!["__invoke".to_owned()]);
        let url = reference(
            "@/actions/App/Http/Controllers/PingController::Ping.url",
            &map,
        )
        .unwrap();
        assert_eq!(url.methods(), vec!["url".to_owned(), "__invoke".to_owned()]);
        assert_eq!(
            parsed.find(&url).map(|e| e.method.as_str()),
            Some("__invoke")
        );
    }

    #[test]
    fn references_come_from_resolved_targets_and_source_args() {
        let store = format!("{ACTIONS}::store");
        let map = imports(&[
            ("storeClient", store.as_str()),
            ("ClientController", ACTIONS),
            ("edit", "@/routes/profile::edit"),
            ("logout", "@/routes::logout"),
            ("useForm", "@inertiajs/vue3::useForm"),
        ]);
        let named = reference(&format!("{ACTIONS}::store.url"), &map).unwrap();
        assert_eq!(
            named,
            Ref {
                kind: Kind::Actions,
                tail: "App/Http/Controllers/ClientController".to_owned(),
                default: false,
                member: Some("store".to_owned()),
            }
        );
        assert_eq!(named.class().as_deref(), Some(CLIENTS));
        let default = reference(&format!("{ACTIONS}::ClientController.update.form"), &map).unwrap();
        assert!(default.default);
        assert_eq!(default.member.as_deref(), Some("update"));
        let route = reference("@/routes/profile::edit", &map).unwrap();
        assert_eq!((route.kind, route.tail.as_str()), (Kind::Routes, "profile"));
        assert_eq!(route.class(), None);
        assert_eq!(
            route.files(),
            vec![
                "resources/js/routes/profile.ts".to_owned(),
                "resources/js/routes/profile/index.ts".to_owned(),
                "resources/js/routes/profile.js".to_owned(),
                "resources/js/routes/profile/index.js".to_owned(),
            ]
        );
        // a `paths` alias szerint fájlra feloldott cél ugyanaz a hivatkozás
        assert_eq!(
            reference(
                "resources/js/actions/App/Http/Controllers/ClientController.ts::store.url",
                &map
            ),
            Some(named.clone())
        );
        assert_eq!(
            reference("resources/js/routes/profile/index.ts::edit", &map),
            Some(route.clone())
        );
        let top = reference("@/routes::logout", &map).unwrap();
        assert_eq!(top.files()[0], "resources/js/routes/index.ts");
        assert!(reference("@inertiajs/vue3::useForm", &map).is_none());
        assert!(reference("@/components/Button.vue", &map).is_none());
        assert!(imports_any(&map));
        assert!(!imports_any(&imports(&[("x", "@/lib/utils::x")])));

        // a forrásbeli cél alakjai
        for arg in [
            "storeClient().url",
            "storeClient.url()",
            "storeClient(props.client.id).url",
            "storeClient()",
            "storeClient.url({ client: 1 })",
        ] {
            assert_eq!(arg_reference(arg, &map), Some(named.clone()), "{arg}");
        }
        assert_eq!(
            arg_reference("ClientController.update(id).url", &map),
            Some(default.clone())
        );
        assert!(arg_reference("route('clients.store')", &map).is_none());
        assert!(arg_reference("'/clients'", &map).is_none());
        assert!(arg_reference("storeClient().url + '/x'", &map).is_none());
        assert!(arg_reference("useForm()", &map).is_none());

        // a normalizált alak oda-vissza
        for reference in [&named, &default, &route, &top] {
            assert_eq!(Ref::from_arg(&reference.to_arg()).as_ref(), Some(reference));
        }
        assert!(Ref::from_arg("route('x')").is_none());
    }

    const ROUTES: &str = "<?php\nRoute::get('clients', [ClientController::class, 'index'])->name('clients.index');\nRoute::post('clients', [ClientController::class, 'store'])->name('clients.store');\nRoute::put('clients/{client}', [ClientController::class, 'update'])->name('clients.update');\nRoute::get('profile', [ProfileController::class, 'edit'])->name('profile.edit');\n";

    const CONTROLLER: &str = "<?php\nnamespace App\\Http\\Controllers;\n\nclass ClientController\n{\n    public function store(Request $request)\n    {\n        $request->validate(['name' => 'required', 'email' => 'required']);\n    }\n\n    public function update(Request $request)\n    {\n        $request->validate(['name' => 'required']);\n    }\n}\n";

    const DIALOG: &str = "<script setup lang=\"ts\">\nimport { useForm } from '@inertiajs/vue3';\nimport { store as storeClient, update as updateClient } from '@/actions/App/Http/Controllers/ClientController';\nimport { store as login } from '@/routes/login';\n\nconst form = useForm({ name: '', phone: '' });\n\nfunction submit() {\n    form.put(updateClient(props.client.id).url, options);\n    form.post(storeClient().url, options);\n    form.submit(storeClient());\n    form.post(login.url());\n}\n</script>\n";

    const DIALOG_REL: &str = "resources/js/components/ClientFormDialog.vue";

    const PHP_IMPORTS: &[(&str, &str)] = &[
        ("ClientController", CLIENTS),
        (
            "ProfileController",
            "App\\Http\\Controllers\\ProfileController",
        ),
    ];

    fn line_of(text: &str, needle: &str) -> u32 {
        let index = text.lines().position(|line| line.contains(needle)).unwrap();
        u32::try_from(index).unwrap() + 1
    }

    fn in_submit(mut call: Call) -> Call {
        call.caller = Some("submit".into());
        call.container = Some("ClientFormDialog".into());
        call
    }

    fn dialog_graph() -> FileGraph {
        let send = |needle: &str, verb: &str| {
            in_submit(call(
                "method_call",
                &format!("form.{verb}"),
                Some(&format!("@inertiajs/vue3::useForm().{verb}")),
                "inertia",
                line_of(DIALOG, needle),
            ))
        };
        let wf = |needle: &str, target: &str, resolved: &str| {
            in_submit(call(
                "func_call",
                target,
                Some(resolved),
                "package_use",
                line_of(DIALOG, needle),
            ))
        };
        graph(
            &format!("/p/{DIALOG_REL}"),
            Some(DIALOG_REL),
            &[
                ("useForm", "@inertiajs/vue3::useForm"),
                (
                    "storeClient",
                    "@/actions/App/Http/Controllers/ClientController::store",
                ),
                (
                    "updateClient",
                    "@/actions/App/Http/Controllers/ClientController::update",
                ),
                ("login", "@/routes/login::store"),
            ],
            vec![
                call(
                    "func_call",
                    "useForm",
                    Some("@inertiajs/vue3::useForm"),
                    "inertia",
                    line_of(DIALOG, "const form"),
                ),
                send("form.put(", "put"),
                wf("form.put(", "updateClient", &format!("{ACTIONS}::update")),
                send("form.post(storeClient", "post"),
                wf(
                    "form.post(storeClient",
                    "storeClient",
                    &format!("{ACTIONS}::store"),
                ),
                send("form.submit(", "submit"),
                wf("form.submit(", "storeClient", &format!("{ACTIONS}::store")),
                send("form.post(login", "post"),
                wf("form.post(login", "login.url", "@/routes/login::store.url"),
            ],
        )
    }

    /// A Wayfinder-fixture: route-fájl, controller, a generált `actions` / `routes` fájlok és a küldő komponens.
    fn project(references: bool) -> Laravel {
        let actions = client_actions();
        let login = generated_fn(
            "store",
            true,
            "Laravel\\Fortify\\Http\\Controllers\\AuthenticatedSessionController",
            "store",
            "/login",
            "\"post\"",
        );
        let mem = MemFiles::new(&[
            ("routes/web.php", ROUTES),
            ("app/Http/Controllers/ClientController.php", CONTROLLER),
            (
                "resources/js/actions/App/Http/Controllers/ClientController.ts",
                actions.as_str(),
            ),
            ("resources/js/routes/login/index.ts", login.as_str()),
            (DIALOG_REL, DIALOG),
        ]);
        let web = graph("/p/routes/web.php", None, PHP_IMPORTS, Vec::new());
        let dialog = dialog_graph();
        let paths: Vec<PathBuf> = vec![root().join("routes/web.php"), root().join(DIALOG_REL)];
        let graphs = [(paths[0].as_path(), &web), (paths[1].as_path(), &dialog)];
        let mut laravel = Laravel::new(&root());
        laravel.scan(graphs.iter().copied(), &mem, references);
        laravel.scan_forms(graphs.iter().copied(), &mem);
        laravel
    }

    #[test]
    fn form_sends_resolve_through_the_generated_functions() {
        let laravel = project(false);
        let forms = &laravel.forms.items;
        let seen: Vec<(String, String, String)> = forms
            .iter()
            .map(|form| (form.verb.clone(), form.uri.clone(), form.action()))
            .collect();
        let action = |method: &str| format!("{CLIENTS}@{method}");
        assert_eq!(
            seen,
            vec![
                (
                    "PUT".to_owned(),
                    "/clients/{client}".to_owned(),
                    action("update")
                ),
                ("POST".to_owned(), "/clients".to_owned(), action("store")),
                // `form.submit(store())`: az ige a generált függvényé
                ("POST".to_owned(), "/clients".to_owned(), action("store")),
                // csomag-route (nincs a táblában): az URI a generált fájlból
                ("POST".to_owned(), "/login".to_owned(), String::new()),
            ]
        );
        // a validáció összevetése a feloldott akcióval megy
        assert_eq!(forms[1].unvalidated, vec!["phone".to_owned()]);
        assert_eq!(forms[1].missing_required, vec!["email".to_owned()]);
        let lines = laravel.form_view_lines(&[DIALOG_REL.to_owned()], Lang::En);
        assert!(
            lines.iter().all(|line| !line.contains("dynamic URL")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("POST /login · ? not in the route table")),
            "{lines:?}"
        );
    }

    #[test]
    fn generated_functions_count_as_route_references() {
        let laravel = project(true);
        let lines = laravel.view_lines(&[DIALOG_REL.to_owned()], Lang::En);
        // a `clients.store` és a `clients.update` hivatkozott; a csomag-route (login) nincs a táblában
        assert_eq!(
            lines,
            vec!["routes: 4 named, 2 referenced from JS".to_owned()]
        );
    }

    #[test]
    fn without_the_generated_files_the_send_stays_dynamic() {
        let mem = MemFiles::new(&[("routes/web.php", ROUTES), (DIALOG_REL, DIALOG)]);
        let web = graph("/p/routes/web.php", None, PHP_IMPORTS, Vec::new());
        let dialog = dialog_graph();
        let paths: Vec<PathBuf> = vec![root().join("routes/web.php"), root().join(DIALOG_REL)];
        let graphs = [(paths[0].as_path(), &web), (paths[1].as_path(), &dialog)];
        let mut laravel = Laravel::new(&root());
        laravel.scan(graphs.iter().copied(), &mem, true);
        laravel.scan_forms(graphs.iter().copied(), &mem);
        assert!(
            laravel
                .forms
                .items
                .iter()
                .all(|form| form.action().is_empty())
        );
        assert_eq!(
            laravel.view_lines(&[DIALOG_REL.to_owned()], Lang::En),
            vec!["routes: 4 named, 0 referenced from JS".to_owned()]
        );
    }
}
