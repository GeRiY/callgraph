//! Tömeges értékadás: `Model::create($request->all())` fillable / guarded nélküli modellen.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::algo::project::Facts;
use crate::locate::rank::is_test_path;
use crate::model::{Call, FileGraph};
use crate::packages::frameworks::laravel::{Model, ModelData, short_class};

/// Az ORM-író hívások nevei: az első argumentum az értékadás forrása.
const WRITES: [&str; 11] = [
    "create",
    "forceCreate",
    "fill",
    "forceFill",
    "update",
    "updateOrCreate",
    "firstOrCreate",
    "firstOrNew",
    "insert",
    "upsert",
    "make",
];

/// A védelmet megkerülő írások: a `$fillable` / `$guarded` nem számít (az `insert` / `upsert` lekérdezés-építő).
const FORCING: [&str; 4] = ["forceCreate", "forceFill", "insert", "upsert"];

/// A kérés-adatot szűrő hívások (kisbetűs, szóköz nélküli szövegben): ha van bennük, az argumentum biztonságos.
const SAFE: [&str; 6] = [
    "validated(",
    "->safe(",
    "->only(",
    "arr::only(",
    "->validate(",
    "->validatewithbag(",
];

/// A szűretlen kérés-adatot adó hívások (a fogadó a `request_like` szerint kérés).
const SOURCES: [&str; 5] = ["->all()", "->input()", "->except(", "->post()", "->query()"];

/// Az oszlopnevek, amelyek tömeges értékadással írva jogosultságot adnak (a súlyosságot emelik).
const SENSITIVE: [&str; 15] = [
    "is_admin",
    "admin",
    "is_super_admin",
    "is_superadmin",
    "is_superuser",
    "is_staff",
    "role",
    "role_id",
    "roles",
    "permissions",
    "password",
    "remember_token",
    "api_token",
    "email_verified_at",
    "verified_at",
];

/// Miért kockázatos az írás.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// A modellnek nincs `$fillable`-je (és a `$guarded` hiányzik vagy üres).
    NoFillable,
    /// `forceCreate` / `forceFill` / `insert` / `upsert`: a modell védelmét megkerüli.
    Forced,
    /// A projekt `Model::unguard()`-ot hív (nem teszt / seeder): a védelem lehet, hogy ki van kapcsolva.
    Unguarded,
}

/// Egy szűretlen kérés-adattal író hívás.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MassFinding {
    /// A fájl útja a gráfban használt alakban.
    pub file: String,
    pub line: u32,
    /// `OrderController@store` (rövid osztálynév, metódus).
    pub holder: String,
    /// `Order::create($request->all())`.
    pub call: String,
    /// A modell teljes osztályneve.
    pub model: String,
    /// Érzékeny oszlopok a modell táblájában (legfeljebb 3).
    pub sensitive: Vec<String>,
    /// Bizonytalan (`?`).
    pub guess: bool,
    pub why: Why,
}

/// Egy osztály (vagy trait) a védelem szempontjából.
struct ClassInfo {
    parent: Option<String>,
    traits: Vec<String>,
    /// `#[Fillable]` / `#[Guarded]` attribútum, `$fillable` property, vagy nem üres `$guarded`.
    protects: bool,
}

/// Az osztály kulcsa: `névtér\Név`, kisbetűsítve.
fn class_key(namespace: Option<&str>, name: &str) -> String {
    match namespace.map(|ns| ns.trim_matches('\\')) {
        Some(ns) if !ns.is_empty() => format!("{ns}\\{name}").to_ascii_lowercase(),
        _ => name.to_ascii_lowercase(),
    }
}

