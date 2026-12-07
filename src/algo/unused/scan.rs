//! A projekt egyszeri átfésülése a jelölt metódusnevekre: hol szerepel a név string-literálként (dinamikus hívás,
//! route, config), `Osztály@metódus` hivatkozásként, név szerinti (ismeretlen fogadójú) hívásként, sablonból
//! (Blade, Vue, JS) hívva, és mely metódusok Eloquent relation-ök. Csak a jelöltek nevei számítanak (`wanted`).

use std::collections::{HashMap, HashSet};

use super::rules::{is_php_source, is_route_file, is_template};
use crate::algo::project::Project;
use crate::index::plain_name;
use crate::locate::rank::is_test_path;
use crate::model::Call;

/// Hol áll egy string-literál.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// `routes/*.php`.
    Route,
    /// Blade, Vue, JS / TS és más nem-PHP fájl.
    Template,
    /// Egyéb PHP-forrás (nem teszt).
    Plain,
}

/// Egy string-literál előfordulása.
#[derive(Debug, Clone)]
pub(super) struct Occurrence {
    /// A fájl sorszáma a projekt `facts` listájában.
    pub file: usize,
    pub container: Option<String>,
    pub place: Place,
}

/// Callable-t (`[$this, 'név']`) váró függvények kisbetűs nevei.
const CALLABLE_FUNCTIONS: &[&str] = &[
    "call_user_func",
    "call_user_func_array",
    "array_map",
    "array_filter",
    "array_walk",
    "array_reduce",
    "usort",
    "uasort",
    "uksort",
    "is_callable",
    "method_exists",
    "fromcallable",
    "forward_static_call",
];

/// Egy előfordulási lista legfeljebb ennyi elemű (a névnek elég pár).
const MAX_OCCURRENCES: usize = 64;

#[derive(Default)]
pub(super) struct Scan {
    /// Kisbetűs név → a név pontos string-literál előfordulásai.
    pub strings: HashMap<String, Vec<Occurrence>>,
    /// (kisbetűs osztály rövid neve, kisbetűs metódus) a `Osztály@metódus` / `Osztály::metódus` stringekből.
    pub class_refs: HashSet<(String, String)>,
    /// Kisbetűs név → a név szerinti (ismeretlen fogadójú), nem teszt PHP-hívások száma.
    pub name_only: HashMap<String, u32>,
    /// Sablonból (Blade, Vue, JS) hívott kisbetűs nevek.
    pub template_calls: HashSet<String>,
    /// (fájl sorszáma, konténer, metódus): az `orm_relation` hívást tartalmazó metódusok.
    pub relations: HashSet<(usize, String, String)>,
    /// (fájl sorszáma, konténer): az osztályban dinamikus hívás vagy callable-t váró függvény van.
    pub dynamic_classes: HashSet<(usize, String)>,
    /// A route-fájlokban van `Route::resource` / `apiResource` jellegű hívás.
    pub resource_routes: bool,
    /// (fájl sorszáma, konténer) → az osztály legalább 3 karakteres, azonosító alakú string-literáljai (kisbetűvel);
    /// a kulcs akkor is megvan, ha az osztályban van string, de egyik sem ilyen.
    pub class_literals: HashMap<(usize, String), Vec<String>>,
}

/// A hívási cél utolsó azonosítója (`$o->total`, `Order::total`, `order.total` → `total`), kisbetűvel.
fn last_identifier(target: &str) -> String {
    target
        .rsplit(['.', '>', ':'])
        .next()
        .unwrap_or(target)
        .trim_end_matches("()")
        .to_ascii_lowercase()
}

fn identifier_like(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// PHP: a névvel hívott, feloldatlan metódushívás (`$order->cancel()`).
fn name_only_call(call: &Call) -> bool {
    call.resolved.is_none()
        && call.on.as_deref().is_some_and(|on| on != "this")
        && matches!(call.kind.as_str(), "method_call" | "nullsafe_method_call")
        && identifier_like(&call.target)
}

/// `App\Billing\Discounts@seasonalDiscount` / `Discounts::seasonal`: (osztály rövid neve, metódus), kisbetűvel.
fn class_reference(value: &str) -> Option<(String, String)> {
    let (class, method) = value.rsplit_once('@').or_else(|| value.rsplit_once("::"))?;
    let method = method.trim();
    let short = class
        .rsplit('\\')
        .find(|part| !part.is_empty())?
        .trim_matches(['\'', '"', ' ']);
    (identifier_like(method) && identifier_like(short))
        .then(|| (short.to_ascii_lowercase(), method.to_ascii_lowercase()))
}

impl Scan {
    pub(super) fn build(project: &Project<'_>, wanted: &HashSet<String>) -> Self {
        let mut scan = Self::default();
        for (index, (path, graph)) in project.facts.iter().enumerate() {
            if is_test_path(path) {
                continue;
            }
            let php = is_php_source(path);
            let place = if php {
                if is_route_file(&project.rel(path)) {
                    Place::Route
                } else {
                    Place::Plain
                }
            } else if is_template(path) {
                Place::Template
            } else {
                // JSON, markdown, stíluslap, más nyelvű forrás: nem hívja a PHP-metódust
                continue;
            };
            let template = place == Place::Template;
            for call in &graph.calls {
                if template {
                    let name = last_identifier(&call.target);
                    if wanted.contains(&name) {
                        scan.template_calls.insert(name);
                    }
                    continue;
                }
                let last = last_identifier(&call.target);
                if (call.category == "dynamic_call" || CALLABLE_FUNCTIONS.contains(&last.as_str()))
                    && let Some(container) = &call.container
                {
                    scan.dynamic_classes
                        .insert((index, plain_name(container).to_owned()));
                }
                if place == Place::Route
                    && matches!(
                        last.as_str(),
                        "resource" | "apiresource" | "resources" | "apiresources" | "singleton"
                    )
                {
                    scan.resource_routes = true;
                }
                if call.category == "orm_relation"
                    && let (Some(container), Some(caller)) = (&call.container, &call.caller)
                {
                    scan.relations.insert((
                        index,
                        plain_name(container).to_owned(),
                        plain_name(caller).to_owned(),
                    ));
                }
                if name_only_call(call) {
                    let name = call.target.to_ascii_lowercase();
                    if wanted.contains(&name) {
                        *scan.name_only.entry(name).or_default() += 1;
                    }
                }
            }
            for lit in &graph.strings {
                let value = lit.value.trim();
                if place == Place::Plain
                    && let Some(container) = lit.container.as_deref()
                {
                    let list = scan
                        .class_literals
                        .entry((index, plain_name(container).to_owned()))
                        .or_default();
                    if value.len() >= 3 && identifier_like(value) && list.len() < 256 {
                        list.push(value.to_ascii_lowercase());
                    }
                }
                if let Some((class, method)) = class_reference(value)
                    && wanted.contains(&method)
                {
                    scan.class_refs.insert((class, method));
                    continue;
                }
                if !identifier_like(value) {
                    continue;
                }
                let name = value.to_ascii_lowercase();
                if !wanted.contains(&name) {
                    continue;
                }
                let list = scan.strings.entry(name).or_default();
                if list.len() < MAX_OCCURRENCES {
                    list.push(Occurrence {
                        file: index,
                        container: lit.container.as_deref().map(|c| plain_name(c).to_owned()),
                        place,
                    });
                }
            }
        }
        scan
    }
}
