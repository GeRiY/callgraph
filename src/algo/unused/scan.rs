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
    pub line: u32,
}

/// Egy név szerinti (feloldatlan fogadójú) hívás.
#[derive(Debug, Clone)]
pub(super) struct NameOnly {
    /// A fájl sorszáma a projekt `facts` listájában.
    pub file: usize,
    pub line: u32,
    /// A fogadó statikusan ismert osztályának kisbetűs rövid neve, ha a fogadó egy keretrendszer-lánc
    /// (`Order::where(…)->get()`: a lánc gyökere az `Order` osztály nem projektbeli statikus metódusa, az eredmény
    /// Builder / `Order` / gyűjtemény): más osztály metódusának nem hívója.
    pub typed: Option<String>,
}

/// A késleltetett lánc gyökere (`App\Models\Order::whereIn>limit` → (`order`, `wherein`)), kisbetűvel.
fn chain_root(chain: &str) -> Option<(String, String)> {
    let root = chain.split('>').next()?;
    let (class, method) = root.rsplit_once("::")?;
    let method = method.trim_end_matches(crate::lang::php::eloquent::MANY_MARK);
    let short = class.rsplit('\\').next()?;
    (identifier_like(short) && identifier_like(method))
        .then(|| (short.to_ascii_lowercase(), method.to_ascii_lowercase()))
}

/// A relation célosztálya az `orm_relation` hívás első argumentumából (`Product::class`, `'App\Models\Product'`),
/// kisbetűs rövid névvel.
fn relation_target(call: &Call) -> Option<String> {
    let first = call.args.as_ref()?.first()?;
    let name = first
        .trim()
        .trim_end_matches("::class")
        .trim_matches(['\'', '"']);
    let short = name.rsplit('\\').next()?;
    identifier_like(short).then(|| short.to_ascii_lowercase())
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
    /// Kisbetűs név → a név szerinti (ismeretlen fogadójú), nem teszt PHP-hívások.
    pub name_only: HashMap<String, Vec<NameOnly>>,
    /// Kisbetűs relation-metódusnév → a relation célosztályainak kisbetűs rövid nevei (`product` → {`product`}):
    /// a `$item->product->isInStock()` a `Product::isInStock` hívója.
    pub relation_targets: HashMap<String, HashSet<String>>,
    /// A projekt osztályainak kisbetűs rövid nevei.
    pub classes: HashSet<String>,
    /// Sablonból (Blade, Vue, JS) hívott kisbetűs nevek.
    pub template_calls: HashSet<String>,
    /// (fájl sorszáma, konténer, metódus): az `orm_relation` hívást tartalmazó metódusok.
    pub relations: HashSet<(usize, String, String)>,
    /// (fájl sorszáma, konténer) → az osztály első dinamikus hívása / callable-t váró függvénye: (a hívás szövege, sor).
    pub dynamic_classes: HashMap<(usize, String), (String, u32)>,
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
        // (kisbetűs rövid osztálynév, kisbetűs metódusnév): a projekt minden metódusa
        let mut methods: HashSet<(String, String)> = HashSet::new();
        for (_, graph) in project.facts {
            for container in &graph.containers {
                scan.classes
                    .insert(plain_name(&container.name).to_ascii_lowercase());
            }
            for method in &graph.methods {
                if let Some(container) = method.container.as_deref() {
                    methods.insert((
                        plain_name(container).to_ascii_lowercase(),
                        plain_name(&method.name).to_ascii_lowercase(),
                    ));
                }
            }
        }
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
                    let what = if call.category == "dynamic_call" {
                        call.target.clone()
                    } else {
                        last.clone()
                    };
                    scan.dynamic_classes
                        .entry((index, plain_name(container).to_owned()))
                        .or_insert((what, call.line));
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
                    if let Some(target) = relation_target(call) {
                        scan.relation_targets
                            .entry(plain_name(caller).to_ascii_lowercase())
                            .or_default()
                            .insert(target);
                    }
                }
                if name_only_call(call) {
                    let name = call.target.to_ascii_lowercase();
                    if wanted.contains(&name) {
                        // a lánc gyökere nem projektbeli metódus (`Order::where`): a fogadó típusa az osztályhoz kötött
                        let typed = call
                            .chain_ref()
                            .and_then(chain_root)
                            .filter(|root| !methods.contains(root))
                            .map(|(class, _)| class);
                        let list = scan.name_only.entry(name).or_default();
                        if list.len() < MAX_OCCURRENCES {
                            list.push(NameOnly {
                                file: index,
                                line: call.line,
                                typed,
                            });
                        }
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
                        line: lit.line,
                    });
                }
            }
        }
        scan
    }
}