/// Egy típusnév teljes, kisbetűs kulcsa a fájl importjai és névtere szerint.
pub(super) fn resolve(graph: &FileGraph, ty: &str) -> String {
    if let Some(full) = ty.strip_prefix('\\') {
        return full.to_ascii_lowercase();
    }
    let first = ty.split('\\').next().unwrap_or(ty);
    if let Some(full) = graph.imports.get(first) {
        let rest = ty.strip_prefix(first).unwrap_or("");
        return format!("{}{rest}", full.trim_start_matches('\\')).to_ascii_lowercase();
    }
    class_key(graph.namespace.as_deref(), ty)
}

/// A szóközök nélküli, kisbetűs alak (a mintaillesztéshez).
pub(super) fn squeeze(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Nem teszt, nem factory / seeder / migráció (a gyökérhez viszonyított út).
pub(super) fn skipped(rel: &str) -> bool {
    let lower = rel.replace('\\', "/").to_ascii_lowercase();
    is_test_path(&lower)
        || [
            "database/factories/",
            "database/seeders/",
            "database/seeds/",
            "database/migrations/",
        ]
        .iter()
        .any(|dir| lower.contains(dir))
}

/// Az osztályok (és trait-ek) védelmi tényei a `facts`-ból.
fn classes(facts: &[Facts<'_>]) -> HashMap<String, ClassInfo> {
    let mut out: HashMap<String, ClassInfo> = HashMap::new();
    for (_, graph) in facts.iter().filter(|(path, _)| path.ends_with(".php")) {
        for container in &graph.containers {
            let name = container.name.as_str();
            let prop = |wanted: &str| {
                graph.properties.iter().find(|p| {
                    p.container.as_deref() == Some(name) && p.name.trim_start_matches('$') == wanted
                })
            };
            let guards = prop("guarded").is_some_and(|p| {
                let default = p.default.as_deref().map(squeeze);
                !matches!(default.as_deref(), Some("[]" | "array()"))
            });
            let attribute = graph.attributes.iter().any(|site| {
                site.kind == "class"
                    && site.container.as_deref() == Some(name)
                    && site
                        .attributes
                        .iter()
                        .any(|a| matches!(short_class(&a.name), "Fillable" | "Guarded"))
            });
            out.insert(
                class_key(graph.namespace.as_deref(), name),
                ClassInfo {
                    parent: container
                        .extends
                        .as_ref()
                        .and_then(|e| e.first())
                        .map(|e| resolve(graph, e)),
                    traits: container
                        .traits
                        .as_ref()
                        .map(|t| t.iter().map(|t| resolve(graph, t)).collect())
                        .unwrap_or_default(),
                    protects: attribute || guards || prop("fillable").is_some(),
                },
            );
        }
    }
    out
}

/// Védett-e a modell: maga, a traitjei vagy egy őse `$fillable`-t / `$guarded`-et ad.
fn protected(
    key: &str,
    classes: &HashMap<String, ClassInfo>,
    by_key: &HashMap<String, &Model>,
) -> bool {
    let mut key = key.to_owned();
    for _ in 0..10 {
        if by_key
            .get(&key)
            .is_some_and(|m| !m.fillable.is_empty() || !m.guarded.is_empty())
        {
            return true;
        }
        let Some(info) = classes.get(&key) else {
            return false;
        };
        if info.protects
            || info
                .traits
                .iter()
                .any(|t| classes.get(t).is_some_and(|trait_info| trait_info.protects))
        {
            return true;
        }
        match &info.parent {
            Some(parent) => key.clone_from(parent),
            None => return false,
        }
    }
    false
}

/// Egy argumentum kérés-adat forrásból jön-e szűretlenül (`$request->all()`, `request()->all()`, `->input()` kulcs
/// nélkül, `->except(..)`, `Request::all()`); a `validated()` / `safe()` / `only(..)` szűrt.
pub(super) fn unfiltered(arg: &str) -> bool {
    let lower = squeeze(arg);
    if SAFE.iter().any(|safe| lower.contains(safe)) {
        return false;
    }
    if [
        "request::all()",
        "input::all()",
        "request::except(",
        "request::post()",
    ]
    .iter()
    .any(|facade| lower.contains(facade))
    {
        return true;
    }
    SOURCES.iter().any(|pattern| {
        lower
            .match_indices(pattern)
            .any(|(at, _)| request_like(&lower[..at]))
    })
}

/// A `->all()` előtti szöveg egy kérés-objektum (`$request`, `request()`, `$this->request`)?
fn request_like(before: &str) -> bool {
    if before.ends_with("request()") {
        return true;
    }
    let token = before
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next()
        .unwrap_or("");
    token.contains("request") || token == "$req"
}

/// `$változó` (és semmi más)?
fn plain_var(arg: &str) -> Option<&str> {
    let arg = arg.trim();
    let name = arg.strip_prefix('$')?;
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')).then_some(arg)
}

/// A helyi változó utolsó (nem önmagából számolt) értékadása a kód-szakaszban; `Some`, ha az szűretlen kérés-adat.
fn assigned_unfiltered(code: &str, var: &str) -> Option<String> {
    let pattern = format!(r"{}\s*=\s*([^;=][^;]*);", regex::escape(var));
    let regex = Regex::new(&pattern).ok()?;
    let values: Vec<String> = regex
        .captures_iter(code)
        .map(|caps| caps[1].trim().to_owned())
        .collect();
    let var_lower = var.to_ascii_lowercase();
    for value in values.iter().rev() {
        if unfiltered(value) {
            return Some(value.clone());
        }
        let lower = squeeze(value);
        // a szűrés (`Arr::only($data, ..)`) vagy egy másik forrás dönt; csak a saját magából számolt érték lép tovább
        if SAFE.iter().any(|safe| lower.contains(safe)) || !lower.contains(&var_lower) {
            return None;
        }
    }
    None
}

/// A hívás fogadójának modellje: a feloldott osztály (statikus hívás, típusos változó) vagy a `$this->prop` típusa.
fn receiver_model<'m>(
    call: &Call,
    graph: &FileGraph,
    by_key: &HashMap<String, &'m Model>,
) -> Option<&'m Model> {
    if let Some(resolved) = call.resolved.as_deref() {
        let class = resolved
            .rsplit_once("::")
            .map_or(resolved, |(class, _)| class);
        return by_key
            .get(&class.trim_start_matches('\\').to_ascii_lowercase())
            .copied();
    }
    let name = call.on.as_deref()?.strip_prefix("this->")?;
    let property = graph
        .properties
        .iter()
        .find(|p| p.container == call.container && p.name.trim_start_matches('$') == name)?;
    let ty = property.type_hint.as_deref()?.trim_start_matches('?');
    by_key.get(&resolve(graph, ty)).copied()
}

