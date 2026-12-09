//! Kliens-oldali HTTP-kérések (JS / TS / Vue) és a Laravel route, amelyre illenek: `axios.post('/api/refunds')`,
//! `fetch('/uri', { method: 'POST' })`, Inertia `router.<ige>('/uri')` / `router.visit(..)`, és a
//! `useForm().post(route('név'))`. A szűkített gráfban nincs hívás-argumentum, ezért a kérés célja a fájl forrásából
//! jön (a hívás sorától). Az egyezés csak akkor biztos, ha az ige és a teljes URI egyezik (a `routes/api.php` `/api`
//! előtagjával együtt), vagy a Ziggy route-név és az ige; a sablon-literál (`/orders/${id}`), az előtag-eltérés
//! (axios `baseURL`) és a több illő route bizonytalan (`?`).

use std::sync::LazyLock;

use regex::Regex;

use super::has_verb;
use super::routes::Route;
use crate::core::srcscan::{self, Dialect};
use crate::model::{Call, FileGraph};

/// Az argumentum-keresés bájt-korlátja a nyitó zárójeltől.
const MAX_SCAN: usize = 4000;
/// A kliens-metódusok, amelyek neve az ige.
const VERBS: [&str; 5] = ["get", "post", "put", "patch", "delete"];
/// A szokásos kliens-példány nevek (`api.post('/x')`, `this.$http.get('/x')`), ha a hívás nem az axios importé.
const CLIENTS: [&str; 10] = [
    "axios",
    "$axios",
    "http",
    "$http",
    "api",
    "$api",
    "client",
    "apiClient",
    "httpClient",
    "request",
];
/// A kliens-kód kiterjesztései.
const CLIENT_EXTENSIONS: [&str; 9] = ["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts", "vue"];
/// A nem ige-nevű kliens-hívások: `fetch(..)`, Inertia `router.visit(..)`, `axios({ method, url })`.
const FETCH: &str = "fetch";
const VISIT: &str = "visit";
const CONFIG: &str = "config";
/// A sablon-literál helyettesítésének (`${id}`) helye az URI-ban.
const HOLE: &str = "{}";
/// Előtag-eltérésnél legfeljebb ennyi szegmens lehet a különbség (`/refunds` ↔ `/api/v1/refunds`).
const MAX_PREFIX: usize = 2;
/// Egy kérésre legfeljebb ennyi (bizonytalan) route.
const MAX_ROUTES: usize = 3;

/// `method: 'POST'` az opció-objektumban.
static METHOD_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bmethod\s*:\s*['"`]([A-Za-z]+)['"`]"#).expect("valid regex"));
/// A `method` kulcs bármilyen alakban (rövidített `{ method }`, változó érték).
static METHOD_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bmethod\b").expect("valid regex"));
/// `url: '/x'` az axios konfig-objektumában (az idézőjelekkel együtt).
static URL_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\burl\s*:\s*('[^']*'|"[^"]*"|`[^`]*`)"#).expect("valid regex"));
/// `route('név', ..)`: a Ziggy route-név.
static ROUTE_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^route\(\s*['"]([^'"]+)['"]"#).expect("valid regex"));

/// Egy kliens-oldali HTTP-kérés a JS / Vue fájlban.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClientRequest {
    pub container: Option<String>,
    pub caller: Option<String>,
    pub line: u32,
    /// `GET` / `POST` / `PUT` / `PATCH` / `DELETE`.
    pub verb: String,
    /// Az URI (`/api/refunds`; a sablon-literál helyettesítése `{}`), `named` esetén a Ziggy route-név.
    pub target: String,
    pub named: bool,
    /// Az URI-ban sablon-helyettesítés (vagy összefűzés) van: az egyezés legfeljebb bizonytalan.
    pub templated: bool,
    /// Az ige nem olvasható ki biztosan (`fetch(url, options)` változó opciókkal).
    pub unsure: bool,
}

/// Az opció-objektum `method` kulcsa.
enum Method {
    Literal(String),
    /// Nincs opció vagy nincs benne `method`: az alapérték `GET`.
    Absent,
    /// Az opciók nem literál objektum (változó, spread): nem tudni.
    Unknown,
    /// Változó értékű vagy nem támogatott ige: a kérés kimarad.
    Dynamic,
}

/// Mennyire illik egy route URI-mintája a kérésre; a kisebb a jobb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    /// Minden szegmens szó szerint egyezik.
    Exact,
    /// Literál szegmens áll egy `{param}` helyén (`/orders/5` ↔ `/orders/{order}`).
    Param,
    /// Sablon-helyettesítés áll egy `{param}` helyén (`/orders/${id}`).
    Template,
    /// Csak a végük egyezik (előtag-eltérés).
    Prefix,
}

