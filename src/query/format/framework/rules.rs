//! A framework-nézetek gyűjtői (a callgraph.sh azonos nevű jq-ágainak mása, szekciónként azonos sorrendben).

use super::{at_line, call_site, quoted_line, re, resolved_or_target, site};
use crate::model::{Call, FileGraph};

/// A bind-hívás célja a bekötés szövegével: `bind A → B` (nincs bekötés-adat: csak a cél).
fn with_binding(target: &str, text: Option<&String>) -> String {
    match text {
        Some(text) if !target.contains("::") => format!("{target} {text}"),
        _ => target.to_owned(),
    }
}

/// A fájl bekötéseinek `absztrakció → konkrét` szövege a bind-hívás sora szerint (a bekötés-adatból, forrás nélkül);
/// a closure-bekötésnél `absztrakció → closure (A | B)` (legfeljebb 3 név).
fn bind_texts(g: &FileGraph) -> std::collections::HashMap<u32, String> {
    let short = |key: &str| {
        key.rsplit(['\\', '.', ':'])
            .next()
            .unwrap_or(key)
            .to_owned()
    };
    if g.framework.as_deref() != Some("laravel") {
        return std::collections::HashMap::new();
    }
    let wiring = crate::index::wiring::PhpWiring::of_bindings(&[(g.file.as_str(), g)], &|_| None);
    wiring
        .bindings()
        .iter()
        .filter_map(|binding| {
            let to = match (&binding.concrete_key, binding.closure) {
                (Some(concrete), _) => short(concrete),
                (None, true) if binding.names.is_empty() => "closure".to_owned(),
                (None, true) => {
                    let names: Vec<String> =
                        binding.names.iter().take(3).map(|n| short(n)).collect();
                    let more = if binding.names.len() > 3 {
                        " | …"
                    } else {
                        ""
                    };
                    format!("closure ({}{more})", names.join(" | "))
                }
                (None, false) => return None,
            };
            Some((
                binding.site.1,
                format!("{} → {to}", short(&binding.abstract_key)),
            ))
        })
        .collect()
}
/// A nézetek hívásai: a hivatkozás (`handler`, `X::class`, függvény értékként) nem hívás — nem dispatch, nem
/// regisztráció (`belongsTo(Event::class)` ne legyen `dispatch`).
fn calls(g: &FileGraph) -> impl Iterator<Item = &Call> {
    g.calls.iter().filter(|c| !c.is_reference())
}

/// `events`: csak a valódi kapcsolatok — kiváltás (`X::dispatch`, `->dispatch`, az `event(..)` helper), figyelés
/// (`Event::listen`, `attachListener`, `->on(..)`), kezelő-regisztráció és a Yii `trigger`. Nem sor: a string-literál
/// (`"event_id"`), az `on…` nevű hívás (`onMounted`, `onDelete`), az `event` nevű saját metódus (`$this->event()`,
/// `self::event()`), a `new Event` és a konstans (`self::EVENT`). A kiváltó ↔ figyelő / observer sorokat a
/// `wired::events_finish` adja.
pub(super) fn events(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    let php = g.file.to_ascii_lowercase().ends_with(".php");
    let laravel = g.framework.as_deref() == Some("laravel");
    // a fájl saját `event()` függvénye nem a Laravel-helper
    let own_event = g
        .methods
        .iter()
        .any(|m| m.container.is_none() && m.name == "event");
    let invoked = || calls(g).filter(|c| !matches!(c.kind.as_str(), "new" | "const_fetch"));
    let arrow = |label: &str, c: &Call, out: &mut Vec<String>| {
        out.push(format!(
            "{label}{}  -->  {}  L{}",
            call_site(ns, c),
            c.target,
            c.line
        ));
    };
    // A `Call.target` nem tartalmaz zárójelet; a minták a metódusnévre horgonyoznak.
    let dispatch = re!(r"(?i)(?:^|::|->|\.)dispatch$");
    for c in invoked() {
        let helper = c.target == "event" && c.kind == "func_call" && c.on.is_none() && !own_event;
        if helper || dispatch.is_match(&c.target) {
            arrow("dispatch  ", c, out);
        }
    }
    // Laravel PHP-ben a `->on(..)` idegen kulcs / join / kapcsolat-választó, nem figyelő
    let (listen, on) = (
        re!(r"(?i)Event::listen$|attachListener"),
        re!(r"(?:^|::|->|\.)on$"),
    );
    for c in invoked() {
        if listen.is_match(&c.target) || (!(php && laravel) && on.is_match(&c.target)) {
            arrow("listen    ", c, out);
        }
    }
    let handler = re!(r"(?i)attachEventHandler|detachEventHandler|hasEventHandler");
    for c in invoked().filter(|c| handler.is_match(&c.target)) {
        arrow("handler   ", c, out);
    }
    // a `trigger` csak PHP-ben (Yii) esemény-kiváltás: JS-ben a teszt-eszközök DOM-szimulációja
    for c in invoked().filter(|c| php && c.target == "trigger") {
        out.push(format!(
            "trigger   {}  -->  trigger()  L{}",
            call_site(ns, c),
            c.line
        ));
    }
}