/// A hívás szövege a jelentéshez (`Order::create($request->all())`, `$this->orders->create(..)`).
fn shown(call: &Call, args: &str) -> String {
    if call.kind == "static_call" {
        return format!("{}({args})", call.target);
    }
    let on = match call.on.as_deref() {
        Some("this") => "$this".to_owned(),
        Some(on) if on.starts_with("this->") => format!("${on}"),
        Some(on) if on.starts_with('$') => on.to_owned(),
        _ => "…".to_owned(),
    };
    format!("{on}->{}({args})", call.target)
}

/// A szöveg első `max` karaktere (`…`-tal, ha csonkolt).
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}…")
}

/// Az érzékeny oszlopok a modell táblájában (legfeljebb 3, a séma sorrendjében).
fn sensitive(data: &ModelData, model: &Model) -> Vec<String> {
    data.schema
        .get(&model.table)
        .map(|columns| {
            columns
                .iter()
                .map(|column| column.name.as_str())
                .filter(|name| SENSITIVE.contains(name) || name.ends_with("_admin"))
                .take(3)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// A projekt szűretlen kérés-adattal író hívásai védelem nélküli modelleken. `rel`: a gráfbeli út → a gyökérhez
/// viszonyított; `read`: a fájl szövege (a helyi változó értékadásához; csak ha egy `$változó` az argumentum).
pub(crate) fn scan(
    facts: &[Facts<'_>],
    data: &ModelData,
    rel: &dyn Fn(&str) -> String,
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<MassFinding> {
    if data.models.is_empty() {
        return Vec::new();
    }
    let by_key: HashMap<String, &Model> = data
        .models
        .iter()
        .map(|m| (m.class.trim_start_matches('\\').to_ascii_lowercase(), m))
        .collect();
    let classes = classes(facts);
    let php = || {
        facts
            .iter()
            .filter(|(path, _)| path.ends_with(".php") && !skipped(&rel(path)))
    };
    // `Model::unguard()` (reguard nélkül ugyanabban a fájlban): a védelem globálisan ki lehet kapcsolva
    let calls_named = |graph: &FileGraph, name: &str| {
        graph
            .calls
            .iter()
            .any(|c| c.kind == "static_call" && c.target.rsplit("::").next() == Some(name))
    };
    let unguarded = php().any(|(_, g)| calls_named(g, "unguard") && !calls_named(g, "reguard"));
    let mut out: Vec<MassFinding> = Vec::new();
    let mut seen: HashSet<(String, u32, String)> = HashSet::new();
    for (path, graph) in php() {
        let mut text: Option<Option<String>> = None;
        for call in &graph.calls {
            let name = call.target.rsplit("::").next().unwrap_or(&call.target);
            if !WRITES.contains(&name)
                || !matches!(
                    call.kind.as_str(),
                    "method_call" | "static_call" | "nullsafe_method_call"
                )
            {
                continue;
            }
            let Some(arg) = call.args.as_ref().and_then(|args| args.first()) else {
                continue;
            };
            let Some(model) = receiver_model(call, graph, &by_key) else {
                continue;
            };
            let force = FORCING.contains(&name);
            let key = model.class.trim_start_matches('\\').to_ascii_lowercase();
            let why = if force {
                Why::Forced
            } else if !protected(&key, &classes, &by_key) {
                Why::NoFillable
            } else if unguarded {
                Why::Unguarded
            } else {
                continue;
            };
            // a forrás: közvetlenül a kérés-adat, vagy egy helyi változó utolsó értékadása
            let shown_args = if unfiltered(arg) {
                arg.clone()
            } else if let Some(var) = plain_var(arg) {
                let code = text.get_or_insert_with(|| read(path)).as_deref();
                let Some(code) = code else { continue };
                let start = graph
                    .methods
                    .iter()
                    .find(|m| {
                        m.container == call.container && Some(&m.name) == call.caller.as_ref()
                    })
                    .map_or(1, |m| m.line.max(1));
                let section: String = code
                    .lines()
                    .skip(start as usize - 1)
                    .take((call.line.max(start) - start + 1) as usize)
                    .collect::<Vec<_>>()
                    .join("\n");
                let Some(value) = assigned_unfiltered(&section, var) else {
                    continue;
                };
                format!("{var}←{}", cut(&value, 40))
            } else {
                continue;
            };
            let shown_call = shown(call, &shown_args);
            if !seen.insert((path.to_string(), call.line, shown_call.clone())) {
                continue;
            }
            let container = call.container.as_deref().map(short_class);
            let caller = call.caller.as_deref().unwrap_or("__top__");
            out.push(MassFinding {
                file: (*path).to_owned(),
                line: call.line,
                holder: container.map_or_else(|| caller.to_owned(), |c| format!("{c}@{caller}")),
                call: shown_call,
                model: model.class.clone(),
                sensitive: sensitive(data, model),
                guess: why == Why::Unguarded,
                why,
            });
        }
    }
    out.sort_by(|a, b| {
        (a.file.as_str(), a.line, a.call.as_str()).cmp(&(b.file.as_str(), b.line, b.call.as_str()))
    });
    out
}
