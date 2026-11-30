//! Űrlap-szerződés: az Inertia `useForm({..})` mezői ↔ a küldés célja (route) ↔ a controller-akció validációja.
//! A Vue / JS oldalon a `const form = useForm({..})` objektum-literáljának felső szintű kulcsai és a
//! `form.post|put|patch|delete(<cél>)` küldések (a forrásból — a szűkített gráfban nincs argumentum); a cél
//! `route('név')`, `'/uri'` literál vagy a Wayfinder generált függvénye (`store().url`, `store.url()` — `wayfinder.rs`).
//! A PHP oldalon a controller-metódus FormRequest-paramétere és inline
//! validációi (`rules.rs`). Az összevetés: `unvalidated` (küldött, de nincs szabálya) és `missing_required`
//! (kötelező szabály, amit az űrlap nem küld). Kimenetek: az outline `form:` sora a küldő függvény alatt és a
//! controller-akció alatt, a json `form` mezője és a `forms` nézet.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::super::files::ProjectFiles;
use super::super::inertia::render::{literal, source_args_named};
use super::cache::MethodInfo;
use super::routes::{Action, Route, short_class, strip_comments};
use super::rules::{self, Validation};
use super::{Laravel, has_verb, wayfinder};
use crate::core::diag::Diagnostics;
use crate::core::srcscan::{self, Dialect};
use crate::i18n::Lang;
use crate::model::{Call, FileGraph, Imports};
use std::path::Path;

/// A JS-oldali szöveg zárójel-párja (a backtick is string).
fn matching(text: &str, open: usize, to: usize) -> Option<usize> {
    srcscan::matching(text, open, to, Dialect::Js)
}

/// A JS-oldali szöveg darabjai a legfelső szintű `sep` mentén (a backtick is string).
fn split_top<'a>(text: &'a str, sep: &str) -> Vec<&'a str> {
    srcscan::split_top(text, sep, Dialect::Js)
}

/// A `useForm` hívás feloldott neve a gráfban.
pub(super) const USE_FORM: &str = "@inertiajs/vue3::useForm";
/// A `form.submit(store())` küldés ige-jelölője: az igét a Wayfinder generált függvénye adja (a feloldáskor).
pub(super) const SUBMIT: &str = "*";
/// Egy csoportban legfeljebb ennyi név (a többi `+N`).
const MAX_NAMES: usize = 5;
/// A controller-akció `form:` sorában legfeljebb ennyi page-fájl (a többi `+N`).
const MAX_FORMS: usize = 3;
/// A page-fájl rövid alakjának levágott előtagja.
const JS_ROOT: &str = "resources/js/";

/// Egy ellenőrzött űrlap-küldés.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    /// A küldő fájl a gyökérhez relatívan, a küldő hívás sora, célja (`form.post`), függvénye és konténere.
    pub file: String,
    pub line: u32,
    pub target: String,
    pub caller: Option<String>,
    pub container: Option<String>,
    /// A küldés igéje (`POST`) és a route uri-ja.
    pub verb: String,
    pub uri: String,
    /// A controller teljes neve és a metódus.
    pub class: String,
    pub method: String,
    /// Az űrlap mezői (a `useForm` literáljának felső szintű kulcsai).
    pub fields: Vec<String>,
    /// A szabályok felső szintű kulcsai; üres és `validated == false`: nincs szabály-forrás.
    pub rules: Vec<String>,
    pub validated: bool,
    pub unvalidated: Vec<String>,
    pub missing_required: Vec<String>,
}

impl Form {
    /// `Teljes\Névtér\FooController@store` (a json-hoz).
    pub(crate) fn action(&self) -> String {
        if self.is_dynamic() {
            return String::new();
        }
        format!("{}@{}", self.class, self.method)
    }

    fn mismatched(&self) -> bool {
        !self.unvalidated.is_empty() || !self.missing_required.is_empty()
    }

    /// Számított cél (`form.post(path.value)`): nincs route, így nincs összevetés sem.
    fn is_dynamic(&self) -> bool {
        self.class.is_empty()
    }

    /// Literál célú, de a route-táblán kívüli küldés (csomag-route, a keretrendszer saját route-ja): `POST /x`.
    fn is_unrouted(&self) -> bool {
        self.is_dynamic() && !self.uri.is_empty()
    }