pub(super) fn routes(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    super::routes::collect(g, ns, out);
    let (start, path) = (re!(r"^/|^[A-Z]"), re!(r"(?i)/[a-zA-Z]|api|route"));
    for s in g
        .strings
        .iter()
        .filter(|s| start.is_match(&s.value) && path.is_match(&s.value))
    {
        out.push(quoted_line("path      ", ns, s));
    }
}

pub(super) fn middleware(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    // a metódusnévre horgonyozva: `middleware`, `prependMiddleware`, `pushMiddleware`, `aliasMiddleware`, …
    let call = re!(r"(?i)middleware$");
    for c in calls(g).filter(|c| call.is_match(&c.target)) {
        out.push(at_line("middleware  ", &c.target, ns, c));
    }
    // osztály-sor: csak a `…Middleware` nevű osztály hívásai (a névtér-szegmens nem számít)
    let class_call = re!(r"(?i)(?:^|\\)\w*Middleware::");
    for c in calls(g).filter(|c| class_call.is_match(resolved_or_target(c))) {
        out.push(at_line("class     ", resolved_or_target(c), ns, c));
    }
    let class = re!(r"(?i)Middleware|middleware");
    for s in g.strings.iter().filter(|s| class.is_match(&s.value)) {
        out.push(quoted_line("string    ", ns, s));
    }
}

/// `validation`: csak a valódi validációs források (FormRequest `rules()`, `->validate([..])`, `Validator::make`,
/// Livewire `$rules` / `#[Validate]`), forrásonként egy fejsor (`Osztály::metódus  fájl:sor`) és mezőnként egy sor
/// (`  L12  title: required|string|max:255`). A mezőkhöz a fájl forrása kell (a gráfban nincs kulcs ↔ érték pár):
/// csak az a PHP-fájl olvasódik be, amelynek a gráfja validációt sejtet.
pub(super) fn validation(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    if !may_validate(g) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&g.file) else {
        return;
    };
    validation_lines(g, ns, &text, out);
}

/// Lehet-e a fájlban validációs forrás: `rules` metódus / property, validáló hívás, vagy a `Validate` / `Rule`
/// import (attribútum).
fn may_validate(g: &FileGraph) -> bool {
    if !g.file.to_ascii_lowercase().ends_with(".php") {
        return false;
    }
    let call = re!(r"(?i)Validator::make$|^(?:validate|validateWithBag|validator)$");
    g.methods.iter().any(|m| m.name == "rules")
        || g.properties
            .iter()
            .any(|p| p.name.trim_start_matches('$') == "rules")
        || g.imports.get("Validate").is_some()
        || g.imports.get("Rule").is_some()
        || calls(g).any(|c| call.is_match(&c.target))
}

/// A fájl (`text`: a forrása) validációs forrásai a kimenet soraiként. A kijelölt metódusokra szűkített gráfnál csak
/// a megmaradt metódusok (osztály-szintű forrásnál: osztályok) forrásai.
pub(super) fn validation_lines(g: &FileGraph, ns: &str, text: &str, out: &mut Vec<String>) {
    for source in crate::packages::frameworks::laravel::rule_sources(text) {
        let shown = if source.is_top() {
            true
        } else if source.is_class_level() {
            source
                .container
                .as_deref()
                .is_none_or(|name| g.containers.iter().any(|c| c.name == name))
        } else {
            g.methods.iter().any(|m| m.name == source.method)
        };
        if !shown {
            continue;
        }
        out.push(format!(
            "{}  {}:{}",
            site(
                ns,
                source.container.as_deref(),
                Some(source.method.as_str())
            ),
            g.file,
            source.line
        ));
        for field in &source.fields {
            if field.field.is_empty() {
                out.push(format!("  L{}  {}", field.line, field.rules));
            } else {
                out.push(format!(
                    "  L{}  {}: {}",
                    field.line, field.field, field.rules
                ));
            }
        }
    }
}

/// Eltérés a callgraph-tól: ott a `later\\(` minta bezáratlan zárójelet ad, a jq hibával kilép, és mindig „nincs találat” lesz;
/// itt a szándékolt `later\(` szerepel.
pub(super) fn jobs(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    let call = re!(r"(?i)Queue::push|(?:^|::|->|\.)(?:dispatch\w*|later|pushOn)$");
    for c in calls(g).filter(|c| call.is_match(&c.target)) {
        out.push(at_line("dispatch  ", &c.target, ns, c));
    }
    // a `Handle` nem minta: az `EnsureReaderCard::handle` nem job
    let class = re!(r"(?i)\\Jobs\\|(?:^|\\)\w*(?:Job|Queue)\w*::");
    for c in calls(g).filter(|c| class.is_match(resolved_or_target(c))) {
        out.push(at_line("job       ", resolved_or_target(c), ns, c));
    }
    let string = re!(r"(?i)queue|Queue|job|Job");
    for s in g.strings.iter().filter(|s| string.is_match(&s.value)) {
        out.push(quoted_line("string    ", ns, s));
    }
}