impl ClientRequest {
    /// Kliens-kód fájl-e (a kiterjesztése szerint).
    pub(crate) fn is_client_file(path: &str) -> bool {
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        CLIENT_EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    }

    /// Van-e a fájlban olyan kliens-hívás, amelynek a közelében URI-alakú string vagy `route('név')` áll — csak ekkor
    /// érdemes a forrást beolvasni.
    pub(crate) fn any(graph: &FileGraph) -> bool {
        graph.calls.iter().any(|call| {
            client_method(call).is_some_and(|method| {
                // a konfig-objektum `url` kulcsa több sorral lejjebb is állhat
                let reach = if method == CONFIG { 6 } else { 2 };
                let lines = call.line..=call.line.saturating_add(reach);
                graph
                    .strings
                    .iter()
                    .any(|s| lines.contains(&s.line) && s.value.starts_with('/'))
                    || graph
                        .calls
                        .iter()
                        .any(|other| other.line == call.line && other.category == "route_helper")
            })
        })
    }

    /// A fájl kérései a gráf hívásaiból és a forrásából (`text`), forrás-sorrendben, ismétlés nélkül. Kimarad, aminek
    /// a célja nem literál (változó, függvényhívás), abszolút URL, vagy az igéje változó.
    pub(crate) fn scan(graph: &FileGraph, text: &str) -> Vec<Self> {
        let mut starts = vec![0usize];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        let mut out: Vec<Self> = Vec::new();
        for call in &graph.calls {
            let Some(method) = client_method(call) else {
                continue;
            };
            let Some(args) = source_args(text, &starts, call) else {
                continue;
            };
            let Some(request) = Self::parse(call, method, &args) else {
                continue;
            };
            if !out.contains(&request) {
                out.push(request);
            }
        }
        out
    }

    /// Egy kliens-hívás a forrásbeli argumentumaiból.
    fn parse(call: &Call, method: &str, args: &[String]) -> Option<Self> {
        let mut unsure = false;
        let (verb, target) = match method {
            CONFIG => {
                let object = args.first()?;
                let url = URL_KEY.captures(object)?.get(1)?.as_str().to_owned();
                let verb = match option_method(Some(object.as_str())) {
                    Method::Literal(verb) => verb,
                    Method::Absent => "GET".to_owned(),
                    Method::Unknown | Method::Dynamic => return None,
                };
                (verb, url)
            }
            FETCH | VISIT => {
                let verb = match option_method(args.get(1).map(String::as_str)) {
                    Method::Literal(verb) => verb,
                    Method::Absent => "GET".to_owned(),
                    Method::Unknown => {
                        unsure = true;
                        "GET".to_owned()
                    }
                    Method::Dynamic => return None,
                };
                (verb, args.first()?.clone())
            }
            verb => (verb.to_ascii_uppercase(), args.first()?.clone()),
        };
        let (target, named, templated) = parse_target(&target)?;
        Some(Self {
            container: call.container.clone(),
            caller: call.caller.clone(),
            line: call.line,
            verb,
            target,
            named,
            templated,
            unsure,
        })
    }