    /// A dinamikus űrlap sora: `POST ? route unknown (dynamic URL) · 4 fields`; a route-táblán kívüli célnál
    /// `POST /x · ? not in the route table · 4 fields`.
    fn dynamic_parts(&self, lang: Lang) -> Vec<String> {
        let (head, why) = if self.is_unrouted() {
            (
                format!("{} {}", self.verb, self.uri),
                lang.pick("? not in the route table", "? nincs a route-táblában"),
            )
        } else {
            (
                self.verb.clone(),
                lang.pick(
                    "? route unknown (dynamic URL)",
                    "? route ismeretlen (dinamikus URL)",
                ),
            )
        };
        vec![
            head,
            why.to_owned(),
            format!("{} {}", self.fields.len(), lang.pick("fields", "mező")),
        ]
    }

    /// A kimenet tagjai a cél után: a figyelmeztetések (`prefix` + szöveg), nincs szabálynál a jelzés, tisztánál
    /// a mezőszám.
    fn findings(&self, lang: Lang, prefix: &str) -> Vec<String> {
        if !self.validated {
            return vec![
                lang.pick("no validation found", "nincs validáció")
                    .to_owned(),
            ];
        }
        let mut out = Vec::new();
        if !self.unvalidated.is_empty() {
            out.push(format!(
                "{prefix}{} {}",
                lang.pick("unvalidated:", "validálatlan:"),
                names(&self.unvalidated)
            ));
        }
        if !self.missing_required.is_empty() {
            out.push(format!(
                "{prefix}{} {}",
                lang.pick("required not sent:", "kötelező, de nem küldi:"),
                names(&self.missing_required)
            ));
        }
        if out.is_empty() {
            out.push(format!(
                "{} {} ✓",
                self.fields.len(),
                lang.pick("fields", "mező")
            ));
        }
        out
    }

    /// Az outline sora a küldő függvény alatt: `form: POST /register · RegisteredUserController@store · 4 fields ✓`.
    fn line_text(&self, lang: Lang) -> String {
        if self.is_dynamic() {
            return format!("form: {}", self.dynamic_parts(lang).join(" · "));
        }
        let mut parts = vec![format!("{} {}", self.verb, self.uri), self.short_action()];
        parts.extend(self.findings(lang, "⚠ "));
        format!("form: {}", parts.join(" · "))
    }

    fn short_action(&self) -> String {
        format!("{}@{}", short_class(&self.class), self.method)
    }
}

/// A küldés célja számított-e (nem `route('név')` és nem `'/uri'` literál): ilyenkor a route nem ismert.
fn is_dynamic_target(arg: &str) -> bool {
    let arg = arg.trim();
    if arg.is_empty() {
        return false;
    }
    if let Some(inner) = arg
        .strip_prefix("route(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return split_top(inner, ",")
            .first()
            .is_none_or(|name| literal(name).is_none());
    }
    literal(arg).is_none()
}

/// Legfeljebb `MAX_NAMES` név, a többi `, +N`.
fn names(list: &[String]) -> String {
    let mut text = list
        .iter()
        .take(MAX_NAMES)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if list.len() > MAX_NAMES {
        text.push_str(&format!(", +{}", list.len() - MAX_NAMES));
    }
    text
}

/// A küldő fájl rövid alakja: a `resources/js/` nélkül (`Pages/Auth/Register.vue`).
fn short_file(file: &str) -> &str {
    file.strip_prefix(JS_ROOT).unwrap_or(file)
}

/// Egy `useForm` küldés a JS / Vue fájlban (még a route-ra feloldás előtt).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Site {
    pub file: String,
    pub line: u32,
    pub target: String,
    pub caller: Option<String>,
    pub container: Option<String>,
    /// `POST` / `PUT` / `PATCH` / `DELETE`; `form.submit(..)`-nél a [`SUBMIT`] jelölő.
    pub verb: &'static str,
    pub fields: Vec<String>,
    /// A küldés első argumentuma (a cél): `route('register')` / `'/register'` / bármi más; a Wayfinder generált
    /// függvényénél a normalizált alak (`wayfinder:actions/App/..::store`, lásd `wayfinder::Ref::to_arg`).
    pub arg: String,
}

/// A fájl `useForm` küldései. `text`: a fájl forrása; `calls`: a gráf hívásai (a `useForm` hívás a `resolved`-ből).
/// Nem literál objektumú (`useForm(data)`, spread, számított kulcs) űrlap kimarad. Az importok nélkül a Wayfinder
/// célok nyersen maradnak (lásd [`extract_in`]).
#[cfg(test)]
pub(super) fn extract(rel: &str, text: &str, calls: &[Call]) -> Vec<Site> {
    extract_with(rel, text, calls, None)
}