pub(super) fn providers(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    let binds = bind_texts(g);
    let call = re!(
        r"(?i)(?:^|::|->|\.)(?:singleton|scoped|bind|instance|register|boot|loadMigrationsFrom|loadRoutesFrom|publishes|publish|mergeConfigFrom|loadTranslationsFrom|loadViewsFrom)$"
    );
    // Laravelben a regisztráló hívás (`bind`, `boot`, `register` …) csak a service provider osztályokban számít: máshol
    // (egy modell `boot`-ja, egy lekérdezés `bind`-ja) nem szolgáltatás-regisztráció
    let laravel = g.framework.as_deref() == Some("laravel");
    let in_provider = |c: &Call| {
        !laravel
            || g.file.contains("Providers")
            || g.file.ends_with("bootstrap/app.php")
            || c.container.as_deref().is_some_and(|name| {
                name.ends_with("Provider")
                    || g.containers.iter().any(|container| {
                        container.name == name
                            && container
                                .extends
                                .iter()
                                .flatten()
                                .any(|parent| parent.ends_with("ServiceProvider"))
                    })
            })
    };
    for c in calls(g).filter(|c| call.is_match(&c.target) && in_provider(c)) {
        out.push(at_line(
            "provider  ",
            &with_binding(&c.target, binds.get(&c.line)),
            ns,
            c,
        ));
    }
    let class = re!(r"(?i)(?:^|\\)\w*Provider::");
    for c in calls(g).filter(|c| class.is_match(resolved_or_target(c))) {
        out.push(at_line("class     ", resolved_or_target(c), ns, c));
    }
}

pub(super) fn magic(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    let (name, delegates) = (re!(r"^__[a-z]"), re!(r"forwardCallTo|__callStatic"));
    for m in g.methods.iter().filter(|m| name.is_match(&m.name)) {
        let tag = match &m.body {
            Some(body) if delegates.is_match(body) => "  [delegates]",
            _ => "",
        };
        let container = m.container.as_deref().unwrap_or("");
        out.push(format!(
            "magic     {}  in  {ns}{container}  L{}{tag}",
            m.name, m.line
        ));
    }
}

pub(super) fn di(g: &FileGraph, ns: &str, out: &mut Vec<String>) {
    let caller = |c: &crate::model::Call| c.caller.clone().unwrap_or_default();
    let component = re!(r"(?i)components|behaviors|container");
    let binds = bind_texts(g);
    for c in calls(g).filter(|c| component.is_match(&c.target)) {
        out.push(at_line("di        ", &c.target, ns, c));
    }
    let (bind, in_provider) = (
        re!(r"(?i)(?:^|::|->|\.)(?:singleton|scoped|bind|extend|alias)$"),
        re!(r"(?i)^(?:register|boot)"),
    );
    for c in calls(g).filter(|c| bind.is_match(&c.target) && in_provider.is_match(&caller(c))) {
        out.push(at_line(
            "di        ",
            &with_binding(&c.target, binds.get(&c.line)),
            ns,
            c,
        ));
    }
    let factory = re!(r"(?i)^(?:register|boot|create|resolve|get)");
    for c in calls(g).filter(|c| c.kind == "new" && factory.is_match(&caller(c))) {
        out.push(at_line("new       ", &c.target, ns, c));
    }
}

pub(super) fn views(g: &FileGraph, _ns: &str, out: &mut Vec<String>) {
    if !re!(r"(?i)views|template|view|blade|widget").is_match(&g.file) {
        return;
    }
    let line = |label: &str, text: &str, at: u32| format!("{label}{text}  @  {}  L{at}", g.file);
    // Blade-sablon: a nézet-használat (`@extends`, `@include`, `<x-…>`) a valódi gráfból
    if g.file.to_ascii_lowercase().ends_with(".blade.php") {
        for c in calls(g).filter(|c| matches!(c.category.as_str(), "view_use" | "component_use")) {
            out.push(line(
                "view      ",
                &format!("{} {}", c.kind, c.target),
                c.line,
            ));
        }
        return;
    }
    for c in calls(g).filter(|c| c.kind == "method_call" || c.kind == "static_call") {
        out.push(line("view      ", &c.target, c.line));
    }
    let widget = re!(r"(?i)Yii::|Html::|ActiveForm|GridView|DetailView|LinkPager");
    for c in calls(g).filter(|c| widget.is_match(&c.target)) {
        out.push(line("widget    ", &c.target, c.line));
    }
    let variable = re!(r"\$[a-z]");
    for c in calls(g)
        .filter(|c| c.kind == "method_call" && variable.is_match(c.on.as_deref().unwrap_or("")))
    {
        let on = c.on.as_deref().unwrap_or("");
        out.push(line("property  ", &format!("{on}->{}", c.target), c.line));
    }
}