    /// A route címkéje a gráfban és a kimenetben: `POST /api/refunds`.
    pub(crate) fn route_label(route: &Route) -> String {
        format!("{} {}", route.verb, route.uri)
    }

    /// A kérésre illő route-ok a tábla sorrendjében: (route, biztos-e). Biztos, ha az ige és a teljes URI egyezik
    /// (literál szegmens `{param}` helyén is), vagy a route-név és az ige — és pontosan egy ilyen route van. A
    /// sablon-literál és az előtag-eltérés (ez utóbbi csak egyetlen jelölttel) bizonytalan.
    pub(crate) fn routes<'r>(&self, routes: &'r [Route]) -> Vec<(&'r Route, bool)> {
        let accepts = |route: &&Route| has_verb(&route.verb, &self.verb);
        if self.named {
            let found: Vec<&Route> = routes
                .iter()
                .filter(|route| route.name.as_deref() == Some(self.target.as_str()))
                .filter(accepts)
                .collect();
            let sure = found.len() == 1 && !self.unsure;
            return found.into_iter().map(|route| (route, sure)).collect();
        }
        let request = segments(&self.target);
        let mut best: Option<Fit> = None;
        let mut found: Vec<&Route> = Vec::new();
        for route in routes.iter().filter(accepts) {
            let Some(fit) = fit(&segments(&route.uri), &request) else {
                continue;
            };
            match best {
                Some(known) if fit > known => {}
                Some(known) if fit == known => found.push(route),
                _ => {
                    best = Some(fit);
                    found = vec![route];
                }
            }
        }
        let sure = match best {
            // sablonos URI soha nem biztos (a `{}` helye bármi lehet)
            Some(Fit::Exact | Fit::Param) => found.len() == 1 && !self.unsure && !self.templated,
            // az előtag-eltérés csak egyetlen jelölttel mond valamit
            Some(Fit::Prefix) if found.len() > 1 => return Vec::new(),
            _ => false,
        };
        found.truncate(MAX_ROUTES);
        found.into_iter().map(|route| (route, sure)).collect()
    }
}

/// A hívás HTTP-kliens hívás-e, és melyik metódusával: az ige (`post`), `fetch`, `visit` vagy `config`
/// (`axios({..})`). Az axios importja (`http_call`), az Inertia (`router`, `useForm()`), vagy egy szokásos nevű
/// kliens-példány (`api`, `$http` …).
fn client_method(call: &Call) -> Option<&'static str> {
    if !matches!(call.kind.as_str(), "method_call" | "func_call") {
        return None;
    }
    let target = call.target.as_str();
    if matches!(target, "fetch" | "window.fetch" | "globalThis.fetch") {
        return Some(FETCH);
    }
    let Some((receiver, method)) = target.rsplit_once('.') else {
        // `axios({ method: 'post', url: '/x' })`
        return (call.category == "http_call" && call.kind == "func_call").then_some(CONFIG);
    };
    let inertia = call
        .resolved
        .as_deref()
        .is_some_and(|resolved| resolved.starts_with("@inertiajs/"));
    if method == VISIT {
        return inertia.then_some(VISIT);
    }
    let verb = VERBS.iter().copied().find(|verb| *verb == method)?;
    let name = receiver.rsplit('.').next().unwrap_or(receiver);
    (inertia || call.category == "http_call" || CLIENTS.contains(&name)).then_some(verb)
}

/// A hívás argumentumai a forrásból: a hívás neve a saját sorában (többsoros láncnál a következő kettőben), utána
/// elhagyható TS típus-argumentum (`post<Refund>(`), majd a zárójel.
fn source_args(text: &str, starts: &[usize], call: &Call) -> Option<Vec<String>> {
    let index = usize::try_from(call.line).ok()?.checked_sub(1)?;
    let from = *starts.get(index)?;
    let to = starts.get(index + 3).copied().unwrap_or(text.len());
    let region = &text[from..to];
    let short = call.target.rsplit('.').next().unwrap_or(&call.target);
    let open =
        open_paren(region, &call.target).or_else(|| open_paren(region, &format!(".{short}")))?;
    srcscan::call_args(&text[from + open + 1..], Dialect::Js, MAX_SCAN)
}

