//! PHP-framework nézetek (`events`, `routes`, `middleware`, `validation`, `jobs`, `providers`, `magic`, `di`, `views`):
//! fájlonként szekciók, mindegyik egy forrást (hívás / string / metódus) regexszel szűr és fix sorsablont tölt ki.
//! Egy nézet = egy gyűjtőfüggvény a `rules.rs`-ben + egy sor a `register`-ben. Kivétel az `inertia` nézet
//! (`inertia.rs`): fájlokon átívelő (PHP render-hívás ↔ page-komponens), a projekt-szintű kötésekből; ugyanígy a
//! `ziggy` nézet (`ziggy.rs`: JS `route('név')` ↔ a Laravel route-tábla) és a `forms` nézet (`forms.rs`: `useForm` ↔ validáció).

mod crossref;
mod filament;
mod forms;
mod inertia;
mod livewire;
mod models;
mod props;
mod route_table;
mod routes;
mod rules;
mod wired;
mod ziggy;

use super::selection::selected;
use super::{Formatter, FormatterRegistry};
use crate::model::{Call, FileGraph, StringLit};
use crate::query::QueryResult;

/// Egyszer fordított regex (a gyűjtők fájlonként futnak).
macro_rules! re {
    ($pattern:literal) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($pattern).expect("érvényes regex"));
        &*RE
    }};
}
pub(crate) use re;

type Collect = fn(&FileGraph, &str, &mut Vec<String>);

pub(super) struct RuleView {
    /// Az üres kimenet szövege: (angol, magyar).
    empty: (&'static str, &'static str),
    collect: Collect,
}

impl Formatter for RuleView {
    fn format(&self, rows: &[QueryResult], lang: crate::i18n::Lang) -> String {
        let mut lines = Vec::new();
        for row in rows {
            let graph = selected(row);
            let ns = graph
                .namespace
                .as_ref()
                .map(|n| format!("{n}\\"))
                .unwrap_or_default();
            (self.collect)(&graph, &ns, &mut lines);
        }
        // A callgraph a jq-kimenetet $(…)-ba veszi: a záró sortörések levágódnak, az echo egyet tesz vissza.
        let text = lines.join("\n");
        let text = text.trim_end_matches('\n');
        if text.is_empty() {
            format!("{}\n", lang.pick(self.empty.0, self.empty.1))
        } else {
            format!("{text}\n")
        }
    }
}