/// A fájl `useForm` küldései a gráfjából; a Wayfinder generált függvényére mutató cél (`store().url`) a fájl
/// importjai szerint normalizálva kerül az `arg`-ba.
pub(super) fn extract_in(rel: &str, text: &str, graph: &FileGraph) -> Vec<Site> {
    extract_with(rel, text, &graph.calls, Some(&graph.imports))
}

fn extract_with(rel: &str, text: &str, calls: &[Call], imports: Option<&Imports>) -> Vec<Site> {
    static DECL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:await\s+)?useForm\b")
            .expect("valid regex")
    });
    let decls: Vec<(u32, String, Vec<String>)> = calls
        .iter()
        .filter(|call| call.resolved.as_deref() == Some(USE_FORM))
        .filter_map(|call| {
            let index = usize::try_from(call.line).ok()?.checked_sub(1)?;
            let var = DECL.captures(text.lines().nth(index)?)?[1].to_owned();
            let args = source_args_named(text, call.line, "useform", Dialect::Js)?;
            // `useForm('rememberKey', {..})`: az objektum a második argumentum
            let object = match args.as_slice() {
                [key, object, ..] if literal(key).is_some() => object,
                [object, ..] => object,
                [] => return None,
            };
            let keys = sent_keys(text, &var, object_keys(object)?)?;
            Some((call.line, var, keys))
        })
        .collect();
    if decls.is_empty() {
        return Vec::new();
    }
    let mut sites: Vec<Site> = Vec::new();
    for call in calls {
        // a scriptben a `resolved` jelöli; a template-ben (`@submit.prevent="form.patch(..)"`) nincs típus, ott a
        // változó neve köti a deklarációhoz
        if call
            .resolved
            .as_deref()
            .is_some_and(|resolved| !resolved.starts_with("@inertiajs/vue3::useForm()."))
        {
            continue;
        }
        let (var, method) = match call.target.rsplit_once('.') {
            Some((var, method)) => (var.to_owned(), method),
            // láncolt küldés: `form.transform(..).post(..)` — a hívás célja csak `post`
            None => match chained_var(text, call.line, &decls) {
                Some(var) => (var, call.target.as_str()),
                None => continue,
            },
        };
        let var = var.as_str();
        let verb = match method {
            "post" => "POST",
            "put" => "PUT",
            "patch" => "PATCH",
            "delete" => "DELETE",
            // `form.submit(store())`: csak Wayfinder céllal (lent), az ige a generált függvényé
            "submit" => SUBMIT,
            _ => continue,
        };
        // a küldés a hozzá legközelebbi, előtte álló azonos nevű deklarációé; a script előtti template-ben az
        // utolsó azonos nevűé; mező nélküli űrlapnál (`useForm({})`) nincs mit ellenőrizni
        let Some(decl) = decls
            .iter()
            .rfind(|decl| decl.1 == var && decl.0 <= call.line)
            .or_else(|| decls.iter().rfind(|decl| decl.1 == var))
            .filter(|decl| !decl.2.is_empty())
        else {
            continue;
        };
        let Some(arg) = source_args_named(
            text,
            call.line,
            &call.target.to_ascii_lowercase(),
            Dialect::Js,
        )
        .and_then(|args| args.into_iter().next()) else {
            continue;
        };
        let generated = imports.and_then(|imports| wayfinder::arg_reference(&arg, imports));
        if verb == SUBMIT && generated.is_none() {
            continue;
        }
        let arg = generated.map_or(arg, |reference| reference.to_arg());
        if sites
            .iter()
            .any(|site| site.line == call.line && site.target == call.target)
        {
            continue;
        }
        sites.push(Site {
            file: rel.to_owned(),
            line: call.line,
            target: call.target.clone(),
            caller: call.caller.clone(),
            container: call.container.clone(),
            verb,
            fields: decl.2.clone(),
            arg,
        });
    }
    sites
}