/// A `name` hívásának nyitó zárójele a szövegben (bájt-hely): a név előtt nem állhat azonosító-karakter, utána
/// szóköz és egy `<…>` típus-argumentum megengedett.
fn open_paren(text: &str, name: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut from = 0;
    while let Some(found) = text[from..].find(name) {
        let at = from + found;
        let mut after = at + name.len();
        from = after;
        if at > 0 && ident(bytes[at - 1]) && !name.starts_with('.') {
            continue;
        }
        while bytes.get(after).is_some_and(u8::is_ascii_whitespace) {
            after += 1;
        }
        if bytes.get(after) == Some(&b'<') {
            let mut depth = 0usize;
            while let Some(&b) = bytes.get(after) {
                match b {
                    b'<' => depth += 1,
                    b'>' => depth -= 1,
                    b'(' | b')' | b';' | b'\n' => break,
                    _ => {}
                }
                after += 1;
                if depth == 0 {
                    break;
                }
            }
            if depth != 0 {
                continue;
            }
            while bytes.get(after).is_some_and(u8::is_ascii_whitespace) {
                after += 1;
            }
        }
        if bytes.get(after) == Some(&b'(') {
            return Some(after);
        }
    }
    None
}

/// Az opció-objektum (`{ method: 'POST', body }`) igéje.
fn option_method(options: Option<&str>) -> Method {
    let Some(options) = options.map(str::trim) else {
        return Method::Absent;
    };
    if !options.starts_with('{') {
        return Method::Unknown;
    }
    if let Some(found) = METHOD_KEY.captures(options) {
        let verb = found[1].to_ascii_uppercase();
        return if VERBS.iter().any(|known| known.eq_ignore_ascii_case(&verb)) {
            Method::Literal(verb)
        } else {
            Method::Dynamic
        };
    }
    if METHOD_WORD.is_match(options) {
        Method::Dynamic
    } else if options.contains("...") {
        Method::Unknown
    } else {
        Method::Absent
    }
}

/// A kérés célja az első argumentum forrásából: (URI vagy route-név, név-e, sablon-e). Nem literál (változó,
/// függvényhívás) és abszolút URL: `None`. A lekérdezés (`?page=2`) és a horgony nem része az URI-nak.
fn parse_target(expr: &str) -> Option<(String, bool, bool)> {
    let expr = expr.trim();
    if let Some(found) = ROUTE_NAME.captures(expr) {
        return Some((found[1].to_owned(), true, false));
    }
    let quote = expr
        .chars()
        .next()
        .filter(|c| matches!(*c, '\'' | '"' | '`'))?;
    let rest = &expr[1..];
    let close = rest.find(quote)?;
    let (inner, tail) = (&rest[..close], rest[close + 1..].trim());
    let mut templated = quote == '`' && inner.contains("${");
    let mut uri = if templated {
        fill_holes(inner)
    } else {
        inner.to_owned()
    };
    if !tail.is_empty() {
        // `'/orders/' + id`: a literál után egyetlen kifejezés (további literál nélkül) — sablonként számít
        let more = tail.strip_prefix('+')?;
        if more.contains(['\'', '"', '`']) {
            return None;
        }
        uri.push_str(HOLE);
        templated = true;
    }
    let uri = uri.split(['?', '#']).next().unwrap_or("");
    (uri.starts_with('/') && !uri.starts_with("//")).then(|| (uri.to_owned(), false, templated))
}

