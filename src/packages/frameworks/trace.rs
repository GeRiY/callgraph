//! `callgraph trace <target>`: the task slice. One compact chain (at most 30 lines) from a route to the page it
//! renders: route (verb, URI, name, `file:line`) → middleware → controller action → FormRequest rules → models the
//! action touches → Inertia page (+ the props the controller passes) → the page's child components. The target is a
//! Laravel route name (`route::password.reset`), `route:GET:/events/{event}` or a URI, a controller action
//! (`EventController::show`) or an Inertia page (`Pages/Events/Show.vue`); for a JS / TS project the server route
//! (`GET /api/chats`) with the client calls that reach it. Under the action the resolved calls into the project's own
//! classes follow, one or two levels deep (`calls CancelEventRegistration::handle  file:line → models … · notifies …`);
//! a project class is a target too (`CancelEventRegistration`, `X::handle`): its entry methods, their calls and callers.
//!
//! Under a line whose method fires an event or dispatches a job, one `→` line per listener / job handler follows with
//! its direct effects (`  → OrderPlaced: SendOrderConfirmation::handle  file:line (registration) ⇒ mail … :13`; a
//! closing `…`: the handler calls further project methods): the wiring edges of the call graph, the ones `--effects`
//! walks. A method / route answer ends with one tip line.
//!
//! Nothing is parsed in a new way: the route table, the model catalogue, the render sites and the validation rules
//! are the ones the `routes`, `models`, `inertia` and `forms` views use; this module only composes them.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::laravel::{Action, AppCalls, Route, WIRE_MARK, short_class};
use super::trace_effects::with_graph;
use super::{DiskProjectFiles, Inertia, Laravel};
use crate::algo::{CallGraph, effects};
use crate::analysis::Analyzer;
use crate::i18n::Lang;
use crate::locate::ProjectSource;

/// The whole output stays within this many lines.
const MAX_LINES: usize = 30;
/// Route blocks printed in full (the rest are listed as `+N routes`).
const MAX_ROUTES: usize = 2;
/// Names in one list (middleware, components, models, props) before `+N`.
const MAX_NAMES: usize = 6;
/// Validation fields listed before `+N`.
const MAX_FIELDS: usize = 8;
/// Names in the "did you mean" hint.
const MAX_HINTS: usize = 5;
/// Egy event alatt legfeljebb ennyi figyelő sora (a többi `+N`).
const MAX_LISTENERS: usize = 3;