/// Láncolt küldés (`form.transform(..).post(..)`) űrlap-változója: a küldő sor (és a három előtte álló) utolsó
/// `<változó>.transform(` előfordulása, ha a változó `useForm` deklaráció.
fn chained_var(text: &str, line: u32, decls: &[(u32, String, Vec<String>)]) -> Option<String> {
    static TRANSFORM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([A-Za-z_$][\w$]*)\s*\.\s*transform\s*\(").expect("valid regex")
    });
    let end = usize::try_from(line).ok()?;
    let window: Vec<&str> = text
        .lines()
        .skip(end.saturating_sub(4))
        .take(end.min(4))
        .collect();
    let window = format!("{}\n{}", window.join("\n"), chain_text(text, line));
    TRANSFORM
        .captures_iter(&window)
        .map(|found| found[1].to_owned())
        .filter(|var| decls.iter().any(|decl| decl.1 == *var))
        .last()
}

/// A `line`. sorban kezdődő hívás-lánc szövege (`form⏎.transform(..)⏎.post(..)`): a láncolt hívás sora a lánc
/// kezdősora, a `.transform(` és a küldés a későbbi sorokban áll.
fn chain_text(text: &str, line: u32) -> &str {
    let Some(skip) = usize::try_from(line).ok().and_then(|l| l.checked_sub(1)) else {
        return "";
    };
    let start = if skip == 0 {
        0
    } else {
        match text.match_indices('\n').nth(skip - 1) {
            Some((at, _)) => at + 1,
            None => return "",
        }
    };
    let end = srcscan::chain_end(text, start, Dialect::Js, 4_000).max(start);
    &text[start..end]
}

/// Egy objektum-literál felső szintű kulcsai: `{ name: '', 'e-mail': '', password }`; ha az argumentum nem
/// literál, vagy egy elem spread / számított kulcs: `None`.
pub(super) fn object_keys(arg: &str) -> Option<Vec<String>> {
    let (keys, spread) = object_entries(arg)?;
    (!spread).then_some(keys)
}

/// Egy objektum-literál felső szintű kulcsai és hogy volt-e benne spread (`...data`); nem literál / számított kulcs:
/// `None`.
fn object_entries(arg: &str) -> Option<(Vec<String>, bool)> {
    let inner = arg.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut keys = Vec::new();
    let mut spread = false;
    for entry in split_top(inner, ",") {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.starts_with("...") {
            spread = true;
            continue;
        }
        let head = split_top(entry, ":")[0].trim();
        let key = match head.chars().next()? {
            '\'' | '"' => literal(head)?,
            _ if head
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$') =>
            {
                head.to_owned()
            }
            _ => return None,
        };
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Some((keys, spread))
}

/// Az űrlap-változó neve a `useForm` hívás előtti szövegből: `const form = useForm(` → `form`.
pub(super) fn declared_var(before: &str) -> Option<String> {
    static DECL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:await\s+)?$")
            .expect("valid regex")
    });
    DECL.captures(before).map(|found| found[1].to_owned())
}

/// A ténylegesen küldött kulcsok: ha az űrlapra van `<var>.transform(<függvény>)`, a függvény által visszaadott
/// objektum kulcsai (spreadnél — `...data` — a deklarált mezők is); nem értelmezhető transformnál `None` (az űrlap
/// kimarad, mint a nem literál). Transform nélkül a deklarált mezők.
pub(super) fn sent_keys(text: &str, var: &str, declared: Vec<String>) -> Option<Vec<String>> {
    let needle = format!("{var}.transform(");
    let found = text.match_indices(&needle).map(|(at, _)| at).find(|&at| {
        !text
            .get(..at)
            .and_then(|before| before.chars().next_back())
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
    });
    let Some(at) = found else {
        return Some(declared);
    };
    let open = at + needle.len() - 1;
    let close = matching(text, open, text.len())?;
    let object = returned_object(text.get(open + 1..close)?)?;
    let (keys, spread) = object_entries(object)?;
    if !spread {
        return Some(keys);
    }
    let mut all = declared;
    for key in keys {
        if !all.contains(&key) {
            all.push(key);
        }
    }
    Some(all)
}

/// A transform-függvény által visszaadott objektum-literál szövege: `(d) => ({ .. })`, `d => { return { .. }; }`,
/// `function (d) { return { .. } }`; más alak: `None`.
fn returned_object(function: &str) -> Option<&str> {
    let body = match function.find("=>") {
        Some(arrow) => function.get(arrow + 2..)?.trim(),
        None => function.trim(),
    };
    if body.starts_with('(') {
        let close = matching(body, 0, body.len())?;
        let inner = body.get(1..close)?.trim();
        return inner.starts_with('{').then_some(inner);
    }
    let rest = body
        .get(body.find("return")? + "return".len()..)?
        .trim_start();
    let close = matching(rest, 0, rest.len()).filter(|_| rest.starts_with('{'))?;
    rest.get(..=close)
}