/// A sablon-literál `${…}` helyettesítései `{}`-re cserélve (egymásba ágyazott kapcsos zárójelekkel is).
fn fill_holes(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        out.push_str(HOLE);
        let mut depth = 0usize;
        let mut end = rest.len();
        for (i, ch) in rest[at..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = at + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Az URI nem üres szegmensei.
fn segments(uri: &str) -> Vec<&str> {
    uri.split('/')
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// A route-minta és a kérés illeszkedése; az elhagyható záró paraméterek (`{id?}`) nélkül is.
fn fit(route: &[&str], request: &[&str]) -> Option<Fit> {
    let optional = route
        .iter()
        .rev()
        .take_while(|segment| segment.ends_with("?}"))
        .count();
    (route.len() - optional..=route.len())
        .filter_map(|len| same_length(&route[..len], request))
        .min()
        .or_else(|| prefix_fit(route, request))
}

/// Azonos szegmensszámú minta és kérés: szegmensenként literál egyezés, `{param}`, vagy sablon egy `{param}` helyén.
fn same_length(route: &[&str], request: &[&str]) -> Option<Fit> {
    if route.len() != request.len() {
        return None;
    }
    let mut fit = Fit::Exact;
    for (pattern, segment) in route.iter().zip(request) {
        let param = pattern.starts_with('{') && pattern.ends_with('}');
        let step = if segment.contains(HOLE) {
            if !param {
                return None;
            }
            Fit::Template
        } else if pattern == segment {
            Fit::Exact
        } else if param {
            Fit::Param
        } else {
            return None;
        };
        fit = fit.max(step);
    }
    Some(fit)
}

/// Előtag-eltérés: a rövidebb URI a hosszabb vége (legfeljebb `MAX_PREFIX` szegmens a különbség), és legalább egy
/// literál szegmens egyezik — az axios `baseURL`-je vagy egy ismeretlen csoport-előtag lehet az oka.
fn prefix_fit(route: &[&str], request: &[&str]) -> Option<Fit> {
    let short = route.len().min(request.len());
    let long = route.len().max(request.len());
    if short == 0 || short == long || long - short > MAX_PREFIX {
        return None;
    }
    let route = &route[route.len() - short..];
    let request = &request[request.len() - short..];
    let literal = route
        .iter()
        .zip(request)
        .any(|(pattern, segment)| pattern == segment);
    (literal && same_length(route, request).is_some()).then_some(Fit::Prefix)
}

#[cfg(test)]
mod tests {
    use super::super::routes::Action;
    use super::*;
    use crate::model::FileGraphBuilder;

    fn route(verb: &str, uri: &str, name: Option<&str>) -> Route {
        Route {
            name: name.map(str::to_owned),
            verb: verb.to_owned(),
            uri: uri.to_owned(),
            action: Action::Closure,
            file: "routes/api.php".to_owned(),
            line: 1,
            middleware: Vec::new(),
            page: None,
        }
    }

    fn call(kind: &str, target: &str, category: &str, resolved: Option<&str>, line: u32) -> Call {
        Call::new(kind, target, category)
            .at(line)
            .within(Some("api".to_owned()), Some("send".to_owned()))
            .resolved(resolved.map(str::to_owned))
    }

    /// A forrás soraihoz egy-egy hívás: (fajta, cél, kategória, feloldott cél).
    fn requests(lines: &[(&str, &str, &str, &str, Option<&str>)]) -> Vec<ClientRequest> {
        let mut builder = FileGraphBuilder::new("/p/resources/js/api.ts");
        let mut text = String::new();
        for (at, (source, kind, target, category, resolved)) in lines.iter().enumerate() {
            text.push_str(source);
            text.push('\n');
            builder.call(call(kind, target, category, *resolved, at as u32 + 1));
        }
        ClientRequest::scan(&builder.build(), &text)
    }

    fn summary(found: &[ClientRequest]) -> Vec<(u32, &str, &str, bool, bool)> {
        found
            .iter()
            .map(|r| {
                (
                    r.line,
                    r.verb.as_str(),
                    r.target.as_str(),
                    r.named,
                    r.templated,
                )
            })
            .collect()
    }

    const AXIOS: Option<&str> = Some("axios::axios.post");
    const INERTIA: Option<&str> = Some("@inertiajs/vue3::router.post");

    #[test]
    fn client_calls_become_requests_with_verb_and_target() {
        let found = requests(&[
            (
                "const { data } = await axios.post<Refund>('/api/refunds', { amount });",
                "method_call",
                "axios.post",
                "http_call",
                AXIOS,
            ),
            (
                "await fetch('/api/orders?page=2');",
                "func_call",
                "fetch",
                "native_js",
                None,
            ),
            (
                "await fetch(`/api/orders/${id}`, { method: 'DELETE' });",
                "func_call",
                "fetch",
                "native_js",
                None,
            ),
            (
                "form.post(route('orders.store'));",
                "method_call",
                "form.post",
                "inertia",
                Some("@inertiajs/vue3::useForm().post"),
            ),
            (
                "router.visit('/orders', { method: 'post' });",
                "method_call",
                "router.visit",
                "inertia",
                Some("@inertiajs/vue3::router.visit"),
            ),
            (
                "axios({ method: 'put', url: '/api/orders/5' });",
                "func_call",
                "axios",
                "http_call",
                Some("axios::axios"),
            ),
            (
                "api.delete('/orders/' + id);",
                "method_call",
                "api.delete",
                "module_use",
                Some("resources/js/http.ts::api.delete"),
            ),
        ]);
        assert_eq!(
            summary(&found),
            vec![
                (1, "POST", "/api/refunds", false, false),
                (2, "GET", "/api/orders", false, false),
                (3, "DELETE", "/api/orders/{}", false, true),
                (4, "POST", "orders.store", true, false),
                (5, "POST", "/orders", false, false),
                (6, "PUT", "/api/orders/5", false, false),
                (7, "DELETE", "/orders/{}", false, true),
            ]
        );
        assert!(found.iter().all(|r| !r.unsure));
    }

    #[test]
    fn non_literal_targets_and_other_receivers_are_not_requests() {
        let found = requests(&[
            // változó cél, abszolút URL, változó ige, nem kliens fogadó
            (
                "await axios.post(url, data);",
                "method_call",
                "axios.post",
                "http_call",
                AXIOS,
            ),
            (
                "await axios.post('https://example.test/api/refunds');",
                "method_call",
                "axios.post",
                "http_call",
                AXIOS,
            ),
            (
                "await fetch('/api/orders', { method });",
                "func_call",
                "fetch",
                "native_js",
                None,
            ),
            (
                "cache.get('/api/orders');",
                "method_call",
                "cache.get",
                "external_call",
                None,
            ),
            (
                "router.post(buildUrl('/a'), '/b');",
                "method_call",
                "router.post",
                "inertia",
                INERTIA,
            ),
        ]);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn fetch_with_variable_options_is_an_unsure_get() {
        let found = requests(&[(
            "await fetch('/api/orders', options);",
            "func_call",
            "fetch",
            "native_js",
            None,
        )]);
        assert_eq!(
            summary(&found),
            vec![(1, "GET", "/api/orders", false, false)]
        );
        assert!(found[0].unsure);
    }

    fn request(verb: &str, target: &str) -> ClientRequest {
        ClientRequest {
            container: None,
            caller: None,
            line: 1,
            verb: verb.to_owned(),
            target: target.to_owned(),
            named: false,
            templated: target.contains(HOLE),
            unsure: false,
        }
    }

    fn matched<'r>(request: &ClientRequest, routes: &'r [Route]) -> Vec<(&'r str, &'r str, bool)> {
        request
            .routes(routes)
            .into_iter()
            .map(|(route, sure)| (route.verb.as_str(), route.uri.as_str(), sure))
            .collect()
    }

    #[test]
    fn verb_and_full_uri_agreement_is_certain() {
        let routes = [
            route("POST", "/api/orders", None),
            route("POST", "/api/refunds", None),
            route("GET", "/api/refunds", None),
            route("PUT|PATCH", "/api/orders/{order}", None),
            route("GET", "/api/orders/export", None),
            route("GET", "/api/orders/{order}", None),
        ];
        assert_eq!(
            matched(&request("POST", "/api/refunds"), &routes),
            vec![("POST", "/api/refunds", true)]
        );
        // literál szegmens a `{param}` helyén; a szó szerinti route megelőzi a paraméterest
        assert_eq!(
            matched(&request("PATCH", "/api/orders/5/"), &routes),
            vec![("PUT|PATCH", "/api/orders/{order}", true)]
        );
        assert_eq!(
            matched(&request("GET", "/api/orders/export"), &routes),
            vec![("GET", "/api/orders/export", true)]
        );
        // más ige, más URI: nincs egyezés
        assert!(matched(&request("DELETE", "/api/refunds"), &routes).is_empty());
        assert!(matched(&request("POST", "/api/refund"), &routes).is_empty());
    }

    #[test]
    fn look_alikes_are_uncertain_or_no_match() {
        let routes = [
            route("POST", "/api/refunds", None),
            route("POST", "/orders/{order}/cancel", None),
            route("GET", "/admin/users", None),
            route("GET", "/api/users", None),
        ];
        // az `/api` előtag nélkül: csak a vége egyezik
        assert_eq!(
            matched(&request("POST", "/refunds"), &routes),
            vec![("POST", "/api/refunds", false)]
        );
        // sablon-literál a `{param}` helyén
        assert_eq!(
            matched(&request("POST", "/orders/{}/cancel"), &routes),
            vec![("POST", "/orders/{order}/cancel", false)]
        );
        // sablon egy literál szegmens helyén: nem egyezés
        assert!(matched(&request("POST", "/{}/refunds"), &routes).is_empty());
        // az előtag-eltérés két jelölttel semmit nem mond
        assert!(matched(&request("GET", "/users"), &routes).is_empty());
    }

    #[test]
    fn a_route_name_needs_the_same_verb() {
        let routes = [
            route("GET", "/orders", Some("orders.index")),
            route("POST", "/orders", Some("orders.store")),
        ];
        let mut named = request("POST", "orders.store");
        named.named = true;
        assert_eq!(matched(&named, &routes), vec![("POST", "/orders", true)]);
        named.target = "orders.index".to_owned();
        assert!(matched(&named, &routes).is_empty());
    }

    #[test]
    fn optional_trailing_params_may_be_absent() {
        let routes = [route("GET", "/reports/{year?}", None)];
        assert_eq!(
            matched(&request("GET", "/reports"), &routes),
            vec![("GET", "/reports/{year?}", true)]
        );
        assert_eq!(
            matched(&request("GET", "/reports/2026"), &routes),
            vec![("GET", "/reports/{year?}", true)]
        );
    }

    #[test]
    fn the_source_is_read_only_when_a_target_is_near_a_client_call() {
        let mut builder = FileGraphBuilder::new("/p/resources/js/api.ts");
        builder.call(call("method_call", "axios.post", "http_call", AXIOS, 3));
        let mut graph = builder.build();
        assert!(!ClientRequest::any(&graph));
        graph.strings.push(crate::model::StringLit {
            container: Some("api".to_owned()),
            caller: Some("send".to_owned()),
            line: 3,
            end_line: None,
            value: "/api/refunds".to_owned(),
            inline: false,
        });
        assert!(ClientRequest::any(&graph));
        assert!(ClientRequest::is_client_file(
            "C:\\p\\resources\\js\\Pages\\Create.VUE"
        ));
        assert!(!ClientRequest::is_client_file("app/Http/Controllers/X.php"));
    }
}