/// The trace of `target` in the project at `root`; always a short text (a hint for an unknown target).
pub(crate) fn run(root: &Path, target: &str, lang: Lang) -> String {
    let target = target.trim();
    let packages = crate::packages::open(root);
    let mut inertia = Inertia::detect(root, &packages, &DiskProjectFiles);
    let mut laravel = Laravel::detect(root, &packages);
    let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut classes: HashMap<String, String> = HashMap::new();
    let mut components: HashMap<String, Vec<String>> = HashMap::new();
    // a projekt-osztályok feloldott hívásai: az akció alatti `calls` sorokhoz és az osztály-célhoz
    let mut calls = AppCalls::default();
    // a hatás-sorok végére jel kerül, ha a metódus eventet válthat ki: a `finish` írja alá a figyelőket
    calls.mark_wires();
    if laravel.is_some() || inertia.is_some() {
        let analyzer = Analyzer::with_defaults();
        // a failed project graph only leaves the tables empty (the hint then says so)
        let _ = ProjectSource::new(root, &analyzer).with_files(|files| {
            let code = || {
                files
                    .iter()
                    .filter(|file| file.code)
                    .map(|file| (file.path, file.graph))
            };
            if let Some(laravel) = laravel.as_mut() {
                laravel.scan(code(), &DiskProjectFiles, false);
                laravel.scan_models(code(), &DiskProjectFiles);
                laravel.load_psr4(&DiskProjectFiles);
            }
            if let Some(inertia) = inertia.as_mut() {
                inertia.scan(code(), &DiskProjectFiles);
            }
            if let (Some(inertia), Some(laravel)) = (inertia.as_mut(), laravel.as_ref()) {
                inertia.add_sites(laravel.page_sites());
            }
            for file in files {
                let Some(rel) = relative(file.path, root, &base) else {
                    continue;
                };
                // a JS / Vue fájlok HTTP-kérései: a route `called from` sorához
                if laravel.is_some() {
                    calls.add_client(&rel, file.path, file.graph, &DiskProjectFiles);
                }
                if rel.ends_with(".php") {
                    calls.add_file(&rel, file.graph);
                    if let Some(namespace) = file.graph.namespace.as_deref() {
                        for container in &file.graph.containers {
                            classes.insert(
                                format!("{}\\{}", namespace.trim_matches('\\'), container.name),
                                rel.clone(),
                            );
                        }
                    }
                } else if rel.ends_with(".vue") || rel.ends_with(".tsx") || rel.ends_with(".jsx") {
                    // a Vue page: the imported `.vue` files; a React page: the capitalised `.tsx` / `.jsx` imports
                    let used: Vec<String> = file
                        .graph
                        .imports
                        .parts()
                        .0
                        .iter()
                        .filter(|(alias, full)| {
                            let file = full.split("::").next().unwrap_or(full);
                            full.ends_with(".vue")
                                || (alias.starts_with(|c: char| c.is_ascii_uppercase())
                                    && (file.ends_with(".tsx") || file.ends_with(".jsx")))
                        })
                        .map(|(alias, _)| alias.clone())
                        .collect();
                    if !used.is_empty() {
                        components.insert(rel, used);
                    }
                }
            }
        });
    }
    let chain = Chain {
        laravel: laravel.as_ref(),
        inertia: inertia.as_ref(),
        classes,
        components,
        calls,
        lang,
    };
    if let Some(lines) = chain.lines(target) {
        return render(finish(root, &base, lines, lang));
    }
    // a Livewire component (`livewire:counter`, `Counter`): class, route, template, uses, events, rules, models
    let livewire = crate::packages::Livewire::open(root, &base);
    let models = |rel: &str| -> Vec<String> {
        let (Some(laravel), Ok(text)) = (laravel.as_ref(), std::fs::read_to_string(root.join(rel)))
        else {
            return Vec::new();
        };
        laravel.models_in(&text)
    };
    if let Some(lines) = livewire.trace_lines(target, lang, &models) {
        return render(cap_lines(lines));
    }
    // a Filament resource (`filament:posts`, `PostResource`): model, pages with URIs, form, table, relation managers
    let filament = crate::packages::Filament::open(root, &base);
    let model_info = |short: &str| {
        laravel
            .as_ref()
            .and_then(|laravel| laravel.model_info(short))
    };
    if let Some(lines) = filament.trace_lines(target, lang, &model_info) {
        return render(cap_lines(lines));
    }
    // a JS / TS project: the server route and the client calls that reach it
    let web = crate::packages::WebRoutes::open(root, &base, HashSet::new());
    let lines = web.trace_lines(target);
    if !lines.is_empty() {
        return render(cap_lines(lines));
    }
    // egy projekt-osztály (`CancelEventRegistration`, `X::handle`): a belépő metódusai, a hívásaik és a hívóik
    let class_lines = chain
        .laravel
        .and_then(|laravel| laravel.class_trace(&chain.calls, target, &DiskProjectFiles));
    if let Some(lines) = class_lines {
        return render(finish(root, &base, lines, lang));
    }
    // egy `fájl::függvény` cél (JS / TS / Vue függvény, composable belső függvénye): a hívásgráf szelete
    if let Some(text) = super::trace_function::run(root, target, lang) {
        return text;
    }
    let mut candidates = chain.candidates();
    candidates.extend(livewire.trace_candidates());
    candidates.extend(filament.trace_candidates());
    candidates.extend(web.trace_candidates());
    render(vec![unknown_line(target, &candidates, lang)])
}

/// The project-relative, `/`-separated path of a file.
pub(super) fn relative(path: &Path, root: &Path, base: &Path) -> Option<String> {
    let stripped = path
        .strip_prefix(root)
        .ok()
        .or_else(|| path.strip_prefix(base).ok())?;
    Some(stripped.to_string_lossy().replace('\\', "/"))
}