/// A `composer.json` `autoload` / `autoload-dev` PSR-4 leképezése: (előtag `\\`-rel a végén, mappa `/` nélkül).
pub(super) fn composer_psr4(
    root: &std::path::Path,
    files: &dyn ProjectFiles,
) -> Vec<(String, String)> {
    let Some(text) = files.read(&root.join("composer.json")) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for section in ["autoload", "autoload-dev"] {
        let Some(map) = json
            .get(section)
            .and_then(|autoload| autoload.get("psr-4"))
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        for (prefix, dirs) in map {
            let dirs: Vec<&str> = match dirs {
                serde_json::Value::String(dir) => vec![dir.as_str()],
                serde_json::Value::Array(list) => {
                    list.iter().filter_map(serde_json::Value::as_str).collect()
                }
                _ => Vec::new(),
            };
            for dir in dirs {
                let dir = dir.trim_start_matches("./").trim_end_matches('/');
                if !prefix.is_empty() && !dir.is_empty() {
                    out.push((prefix.clone(), dir.to_owned()));
                }
            }
        }
    }
    out
}

/// Egy route uri-ja illeszkedik-e az URL szegmenseire (`{param}` bármely szegmenst elfogad).
fn uri_matches(uri: &str, segments: &[&str]) -> bool {
    let route: Vec<&str> = uri.trim_matches('/').split('/').collect();
    route.len() == segments.len()
        && route
            .iter()
            .zip(segments)
            .all(|(r, u)| r == u || (r.starts_with('{') && r.ends_with('}')))
}

/// Az összevetés: (validálatlan mezők, kötelező, de nem küldött kulcsok).
pub(super) fn compare(fields: &[String], validation: &Validation) -> (Vec<String>, Vec<String>) {
    let unvalidated = fields
        .iter()
        .filter(|field| {
            let field = field.as_str();
            !matches!(field, "_method" | "_token")
                && !validation.rules.contains_key(field)
                && !validation.reads.contains(field)
                && !field.strip_suffix("_confirmation").is_some_and(|base| {
                    validation
                        .rules
                        .get(base)
                        .is_some_and(|flags| flags.confirmed)
                })
        })
        .cloned()
        .collect();
    let missing = validation
        .rules
        .iter()
        .filter(|(key, flags)| {
            flags.required
                && !flags.sometimes
                && !flags.nullable
                && !fields.iter().any(|field| field == *key)
        })
        .map(|(key, _)| key.clone())
        .collect();
    (unvalidated, missing)
}

/// Egy controller-osztály szövegéből a metódus validációs infója; `None`: nincs ilyen metódus / törzs.
fn method_info(text: &str, method: &str) -> Option<MethodInfo> {
    let clean = strip_comments(text);
    let (params, body) = rules::method_parts(&clean, method)?;
    let (imports, namespace) = rules::imports_of(&clean);
    let types = rules::param_types(&params)
        .iter()
        .filter_map(|ty| rules::qualify(ty, &imports, namespace.as_deref()))
        .collect();
    Some(MethodInfo {
        validation: rules::body_validation(&body),
        types,
    })
}

/// A PHP-fájl osztályai (teljes név → a fájl útja).
fn register_classes(classes: &mut HashMap<String, String>, rel: &str, graph: &FileGraph) {
    if let Some(namespace) = graph.namespace.as_deref() {
        for container in &graph.containers {
            classes.insert(
                format!("{}\\{}", namespace.trim_matches('\\'), container.name),
                rel.to_owned(),
            );
        }
    }
}