pub(super) fn register(registry: &mut FormatterRegistry) {
    type Empty = (&'static str, &'static str);
    let views: [(&'static str, Empty, Collect); 5] = [
        (
            "validation",
            ("(no validation matches)", "(nincs validation találat)"),
            rules::validation,
        ),
        (
            "providers",
            (
                "(no service provider matches)",
                "(nincs service provider találat)",
            ),
            rules::providers,
        ),
        (
            "magic",
            ("(no magic method matches)", "(nincs magic method találat)"),
            rules::magic,
        ),
        (
            "di",
            ("(no DI container matches)", "(nincs DI container találat)"),
            rules::di,
        ),
        (
            "views",
            (
                "(no view/template matches)",
                "(nincs view/template találat)",
            ),
            rules::views,
        ),
    ];
    for (name, empty, collect) in views {
        registry.register(name, Box::new(RuleView { empty, collect }));
    }
    // a Laravel-tényekkel (drótozás, route-tábla) kiegészülő nézetek
    let with_facts: [(&'static str, Empty, Collect, wired::Finish); 3] = [
        (
            "events",
            (
                "(no event/listener matches)",
                "(nincs event/listener találat)",
            ),
            rules::events,
            wired::events_finish,
        ),
        (
            "middleware",
            ("(no middleware matches)", "(nincs middleware találat)"),
            rules::middleware,
            wired::middleware_finish,
        ),
        (
            "jobs",
            ("(no job/queue matches)", "(nincs job/queue találat)"),
            rules::jobs,
            wired::jobs_finish,
        ),
    ];
    for (name, empty, collect, finish) in with_facts {
        registry.register(
            name,
            Box::new(wired::WiredView {
                empty,
                collect,
                finish,
            }),
        );
    }
    registry.register("routes", Box::new(route_table::RoutesView));
    registry.register("inertia", Box::new(inertia::InertiaView));
    registry.register("ziggy", Box::new(ziggy::ZiggyView));
    registry.register("forms", Box::new(forms::FormsView));
    registry.register("models", Box::new(models::ModelsView));
    registry.register("i18n", Box::new(crossref::I18nView));
    registry.register("classes", Box::new(crossref::ClassesView));
    registry.register("props", Box::new(props::PropsView));
    registry.register("livewire", Box::new(livewire::LivewireView));
    registry.register("filament", Box::new(filament::FilamentView));
}

/// `<ns><container|__top__>::<caller>` — a hívás helye.
fn call_site(ns: &str, call: &Call) -> String {
    site(ns, call.container.as_deref(), call.caller.as_deref())
}

fn string_site(ns: &str, s: &StringLit) -> String {
    site(ns, s.container.as_deref(), s.caller.as_deref())
}

fn site(ns: &str, container: Option<&str>, caller: Option<&str>) -> String {
    format!(
        "{ns}{}::{}",
        container.unwrap_or("__top__"),
        caller.unwrap_or("")
    )
}

/// A `resolved // target` (a feloldott cél, ha van).
fn resolved_or_target(call: &Call) -> &str {
    call.resolved.as_deref().unwrap_or(&call.target)
}

/// `<címke><szöveg>  @  <hely>  L<sor>` — a legtöbb hívás-szekció sora.
fn at_line(label: &str, text: &str, ns: &str, call: &Call) -> String {
    format!("{label}{text}  @  {}  L{}", call_site(ns, call), call.line)
}

/// `<címke>"<érték>"  <hely>  L<sor>` — a string-szekciók sora.
fn quoted_line(label: &str, ns: &str, s: &StringLit) -> String {
    format!(
        "{label}\"{}\"  {}  L{}",
        s.value,
        string_site(ns, s),
        s.line
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FileGraphBuilder;

    use crate::i18n::Lang;

    const VIEWS: [&str; 9] = [
        "events",
        "routes",
        "middleware",
        "validation",
        "jobs",
        "providers",
        "magic",
        "di",
        "views",
    ];

    fn render_empty(lang: Lang) -> Vec<(&'static str, String)> {
        let row = QueryResult::new(FileGraphBuilder::new("app/views/x.php").build(), None);
        let mut registry = FormatterRegistry::default().in_lang(lang);
        register(&mut registry);
        VIEWS
            .iter()
            .map(|name| {
                let text = registry.render(name, std::slice::from_ref(&row)).unwrap();
                (*name, text)
            })
            .collect()
    }

    #[test]
    fn every_view_compiles_its_patterns_and_reports_empty() {
        for (name, text) in render_empty(Lang::En) {
            assert!(
                text.starts_with("(no ") && text.ends_with(" matches)\n"),
                "{name}: {text}"
            );
        }
    }

    fn render(name: &str, graph: FileGraph) -> String {
        let row = QueryResult::new(graph, None);
        let mut registry = FormatterRegistry::default().in_lang(Lang::En);
        register(&mut registry);
        registry.render(name, std::slice::from_ref(&row)).unwrap()
    }

    /// Csak kapcsolat-sorok: az `event(..)` helper és a `dispatch` kiváltás, az `Event::listen` figyelés; a saját
    /// `event` metódus, a konstans, a `new Event`, és Laravel PHP-ben az `->on(..)` / `->onDelete(..)` nem.
    #[test]
    fn events_view_keeps_relations_and_drops_helpers() {
        let mut graph = FileGraphBuilder::new("app/Http/Desk.php").build();
        graph.framework = Some("laravel".to_owned());
        let at = |call: Call, line: u32| {
            call.at(line)
                .within(Some("Desk".into()), Some("run".into()))
        };
        let on = |mut call: Call, receiver: &str| {
            call.on = Some(receiver.to_owned());
            call
        };
        let calls = [
            Call::new("func_call", "event", "global_helper"),
            Call::new("static_call", "Loaned::dispatch", "static_call"),
            on(Call::new("method_call", "event", "internal_helper"), "this"),
            Call::new("static_call", "self::event", "static_call"),
            Call::new("const_fetch", "self::EVENT", "internal_helper"),
            Call::new("new", "Event", "model_use"),
            on(Call::new("method_call", "on", "external_call"), "<expr>"),
            on(
                Call::new("method_call", "onDelete", "external_call"),
                "<expr>",
            ),
            Call::new("static_call", "Event::listen", "framework_use"),
        ];
        for (line, call) in (5u32..).zip(calls) {
            graph.calls.push(at(call, line));
        }
        assert_eq!(
            render("events", graph),
            "dispatch  Desk::run  -->  event  L5\n\
             dispatch  Desk::run  -->  Loaned::dispatch  L6\n\
             listen    Desk::run  -->  Event::listen  L13\n"
        );
    }

    /// JS-ben az `.on(..)` figyelés és a `dispatch` kiváltás marad; a `trigger` (teszt-eszköz), az `on…` nevű hook
    /// és a `new Event` nem.
    #[test]
    fn events_view_in_js_keeps_on_and_dispatch_only() {
        let mut graph = FileGraphBuilder::new("resources/js/app.ts").build();
        let targets = [
            ("call", "bus.on"),
            ("call", "store.dispatch"),
            ("call", "trigger"),
            ("call", "onMounted"),
            ("new", "Event"),
        ];
        for (line, (kind, target)) in (1u32..).zip(targets) {
            let call = Call::new(kind, target, "external_call");
            graph
                .calls
                .push(call.at(line).within(None, Some("setup".into())));
        }
        assert_eq!(
            render("events", graph),
            "dispatch  __top__::setup  -->  store.dispatch  L2\n\
             listen    __top__::setup  -->  bus.on  L1\n"
        );
    }

    /// A `validation` sorai: forrásonként fejsor (`hely  fájl:sor`), mezőnként egy sor; a kijelölésből kimaradt
    /// metódus forrása nem jelenik meg (itt a gráfban nincs `rules` metódus), a fájl-szintű hívásé igen.
    #[test]
    fn validation_lines_group_fields_under_their_source() {
        let text = "<?php\nclass R {\n    public function rules() {\n        return ['a' => 'required'];\n    }\n}\n$request->validate([\n    'q' => ['nullable', 'string'],\n    'email' => 'required|email',\n]);\n";
        let graph = FileGraphBuilder::new("app/x.php").build();
        let mut lines = Vec::new();
        rules::validation_lines(&graph, "", text, &mut lines);
        assert_eq!(
            lines,
            vec![
                "__top__::__top__  app/x.php:7",
                "  L8  q: nullable|string",
                "  L9  email: required|email",
            ]
        );
    }

    /// Nem PHP-fájl és validációt nem sejtető gráf: a fájl be sem olvasódik, a nézet üres.
    #[test]
    fn validation_view_skips_non_php_files() {
        let mut graph = FileGraphBuilder::new("resources/js/Login.vue").build();
        let call = Call::new("call", "validate", "external_call");
        graph
            .calls
            .push(call.at(3).within(None, Some("submit".into())));
        assert_eq!(render("validation", graph), "(no validation matches)\n");
    }

    #[test]
    fn inertia_view_without_bindings_reports_empty() {
        let row = QueryResult::new(FileGraphBuilder::new("app/x.php").build(), None);
        for (lang, want) in [
            (Lang::En, "(no Inertia page matches)\n"),
            (Lang::Hu, "(nincs Inertia-oldal találat)\n"),
        ] {
            let mut registry = FormatterRegistry::default().in_lang(lang);
            register(&mut registry);
            let text = registry
                .render("inertia", std::slice::from_ref(&row))
                .unwrap();
            assert_eq!(text, want);
        }
    }

    #[test]
    fn ziggy_view_without_bindings_reports_empty() {
        let row = QueryResult::new(FileGraphBuilder::new("app/x.php").build(), None);
        for (lang, want) in [
            (Lang::En, "(no Laravel routes found)\n"),
            (Lang::Hu, "(nincs Laravel route találat)\n"),
        ] {
            let mut registry = FormatterRegistry::default().in_lang(lang);
            register(&mut registry);
            let text = registry
                .render("ziggy", std::slice::from_ref(&row))
                .unwrap();
            assert_eq!(text, want);
        }
    }

    #[test]
    fn forms_view_without_bindings_reports_empty() {
        let row = QueryResult::new(FileGraphBuilder::new("app/x.php").build(), None);
        for (lang, want) in [
            (Lang::En, "(no Inertia forms found)\n"),
            (Lang::Hu, "(nincs Inertia-űrlap találat)\n"),
        ] {
            let mut registry = FormatterRegistry::default().in_lang(lang);
            register(&mut registry);
            let text = registry
                .render("forms", std::slice::from_ref(&row))
                .unwrap();
            assert_eq!(text, want);
        }
    }

    #[test]
    fn i18n_and_classes_views_without_bindings_report_empty() {
        let row = QueryResult::new(FileGraphBuilder::new("app/x.php").build(), None);
        for (name, lang, want) in [
            ("i18n", Lang::En, "(no translation files found)\n"),
            ("i18n", Lang::Hu, "(nincs nyelvfájl találat)\n"),
            ("classes", Lang::En, "(no stylesheet classes found)\n"),
            ("classes", Lang::Hu, "(nincs stíluslap-osztály találat)\n"),
        ] {
            let mut registry = FormatterRegistry::default().in_lang(lang);
            register(&mut registry);
            let text = registry.render(name, std::slice::from_ref(&row)).unwrap();
            assert_eq!(text, want);
        }
    }

    #[test]
    fn empty_views_keep_the_hungarian_text() {
        for (name, text) in render_empty(Lang::Hu) {
            assert!(
                text.starts_with("(nincs ") && text.ends_with("találat)\n"),
                "{name}: {text}"
            );
        }
    }
}