fn render(lines: Vec<String>) -> String {
    format!("{}\n", lines.join("\n"))
}

/// At most `MAX_LINES` lines; the rest is one `+N` line (never cut inside a line).
fn cap_lines(lines: Vec<String>) -> Vec<String> {
    cap_to(lines, MAX_LINES)
}

/// At most `max` lines; the rest is one `+N` line.
fn cap_to(mut lines: Vec<String>, max: usize) -> Vec<String> {
    if lines.len() > max {
        let rest = lines.len() - (max - 1);
        lines.truncate(max - 1);
        lines.push(format!("+{rest}"));
    }
    lines
}

/// A Laravel-lánc / osztály-nyom kész sorai: a figyelők és jobok sorai a jelölt sorok alatt, a sorhatár, végül (ha a
/// célnak van hatása vagy hívója) a tipp-sor. A kimenet a tippel együtt is legfeljebb `MAX_LINES` sor.
fn finish(root: &Path, base: &Path, lines: Vec<String>, lang: Lang) -> Vec<String> {
    let lines = expand_wires(root, base, lines);
    if !has_more(&lines) {
        return cap_lines(lines);
    }
    let mut lines = cap_to(lines, MAX_LINES - 1);
    lines.push(crate::tfl!(
        lang,
        "more: --effects · --to <B> · --budget",
        "több: --effects · --to <B> · --budget"
    ));
    lines
}

/// Van-e a nyomnak hatása vagy hívója (`calls` / `called by` / `called from` / `models` sor, ` → ` hatás-lista):
/// ilyenkor érdemes a mélyebb módokra (`--effects`, `--to`, `--budget`) utalni. A puszta page-nyomnál nincs.
fn has_more(lines: &[String]) -> bool {
    lines.iter().any(|line| {
        let text = line.trim_start();
        text.starts_with("calls ")
            || text.starts_with("called ")
            || text.starts_with("models ")
            || text.starts_with("→ ")
            || text.contains(" → ")
    })
}

/// A `WIRE_MARK`-kal jelölt sorok feloldása: a jel (és ami utána áll) lekerül, a sor alá pedig a metódus által
/// kiváltott eventek figyelői és az indított jobok kerülnek (két szóközzel beljebb, `→` jellel). A hívásgráf csak
/// akkor nyílik meg, ha van jelölt sor; ha nem olvasható, a sorok a jel nélkül maradnak.
fn expand_wires(root: &Path, base: &Path, lines: Vec<String>) -> Vec<String> {
    if !lines.iter().any(|line| line.contains(WIRE_MARK)) {
        return lines;
    }
    let rel = |path: &str| relative(Path::new(path), root, base).unwrap_or_else(|| path.to_owned());
    let expanded = with_graph(root, &|graph| {
        let mut out: Vec<String> = Vec::with_capacity(lines.len());
        for line in &lines {
            let mut parts = line.split(WIRE_MARK);
            let text = parts.next().unwrap_or_default();
            out.push(text.to_owned());
            if let (Some(class), Some(methods)) = (parts.next(), parts.next()) {
                let indent = " ".repeat(text.len() - text.trim_start().len());
                for wire in wire_lines(graph, class, methods, &rel) {
                    out.push(format!("{indent}  → {wire}"));
                }
            }
        }
        out.join("\n")
    });
    match expanded {
        Some(text) => text.lines().map(str::to_owned).collect(),
        None => lines
            .iter()
            .map(|line| line.split(WIRE_MARK).next().unwrap_or_default().to_owned())
            .collect(),
    }
}