impl Laravel {
    /// Az űrlap-küldések ellenőrzése a projektre (a `scan` után, a route-táblával): a JS / Vue fájlok `useForm`
    /// küldései a route-ra, a controller-akcióra és a validációjára oldva. Ami nem oldható fel (dinamikus cél,
    /// closure-route, ismeretlen controller / metódus), kimarad.
    pub(crate) fn scan_forms<'g>(
        &mut self,
        graphs: impl IntoIterator<Item = (&'g Path, &'g FileGraph)>,
        files: &dyn ProjectFiles,
    ) {
        self.forms.items.clear();
        self.forms.diagnostics.clear();
        if self.table.routes.is_empty() {
            return;
        }
        let mut classes: HashMap<String, String> = HashMap::new();
        let mut sites: Vec<Site> = Vec::new();
        for (path, graph) in graphs {
            let Some(rel) = self.relative_path(path) else {
                continue;
            };
            if rel.ends_with(".php") {
                register_classes(&mut classes, &rel, graph);
            } else if graph.module.is_some()
                && graph
                    .calls
                    .iter()
                    .any(|call| call.resolved.as_deref() == Some(USE_FORM))
                && let Some(text) = files.read(path)
            {
                sites.extend(extract_in(&rel, &text, graph));
            }
        }
        self.resolve_forms(&classes, sites, files);
    }

    /// Célzott változat kész küldésekkel (a `js_sites` cache-elt eredménye): a `graphs` csak a lekérdezett
    /// PHP-fájlok. Ugyanazt adja, mint a `scan_forms_for` a küldő fájlok gráfjaival.
    pub(crate) fn scan_forms_with_sites<'g>(
        &mut self,
        graphs: impl IntoIterator<Item = (&'g Path, &'g FileGraph)>,
        sites: Vec<Site>,
        files: &dyn ProjectFiles,
    ) {
        self.forms.psr4 = composer_psr4(&self.root, files);
        self.forms.items.clear();
        self.forms.diagnostics.clear();
        if self.table.routes.is_empty() {
            return;
        }
        let mut classes: HashMap<String, String> = HashMap::new();
        for (path, graph) in graphs {
            if let Some(rel) = self.relative_path(path).filter(|rel| rel.ends_with(".php")) {
                register_classes(&mut classes, &rel, graph);
            }
        }
        self.resolve_forms(&classes, sites, files);
    }

    /// A küldések a route-ra, a controller-akcióra és a validációra oldva.
    fn resolve_forms(
        &mut self,
        classes: &HashMap<String, String>,
        sites: Vec<Site>,
        files: &dyn ProjectFiles,
    ) {
        let mut cache: HashMap<(String, String), Option<Validation>> = HashMap::new();
        let mut forms = Vec::new();
        let mut diagnostics = Diagnostics::default();
        let root = self.root.clone();
        let mut generated = wayfinder::Reader::new(&root, files);
        for site in sites {
            // a Wayfinder generált függvénye: a controller-akció, az URI és az igék a generált fájlból
            let export = wayfinder::Ref::from_arg(&site.arg)
                .and_then(|reference| generated.export(&reference));
            let sent = (site.verb != SUBMIT).then_some(site.verb);
            let verb = match (sent, &export) {
                (Some(verb), _) => verb.to_owned(),
                (None, Some(export)) => export.send_verb(),
                // `submit` a generált fájl nélkül: nincs ige, a küldés kimarad
                (None, None) => continue,
            };
            let route = match &export {
                Some(export) => self.wayfinder_route(export, sent),
                None => self.form_route(&site.arg, site.verb),
            };
            let Some(route) = route else {
                // számított cél (`form.post(path.value)`): az űrlap megmarad, route nélkül (üres uri); a route-táblán
                // kívüli literál cél (csomag-route, Fortify) szintén: a cél szövegével, hogy a nézet kimutassa — a
                // generált függvénynél az URI a generált fájlból
                let uri = if let Some(export) = &export {
                    export.uri.clone()
                } else if is_dynamic_target(&site.arg) {
                    String::new()
                } else {
                    literal(&site.arg).unwrap_or_else(|| site.arg.trim().to_owned())
                };
                forms.push(Form {
                    file: site.file,
                    line: site.line,
                    target: site.target,
                    caller: site.caller,
                    container: site.container,
                    verb,
                    uri,
                    class: String::new(),
                    method: String::new(),
                    fields: site.fields,
                    rules: Vec::new(),
                    validated: false,
                    unvalidated: Vec::new(),
                    missing_required: Vec::new(),
                });
                continue;
            };
            let Action::Controller { class, method } = &route.action else {
                diagnostics.push(
                    "form-no-controller",
                    (
                        "the route is not a controller action (closure, view, redirect or page)",
                        "a route nem controller-akció (closure, view, redirect vagy oldal)",
                    ),
                    &site.file,
                    site.line,
                );
                continue;
            };
            let validation = cache
                .entry((class.clone(), method.clone()))
                .or_insert_with(|| self.validation_of(class, method, classes, files))
                .clone();
            let Some(validation) = validation else {
                diagnostics.push(
                    "form-unknown-controller",
                    (
                        "the controller or its method was not found",
                        "a controller vagy a metódusa nem található",
                    ),
                    &site.file,
                    site.line,
                );
                continue;
            };
            let (unvalidated, missing_required) = if validation.found {
                compare(&site.fields, &validation)
            } else {
                (Vec::new(), Vec::new())
            };
            forms.push(Form {
                file: site.file,
                line: site.line,
                target: site.target,
                caller: site.caller,
                container: site.container,
                verb,
                uri: route.uri.clone(),
                class: class.clone(),
                method: method.clone(),
                fields: site.fields,
                rules: validation.rules.keys().cloned().collect(),
                validated: validation.found,
                unvalidated,
                missing_required,
            });
        }
        self.forms.items = forms;
        self.forms.diagnostics = diagnostics;
    }

    /// Célzott változat: a `graphs` csak a (JS / Vue) küldő fájlok és a lekérdezett PHP-fájlok; a controller és a
    /// FormRequest forrása a `composer.json` PSR-4 leképezéséből (és az `App\` → `app/` alapból) jön, nem a
    /// projekt-gráfból. Ugyanazokat a `form:` sorokat adja, mint a teljes `scan_forms`.
    pub(crate) fn scan_forms_for<'g>(
        &mut self,
        graphs: impl IntoIterator<Item = (&'g Path, &'g FileGraph)>,
        files: &dyn ProjectFiles,
    ) {
        self.forms.psr4 = composer_psr4(&self.root, files);
        self.scan_forms(graphs, files);
    }

    /// A küldés célja a route-táblában: `route('név')` (a küldés igéjével egyező route) vagy `'/uri'` literál
    /// (`{param}` bármely szegmens); más cél (sablon-literál, változó): `None`.
    fn form_route(&self, arg: &str, verb: &str) -> Option<&Route> {
        let arg = arg.trim();
        if let Some(inner) = arg
            .strip_prefix("route(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            let name = literal(split_top(inner, ",").first()?)?;
            let route = &self.table.routes[*self.table.by_name.get(&name)?];
            let route = self.for_verb(route, verb);
            return has_verb(&route.verb, verb).then_some(route);
        }
        let url = literal(arg)?;
        let path = url.split(['?', '#']).next()?;
        if !path.starts_with('/') {
            return None;
        }
        let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
        let candidates = || {
            self.table
                .routes
                .iter()
                .filter(|route| has_verb(&route.verb, verb) && uri_matches(&route.uri, &segments))
        };
        candidates()
            .find(|route| !route.uri.contains('{'))
            .or_else(|| candidates().next())
    }

    /// Egy osztály lehetséges forrás-útjai a gyökérhez relatívan, a keresés sorrendjében: a gráfokból gyűjtött
    /// térkép, majd a PSR-4 (`App\X\Y` → `app/X/Y.php`).
    pub(super) fn class_rels(&self, class: &str, classes: &HashMap<String, String>) -> Vec<String> {
        let mapped = classes.get(class).cloned();
        let psr4 = class
            .strip_prefix("App\\")
            .map(|rest| format!("app/{}.php", rest.replace('\\', "/")));
        let composer = self.forms.psr4.iter().filter_map(|(prefix, dir)| {
            let rest = class.strip_prefix(prefix.as_str())?;
            Some(format!("{dir}/{}.php", rest.replace('\\', "/")))
        });
        mapped.into_iter().chain(psr4).chain(composer).collect()
    }

    /// Az akció validációja: az inline szabályok a törzsből + a FormRequest-típusú paraméterek `rules()`-a.
    /// `None`: a controller vagy a metódus nem található. A fájlonkénti részeredmények a lemezes cache-ből jöhetnek
    /// (`cache.rs`), a fájl bélyege szerint érvényesítve.
    fn validation_of(
        &self,
        class: &str,
        method: &str,
        classes: &HashMap<String, String>,
        files: &dyn ProjectFiles,
    ) -> Option<Validation> {
        let info =
            self.cached_method(&self.class_rels(class, classes), files, method, |text| {
                method_info(text, method)
            })??;
        let mut validation = info.validation;
        for full in &info.types {
            let Some(from_request) = self.cached_request(
                &self.class_rels(full, classes),
                files,
                rules::request_validation,
            ) else {
                continue;
            };
            if from_request.found {
                validation.merge(from_request);
            }
        }
        Some(validation)
    }

    /// A küldő függvény alatti `form:` sorok (a fájl a sorok útja, a gyökérhez képest bármilyen alakban).
    pub(crate) fn form_lines(
        &self,
        file: &str,
        container: Option<&str>,
        caller: &str,
        lang: Lang,
    ) -> Vec<String> {
        if self.forms.items.is_empty() {
            return Vec::new();
        }
        let Some(rel) = self.rel(file) else {
            return Vec::new();
        };
        self.forms
            .items
            .iter()
            .filter(|form| {
                form.file == rel
                    && form.caller.as_deref() == Some(caller)
                    && form.container.as_deref() == container
            })
            .map(|form| form.line_text(lang))
            .collect()
    }

    /// A controller-akció `form:` sora: `form: Pages/Auth/Register.vue, Pages/X.vue, +1` (legfeljebb 3 fájl).
    /// `namespace` + `container`: a controller teljes neve. Nincs űrlap: `None`.
    pub(crate) fn form_line(
        &self,
        namespace: Option<&str>,
        container: &str,
        method: &str,
    ) -> Option<String> {
        if self.forms.items.is_empty() {
            return None;
        }
        let full = match namespace.filter(|ns| !ns.is_empty()) {
            Some(ns) => format!("{}\\{container}", ns.trim_matches('\\')),
            None => container.to_owned(),
        };
        let mut files: Vec<&str> = Vec::new();
        for form in &self.forms.items {
            let class_ok =
                form.class == full || (!form.class.contains('\\') && form.class == container);
            if class_ok && form.method == method && !files.contains(&short_file(&form.file)) {
                files.push(short_file(&form.file));
            }
        }
        if files.is_empty() {
            return None;
        }
        let mut line = format!(
            "form: {}",
            files
                .iter()
                .take(MAX_FORMS)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        );
        if files.len() > MAX_FORMS {
            line.push_str(&format!(", +{}", files.len() - MAX_FORMS));
        }
        Some(line)
    }

    /// A (teljes gráfbeli) hívás űrlapja, ha az egy ellenőrzött `useForm` küldés.
    pub(crate) fn form_of(&self, file: &str, call: &Call) -> Option<&Form> {
        if self.forms.items.is_empty() {
            return None;
        }
        let rel = self.rel(file)?;
        self.forms
            .items
            .iter()
            .find(|form| form.file == rel && form.line == call.line && form.target == call.target)
    }

    /// A `forms` nézet sorai a hatókörre (`scope`: a lekérdezett fájlok a gyökérhez relatívan): a problémás és a
    /// validáció nélküli űrlapok soronként, a végén az összegzés. Üres: nincs ellenőrzött űrlap.
    pub(crate) fn form_view_lines(&self, scope: &[String], lang: Lang) -> Vec<String> {
        let mut forms: Vec<&Form> = self
            .forms
            .items
            .iter()
            .filter(|form| scope.contains(&form.file))
            .collect();
        if forms.is_empty() {
            return self.forms.diagnostics.footer(scope, lang);
        }
        forms.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
        let mut lines: Vec<String> = forms
            .iter()
            .filter(|form| form.mismatched() || !form.validated)
            .map(|form| {
                if form.is_unrouted() {
                    let parts = form.dynamic_parts(lang);
                    return format!(
                        "? {} L{} → useForm({}) → {}",
                        form.file,
                        form.line,
                        names(&form.fields),
                        parts[..2].join(" · ")
                    );
                }
                if form.is_dynamic() {
                    return format!(
                        "? {} L{} → {}",
                        form.file,
                        form.line,
                        form.dynamic_parts(lang).join(" · ")
                    );
                }
                let mut parts = vec![format!("{} {}", form.verb, form.uri), form.short_action()];
                parts.extend(form.findings(lang, ""));
                format!("⚠ {} L{} → {}", form.file, form.line, parts.join(" · "))
            })
            .collect();
        let issues = forms.iter().filter(|form| form.mismatched()).count();
        let bare = forms
            .iter()
            .filter(|form| !form.validated && !form.is_dynamic())
            .count();
        let checked = forms.len();
        lines.push(crate::tfl!(
            lang,
            "forms: {checked} checked, {issues} with issues, {bare} without validation",
            "űrlapok: {checked} ellenőrizve, {issues} problémás, {bare} validáció nélkül"
        ));
        lines.extend(self.forms.diagnostics.footer(scope, lang));
        lines
    }
}