/// Az osztály (teljes név) vesszővel sorolt metódusaiból kiváltott eventek figyelői és az indított jobok, soronként
/// egy: `OrderPlaced: SendOrderConfirmation::handle  app/Listeners/SendOrderConfirmation.php:11
/// (app/Providers/EventServiceProvider.php:13) ⇒ mail Mail::to OrderConfirmationMail :13` — a figyelő helye, zárójelben
/// a kifejezett regisztrációé (`$listen`, `Event::listen`), a `⇒` után a figyelő közvetlen hatásai (a sorszámok a
/// figyelő fájljában); a záró `…` azt jelzi, hogy a figyelő tovább is hív (a teljes kép: `--effects`). A job sora
/// event-név nélkül áll. Eventenként legfeljebb `MAX_LISTENERS` figyelő, a többi
/// `OrderPlaced: +N`.
fn wire_lines(
    graph: &CallGraph,
    class: &str,
    methods: &str,
    rel: &dyn Fn(&str) -> String,
) -> Vec<String> {
    // eventenként egy csoport (az első előfordulás sorrendjében), jobonként egy
    let mut groups: Vec<(Option<String>, Vec<effects::Wired>)> = Vec::new();
    for method in methods.split(',') {
        let Some(node) = graph.node_of(&format!("{class}::{method}")) else {
            continue;
        };
        for wired in effects::wired_from(graph, node) {
            let known = groups
                .iter_mut()
                .find(|(event, _)| event.is_some() && *event == wired.event);
            match known {
                Some((_, list)) => {
                    if !list.iter().any(|seen| seen.to == wired.to) {
                        list.push(wired);
                    }
                }
                None => {
                    let seen = groups.iter().any(|(_, list)| list.contains(&wired));
                    if !seen {
                        groups.push((wired.event.clone(), vec![wired]));
                    }
                }
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (event, list) in &groups {
        let prefix = event
            .as_deref()
            .map(|name| format!("{name}: "))
            .unwrap_or_default();
        for wired in list.iter().take(MAX_LISTENERS) {
            let mut text = format!(
                "{prefix}{}  {}:{}",
                effects::def_label(graph, wired.to),
                rel(graph.node_file(wired.to)),
                graph.node(wired.to).line
            );
            if wired.guess {
                text.push_str(" ?");
            }
            if let Some(site) = wired.registered {
                text.push_str(&format!(" ({}:{})", rel(graph.file(site.0)), site.1));
            }
            // a figyelő közvetlen hatásai; `…`: tovább is hív (a teljes kép: `--effects`)
            match effects::direct_summary(graph, wired.to) {
                (Some(direct), false) => text.push_str(&format!(" ⇒ {direct}")),
                (Some(direct), true) => text.push_str(&format!(" ⇒ {direct} …")),
                (None, true) => text.push_str(" ⇒ …"),
                (None, false) => {}
            }
            out.push(text);
        }
        if list.len() > MAX_LISTENERS {
            out.push(format!("{prefix}+{}", list.len() - MAX_LISTENERS));
        }
    }
    out
}

/// `a, b, c, +2`: at most `max` names, the rest counted.
fn capped(names: &[String], max: usize) -> String {
    let mut text = names
        .iter()
        .take(max)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > max {
        text.push_str(&format!(", +{}", names.len() - max));
    }
    text
}

/// The names of `candidates` that share the most word-like tokens with the target (at most `MAX_HINTS`).
pub(super) fn closest(target: &str, candidates: &[String]) -> Vec<String> {
    let bare = target
        .strip_prefix("route::")
        .or_else(|| target.strip_prefix("route:"))
        .unwrap_or(target);
    let tokens: Vec<String> = bare
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| token.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect();
    let mut scored: Vec<(usize, &String)> = candidates
        .iter()
        .filter_map(|candidate| {
            let low = candidate.to_lowercase();
            let score = tokens.iter().filter(|t| low.contains(t.as_str())).count();
            (score > 0).then_some((score, candidate))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.len().cmp(&b.1.len()))
            .then(a.1.cmp(b.1))
    });
    scored.dedup_by(|a, b| a.1 == b.1);
    scored
        .into_iter()
        .take(MAX_HINTS)
        .map(|(_, name)| name.clone())
        .collect()
}

/// The one-line answer for an unknown target.
fn unknown_line(target: &str, candidates: &[String], lang: Lang) -> String {
    let near = closest(target, candidates);
    if near.is_empty() {
        crate::tfl!(
            lang,
            "? unknown target '{target}' (no similar route, controller action or page)",
            "? ismeretlen cél: '{target}' (nincs hasonló route, controller-akció vagy oldal)"
        )
    } else {
        let list = near.join(", ");
        crate::tfl!(
            lang,
            "? unknown target '{target}', closest: {list}",
            "? ismeretlen cél: '{target}', legközelebbi: {list}"
        )
    }
}

/// The page name a target names (`Pages/Events/Show.vue`, `resources/js/Pages/Events/Show.vue`, `Events/Show`), if the
/// page file exists.
fn page_of(inertia: &Inertia, target: &str) -> Option<String> {
    if let Some(name) = inertia.page_name(target) {
        return Some(name);
    }
    let stem = target
        .rsplit_once('.')
        .filter(|(_, ext)| (1..=6).contains(&ext.len()) && ext.chars().all(char::is_alphanumeric))
        .map_or(target, |(stem, _)| stem);
    let lower = stem.to_ascii_lowercase();
    let name = match lower.rfind("pages/") {
        Some(at) => &stem[at + "pages/".len()..],
        None => stem,
    };
    inertia
        .resolve(name)
        .filter(|link| link.exists)
        .map(|_| name.to_owned())
}

/// The scanned project facts the chain is composed from.
struct Chain<'a> {
    laravel: Option<&'a Laravel>,
    inertia: Option<&'a Inertia>,
    /// Class (full name) → project-relative file, from the project graph.
    classes: HashMap<String, String>,
    /// Page file → the components it imports (`.vue`, or capitalised `.tsx` / `.jsx`).
    components: HashMap<String, Vec<String>>,
    /// A projekt-osztályok feloldott hívásai (a `calls` sorokhoz).
    calls: AppCalls,
    lang: Lang,
}

impl Chain<'_> {
    /// The chain for a Laravel / Inertia target; `None`: the target is none of its routes, actions or pages.
    fn lines(&self, target: &str) -> Option<Vec<String>> {
        if let Some(laravel) = self.laravel {
            let routes = laravel.find_routes(target);
            if !routes.is_empty() {
                return Some(self.route_blocks(&routes, None));
            }
        }
        let inertia = self.inertia?;
        let page = page_of(inertia, target)?;
        let mut routes: Vec<&Route> = Vec::new();
        if let Some(laravel) = self.laravel {
            for site in inertia.sites().iter().filter(|site| site.page == page) {
                if let (Some(class), Some(method)) = (&site.container, &site.caller) {
                    routes.extend(laravel.routes_of_action(class, method));
                }
            }
            routes.extend(laravel.routes_of_page(&page));
        }
        // the same route found through two render sites is one route
        let mut seen = HashSet::new();
        routes.retain(|route| seen.insert((route.verb.clone(), route.uri.clone(), route.line)));
        if routes.is_empty() {
            let mut lines = Vec::new();
            let props = self.page_props(&page, None);
            self.page_lines(&page, &props, &mut lines);
            return Some(lines);
        }
        Some(self.route_blocks(&routes, Some(page.as_str())))
    }

    /// Every target the Laravel / Inertia side understands (for the hint).
    fn candidates(&self) -> Vec<String> {
        let mut out = self
            .laravel
            .map(Laravel::trace_candidates)
            .unwrap_or_default();
        if let Some(inertia) = self.inertia {
            out.extend(inertia.page_shorts());
        }
        out
    }

    /// The blocks of the first routes, then one `+N routes` line.
    fn route_blocks(&self, routes: &[&Route], only_page: Option<&str>) -> Vec<String> {
        let mut lines = Vec::new();
        for route in routes.iter().take(MAX_ROUTES) {
            self.route_block(route, only_page, &mut lines);
        }
        if routes.len() > MAX_ROUTES {
            let rest: Vec<String> = routes[MAX_ROUTES..]
                .iter()
                .map(|route| format!("{} {}", route.verb, route.uri))
                .collect();
            lines.push(format!(
                "+{} {}: {}",
                rest.len(),
                self.lang.pick("routes", "route"),
                capped(&rest, 4)
            ));
        }
        lines
    }

    fn route_block(&self, route: &Route, only_page: Option<&str>, lines: &mut Vec<String>) {
        let mut head = format!("route {} {}", route.verb, route.uri);
        if let Some(name) = &route.name {
            head.push_str(&format!("  name={name}"));
        }
        head.push_str(&format!("  {}:{}", route.file, route.line));
        lines.push(head);
        if !route.middleware.is_empty() {
            let names: Vec<String> = route
                .middleware
                .iter()
                .map(|name| short_class(name).to_owned())
                .collect();
            lines.push(format!("mw {}", capped(&names, MAX_NAMES)));
        }
        // a kliens-oldali hívók (JS / Vue HTTP-kérés erre a route-ra)
        let clients = self
            .laravel
            .and_then(|laravel| laravel.called_from(&self.calls, route));
        if let Some(line) = clients {
            lines.push(line);
        }
        match &route.action {
            Action::Controller { class, method } => {
                self.action_lines(class, method, only_page, lines);
            }
            Action::Page(page) => {
                let props = self.page_props(page, None);
                self.page_lines(page, &props, lines);
            }
            Action::View(view) => lines.push(format!("view {view}")),
            Action::Redirect(to) => lines.push(format!("redirect {to}")),
            Action::Closure => lines.push("action closure".to_owned()),
        }
        if let Some(page) = &route.page {
            let props = self.page_props(page, None);
            self.page_lines(page, &props, lines);
        }
    }

    /// The controller action, its validation, the models it touches and the pages it renders.
    fn action_lines(
        &self,
        class: &str,
        method: &str,
        only_page: Option<&str>,
        lines: &mut Vec<String>,
    ) {
        let short = format!("{}@{method}", short_class(class));
        let facts = self.laravel.and_then(|laravel| {
            laravel.action_facts(class, method, &self.classes, &DiskProjectFiles)
        });
        let Some(facts) = facts else {
            lines.push(format!(
                "action {short}  ({})",
                self.lang.pick(
                    "controller file not found",
                    "a controller-fájl nem található"
                )
            ));
            return;
        };
        lines.push(format!("action {short}  {}:{}", facts.file, facts.line));
        if !facts.rules.is_empty() {
            let from = if facts.requests.is_empty() {
                "inline".to_owned()
            } else {
                facts.requests.join("+")
            };
            let fields: Vec<String> = facts
                .rules
                .iter()
                .map(|(field, required)| {
                    if *required {
                        format!("{field}*")
                    } else {
                        field.clone()
                    }
                })
                .collect();
            lines.push(format!("rules {from}: {}", capped(&fields, MAX_FIELDS)));
        }
        if !facts.models.is_empty() {
            lines.push(format!("models {}", capped(&facts.models, MAX_NAMES)));
        }
        // az akció maga által kiváltott eventek figyelői / indított jobok az akció sorai alá (a jel a `finish`-ben
        // oldódik fel)
        let mark = self.calls.wire_mark(class, method);
        if let Some(last) = lines.last_mut() {
            last.push_str(&mark);
        }
        // amit az akció a projekt saját osztályaiból hív (akció-osztály, service), egy-két szinten
        if let Some(laravel) = self.laravel {
            lines.extend(laravel.call_lines(&self.calls, class, method, &DiskProjectFiles));
        }
        let Some(inertia) = self.inertia else {
            return;
        };
        let mut pages: Vec<&str> = Vec::new();
        for site in inertia.sites() {
            let here = site.file == facts.file && site.caller.as_deref() == Some(method);
            if here
                && !pages.contains(&site.page.as_str())
                && only_page.is_none_or(|p| p == site.page)
            {
                pages.push(&site.page);
            }
        }
        for page in pages.into_iter().take(2) {
            let props = self.page_props(page, Some((facts.file.as_str(), method)));
            self.page_lines(page, &props, lines);
        }
    }

    /// The props the render sites pass (of one action, or of every render site of the page), without repeats.
    fn page_props(&self, page: &str, action: Option<(&str, &str)>) -> Vec<String> {
        let mut props: Vec<String> = Vec::new();
        let Some(inertia) = self.inertia else {
            return props;
        };
        for site in inertia.sites().iter().filter(|site| site.page == page) {
            let here = action.is_none_or(|(file, method)| {
                site.file == file && site.caller.as_deref() == Some(method)
            });
            if !here {
                continue;
            }
            for prop in site.props.iter().flatten() {
                if !props.contains(prop) {
                    props.push(prop.clone());
                }
            }
        }
        props
    }

    /// `page Pages/Events/Show.vue  props: event, can` and `uses Stamp, Dialog`.
    fn page_lines(&self, page: &str, props: &[String], lines: &mut Vec<String>) {
        let link = self.inertia.and_then(|inertia| inertia.resolve(page));
        let Some(link) = link else {
            lines.push(format!("page {page}"));
            return;
        };
        let mut line = format!("page {}", link.short);
        if !link.exists {
            line.push_str(self.lang.pick("  ! file missing", "  ! a fájl hiányzik"));
        }
        if !props.is_empty() {
            line.push_str(&format!("  props: {}", capped(props, MAX_NAMES)));
        }
        lines.push(line);
        if let Some(used) = self.components.get(&link.rel) {
            lines.push(format!("uses {}", capped(used, MAX_NAMES)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn closest_ranks_by_shared_tokens_and_caps_at_five() {
        let all = names(&[
            "route::events.show",
            "route::events.index",
            "route::password.reset",
            "route::events.store",
            "route::events.update",
            "route::events.destroy",
            "route::events.edit",
        ]);
        let near = closest("route::event.show", &all);
        assert_eq!(near.first().map(String::as_str), Some("route::events.show"));
        assert!(near.len() <= MAX_HINTS);
        assert!(closest("zzz", &all).is_empty());
        assert!(closest("route::", &all).is_empty());
    }

    #[test]
    fn caps_lines_and_names_without_cutting_a_name() {
        let lines: Vec<String> = (0..40).map(|n| format!("line {n}")).collect();
        let capped_lines = cap_lines(lines);
        assert_eq!(capped_lines.len(), MAX_LINES);
        assert_eq!(capped_lines.last().map(String::as_str), Some("+11"));
        assert_eq!(capped(&names(&["a", "b", "c"]), 2), "a, b, +1");
    }

    #[test]
    fn the_tip_needs_an_effect_or_a_caller_and_fits_the_line_cap() {
        assert!(has_more(&names(&[
            "action A@b  a.php:3",
            "calls X::y  x.php:9"
        ])));
        assert!(has_more(&names(&["entry run  a.php:3 → fires Placed"])));
        assert!(has_more(&names(&["called by A@b  GET /a"])));
        assert!(has_more(&names(&["  → Placed: L::handle  l.php:9"])));
        assert!(!has_more(&names(&[
            "page Pages/Home.vue  props: a",
            "uses Stamp"
        ])));
        assert!(!has_more(&names(&[
            "class X  x.php:5",
            "entry run  x.php:7"
        ])));
        let many: Vec<String> = (0..40)
            .map(|n| format!("calls X::m{n}  x.php:{n}"))
            .collect();
        assert_eq!(cap_to(many, MAX_LINES - 1).len(), MAX_LINES - 1);
    }

    #[test]
    fn lines_without_a_wire_mark_stay_as_they_are() {
        // jel nélkül a hívásgráf nem nyílik meg (a gyökér nem is létezik)
        let root = Path::new("/nonexistent/callgraph-trace-test");
        let lines = names(&["class X  x.php:5", "entry run  x.php:7"]);
        assert_eq!(expand_wires(root, root, lines.clone()), lines);
    }

    #[test]
    fn unknown_target_is_one_line_with_a_hint() {
        let line = unknown_line(
            "route::shelf.store",
            &names(&["route::shelves.store"]),
            Lang::En,
        );
        assert_eq!(
            line,
            "? unknown target 'route::shelf.store', closest: route::shelves.store"
        );
        assert!(!unknown_line("nothing", &[], Lang::En).contains("closest"));
    }
}
