//! Az út-keresés tesztjei: kézzel épített, többfájlos PHP-gráf.

use super::*;
use crate::model::{Call, Container, FileGraph, FileGraphBuilder, Method};

fn class(name: &str) -> Container {
    Container {
        kind: "class".to_owned(),
        name: name.to_owned(),
        line: 1,
        end_line: 99,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    }
}

fn method(container: &str, name: &str, line: u32) -> Method {
    Method {
        container: Some(container.to_owned()),
        name: name.to_owned(),
        line,
        end_line: Some(line + 2),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: None,
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    }
}

/// Egy hívás: (cél, feloldott, fogadó, sor).
type Spec<'a> = (&'a str, Option<&'a str>, Option<&'a str>, u32);

/// Egy `App` névterű fájl egy osztállyal, egy metódussal (az 5. soron) és a hívásaival.
fn file(path: &str, class_name: &str, name: &str, calls: &[Spec<'_>]) -> (String, FileGraph) {
    let mut builder = FileGraphBuilder::new(path);
    builder.namespace_if_unset(Some("App".to_owned()));
    builder.container(class(class_name));
    builder.method(method(class_name, name, 5));
    for &(target, resolved, on, line) in calls {
        let (kind, category) = if on.is_some() {
            ("method_call", "external_call")
        } else {
            ("static_call", "static_call")
        };
        builder.call(
            Call::new(kind, target, category)
                .at(line)
                .within(Some(class_name.to_owned()), Some(name.to_owned()))
                .resolved(resolved.map(str::to_owned))
                .on(on.map(str::to_owned)),
        );
    }
    (path.to_owned(), builder.build())
}

/// `Ctl::store` → `Svc::charge` / `Alt::run` → `Deep::go`; a `C0::m` → … → `C4::m` lánc; `Guessy::start` → (név
/// szerint) `Mailer::deliver`.
fn project() -> CallGraph {
    let mut files = vec![
        file(
            "/p/app/Ctl.php",
            "Ctl",
            "store",
            &[
                ("Svc::charge", Some("App\\Svc::charge"), None, 10),
                ("Alt::run", Some("App\\Alt::run"), None, 11),
            ],
        ),
        file(
            "/p/app/Svc.php",
            "Svc",
            "charge",
            &[("Deep::go", Some("App\\Deep::go"), None, 7)],
        ),
        file(
            "/p/app/Alt.php",
            "Alt",
            "run",
            &[("Deep::go", Some("App\\Deep::go"), None, 8)],
        ),
        file("/p/app/Deep.php", "Deep", "go", &[]),
        file(
            "/p/app/Guessy.php",
            "Guessy",
            "start",
            &[("deliver", None, Some("$m"), 6)],
        ),
        file("/p/app/Mailer.php", "Mailer", "deliver", &[]),
    ];
    for n in 0..5 {
        let next = format!("App\\C{}::m", n + 1);
        let calls: Vec<Spec<'_>> = if n < 4 {
            vec![("C::m", Some(next.as_str()), None, 9)]
        } else {
            Vec::new()
        };
        files.push(file(
            &format!("/p/app/C{n}.php"),
            &format!("C{n}"),
            "m",
            &calls,
        ));
    }
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

fn id(graph: &CallGraph, key: &str) -> Vec<NodeId> {
    vec![graph.node_of(key).unwrap_or_else(|| panic!("{key}"))]
}

fn labels(graph: &CallGraph, path: &Found) -> Vec<String> {
    path.nodes.iter().map(|&n| def_label(graph, n)).collect()
}

fn ident(path: &str) -> String {
    path.to_owned()
}

#[test]
fn the_shortest_certain_paths_are_found_with_their_alternatives() {
    let graph = project();
    let Outcome::Paths { paths, guess, .. } = find(
        &graph,
        &id(&graph, "App\\Ctl::store"),
        &id(&graph, "App\\Deep::go"),
        6,
    ) else {
        panic!("path expected");
    };
    assert!(!guess);
    assert_eq!(paths.len(), 2);
    assert!(paths.iter().all(|p| p.hops() == 2 && p.guesses() == 0));
    let chains: Vec<Vec<String>> = paths.iter().map(|p| labels(&graph, p)).collect();
    assert!(chains.contains(&vec![
        "Ctl::store".into(),
        "Svc::charge".into(),
        "Deep::go".into()
    ]));
    assert!(chains.contains(&vec![
        "Ctl::store".into(),
        "Alt::run".into(),
        "Deep::go".into()
    ]));
    // a hívási hely a hívó fájlja és sora
    let first = &paths[0];
    assert_eq!(graph.file(first.edges[0].call_site.0), "/p/app/Ctl.php");
    assert!([10, 11].contains(&first.edges[0].call_site.1));
}

#[test]
fn the_depth_limit_decides_whether_a_path_exists() {
    let graph = project();
    let (from, to) = (id(&graph, "App\\C0::m"), id(&graph, "App\\C4::m"));
    assert!(matches!(
        find(&graph, &from, &to, 3),
        Outcome::Missing { .. }
    ));
    let Outcome::Paths { paths, .. } = find(&graph, &from, &to, 4) else {
        panic!("a 4-hop path fits depth 4");
    };
    assert_eq!(paths.len(), 1);
    assert_eq!(paths[0].hops(), 4);
}

#[test]
fn a_name_only_edge_is_used_only_when_no_certain_path_exists_and_is_marked() {
    let graph = project();
    let Outcome::Paths { paths, guess, .. } = find(
        &graph,
        &id(&graph, "App\\Guessy::start"),
        &id(&graph, "App\\Mailer::deliver"),
        6,
    ) else {
        panic!("guess path expected");
    };
    assert!(guess);
    assert_eq!(paths[0].hops(), 1);
    assert_eq!(paths[0].guesses(), 1);
    let outcome = Outcome::Paths {
        paths,
        guess: true,
        must: None,
    };
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        "path Guessy::start → Mailer::deliver  (1 hop; ? = name-only guess)"
    );
    assert!(lines[1].ends_with(":6 ?"), "{text}");
}

#[test]
fn without_a_path_the_frontier_is_the_deepest_reached_nodes() {
    let graph = project();
    let outcome = find(
        &graph,
        &id(&graph, "App\\Ctl::store"),
        &id(&graph, "App\\Mailer::deliver"),
        6,
    );
    let Outcome::Missing { frontier, capped } = &outcome else {
        panic!("no path expected");
    };
    assert!(!capped);
    let names: Vec<String> = frontier.iter().map(|&n| def_label(&graph, n)).collect();
    assert_eq!(names, ["Deep::go", "Svc::charge", "Alt::run"]);
    let text = render(
        &graph,
        &outcome,
        ("Ctl::store", "Mailer::deliver"),
        6,
        &ident,
        Lang::En,
    );
    assert!(
        text.starts_with("? no path Ctl::store → Mailer::deliver within depth 6\n"),
        "{text}"
    );
    assert!(
        text.contains("reached: Deep::go /p/app/Deep.php:5"),
        "{text}"
    );
    assert!(
        text.contains("(--depth 8 / callers Mailer::deliver)"),
        "{text}"
    );
}

#[test]
fn the_rendered_path_lists_call_sites_the_definition_and_alternatives() {
    let graph = project();
    let outcome = find(
        &graph,
        &id(&graph, "App\\Ctl::store"),
        &id(&graph, "App\\Deep::go"),
        6,
    );
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "path Ctl::store → Deep::go  (2 hops)", "{text}");
    assert!(lines[1].starts_with("1. Ctl::store "), "{text}");
    assert!(lines[1].contains("/p/app/Ctl.php:1"), "{text}");
    assert!(lines[3].ends_with("/p/app/Deep.php:5"), "{text}");
    assert!(lines[4].starts_with("alt: Ctl::store → "), "{text}");
    assert_eq!(lines.len(), 5, "{text}");
}

#[test]
fn a_one_hop_path_counts_hops_in_the_language_of_the_output() {
    let graph = project();
    let outcome = find(
        &graph,
        &id(&graph, "App\\Svc::charge"),
        &id(&graph, "App\\Deep::go"),
        6,
    );
    let hu = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::Hu);
    assert!(
        hu.starts_with("path Svc::charge → Deep::go  (1 ugrás)"),
        "{hu}"
    );
    let en = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    assert!(
        en.starts_with("path Svc::charge → Deep::go  (1 hop)"),
        "{en}"
    );
}

const HTTP_POST: &str = "Illuminate\\Support\\Facades\\Http::post";

/// `Pay::run` → `Gate::charge` (`Http::post` a 7., `Log::info` a 8. soron); a `Pay::run` maga is ír a cache-be.
fn effects_project() -> CallGraph {
    let files = [
        file(
            "/p/app/Pay.php",
            "Pay",
            "run",
            &[
                ("Gate::charge", Some("App\\Gate::charge"), None, 6),
                (
                    "Cache::put",
                    Some("Illuminate\\Support\\Facades\\Cache::put"),
                    None,
                    7,
                ),
            ],
        ),
        file(
            "/p/app/Gate.php",
            "Gate",
            "charge",
            &[
                ("Http::post", Some(HTTP_POST), None, 7),
                (
                    "Log::info",
                    Some("Illuminate\\Support\\Facades\\Log::info"),
                    None,
                    8,
                ),
            ],
        ),
    ];
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

#[test]
fn the_path_ends_with_the_direct_effects_of_the_target() {
    let graph = effects_project();
    let outcome = find(
        &graph,
        &id(&graph, "App\\Pay::run"),
        &id(&graph, "App\\Gate::charge"),
        6,
    );
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "path Pay::run → Gate::charge  (1 hop)", "{text}");
    assert!(lines[2].ends_with("/p/app/Gate.php:5"), "{text}");
    // a cél saját hatásai, a sorszám a cél fájljában
    assert_eq!(
        lines[3], "   ⇒ http Http::post :7 · log Log::info :8",
        "{text}"
    );
    assert_eq!(lines.len(), 4, "{text}");
}

#[test]
fn an_effect_kind_target_gives_the_path_to_the_call_site_of_the_effect() {
    let graph = effects_project();
    let start = id(&graph, "App\\Pay::run");
    let text = render_kind(
        &graph,
        &start,
        Effect::Http,
        "Pay::run",
        6,
        &ident,
        Lang::En,
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "path Pay::run → http  (1 hop)", "{text}");
    assert!(
        lines[1].starts_with("1. Pay::run ") && lines[1].ends_with("/p/app/Pay.php:6"),
        "{text}"
    );
    // az utolsó lépés helye a hatás hívási helye, nem a definíció sora
    assert!(
        lines[2].starts_with("2. Gate::charge ") && lines[2].ends_with("/p/app/Gate.php:7"),
        "{text}"
    );
    assert_eq!(lines[3], "   ⇒ http Http::post :7", "{text}");
    assert_eq!(lines.len(), 4, "{text}");
    // a kezdő maga a hordozó: 0 ugrás
    let own = render_kind(
        &graph,
        &start,
        Effect::Cache,
        "Pay::run",
        6,
        &ident,
        Lang::En,
    );
    assert_eq!(
        own,
        "path Pay::run → cache  (0 hops)\n1. Pay::run /p/app/Pay.php:7\n   ⇒ cache Cache::put :7\n"
    );
    // nincs ilyen hatás: egy sor
    let none = render_kind(
        &graph,
        &start,
        Effect::Mail,
        "Pay::run",
        6,
        &ident,
        Lang::En,
    );
    assert_eq!(
        none,
        "? no mail effect reachable from Pay::run within depth 6  (trace Pay::run --effects)\n"
    );
}

#[test]
fn an_effect_kind_with_many_holders_shows_at_most_three_paths() {
    let names = ["A", "B", "C", "D"];
    let keys: Vec<String> = names.iter().map(|n| format!("App\\{n}::send")).collect();
    let calls: Vec<Spec<'_>> = keys
        .iter()
        .enumerate()
        .map(|(n, key)| ("X::send", Some(key.as_str()), None, 6 + n as u32))
        .collect();
    let mut files = vec![file("/p/app/Hub.php", "Hub", "go", &calls)];
    for name in names {
        files.push(file(
            &format!("/p/app/{name}.php"),
            name,
            "send",
            &[("Http::post", Some(HTTP_POST), None, 7)],
        ));
    }
    let graph = CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)));
    let start = id(&graph, "App\\Hub::go");
    let text = render_kind(&graph, &start, Effect::Http, "Hub::go", 6, &ident, Lang::En);
    let paths = text.lines().filter(|l| l.starts_with("path ")).count();
    assert_eq!(paths, 3, "{text}");
    assert_eq!(
        text.lines().last(),
        Some("… +1 more with http  (trace Hub::go --effects)"),
        "{text}"
    );
}

// --- kötelező pontok (`must pass`) ---

/// `Top::run` → `Hub::go` → `Left::a` / `Right::b` → `End::finish`; a `bypass` igaz: a `Top::run` név szerint
/// (`$m->finish()`) közvetlenül is hívja a célt.
fn choke_project(bypass: bool) -> CallGraph {
    let mut top: Vec<Spec<'_>> = vec![("Hub::go", Some("App\\Hub::go"), None, 6)];
    if bypass {
        top.push(("finish", None, Some("$m"), 7));
    }
    let files = [
        file("/p/app/Top.php", "Top", "run", &top),
        file(
            "/p/app/Hub.php",
            "Hub",
            "go",
            &[
                ("Left::a", Some("App\\Left::a"), None, 6),
                ("Right::b", Some("App\\Right::b"), None, 7),
            ],
        ),
        file(
            "/p/app/Left.php",
            "Left",
            "a",
            &[("End::finish", Some("App\\End::finish"), None, 6)],
        ),
        file(
            "/p/app/Right.php",
            "Right",
            "b",
            &[("End::finish", Some("App\\End::finish"), None, 6)],
        ),
        file("/p/app/End.php", "End", "finish", &[]),
    ];
    CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)))
}

#[test]
fn alternative_paths_end_with_the_method_every_path_goes_through() {
    let graph = choke_project(false);
    let outcome = find_with_must(
        &graph,
        &id(&graph, "App\\Top::run"),
        &id(&graph, "App\\End::finish"),
        6,
    );
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.iter().any(|l| l.starts_with("alt: ")), "{text}");
    assert_eq!(lines.last(), Some(&"must pass: Hub::go :5"), "{text}");
    let hu = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::Hu);
    assert!(hu.ends_with("minden úton: Hub::go :5\n"), "{hu}");
}

#[test]
fn without_a_common_method_the_alternatives_say_none() {
    let graph = project();
    let outcome = find_with_must(
        &graph,
        &id(&graph, "App\\Ctl::store"),
        &id(&graph, "App\\Deep::go"),
        6,
    );
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    assert!(text.ends_with("\nmust pass: none\n"), "{text}");
}

#[test]
fn a_single_path_does_not_repeat_itself_as_must_pass() {
    let graph = project();
    let outcome = find_with_must(
        &graph,
        &id(&graph, "App\\C0::m"),
        &id(&graph, "App\\C4::m"),
        6,
    );
    let Outcome::Paths { must, paths, .. } = &outcome else {
        panic!("path expected");
    };
    assert_eq!(paths.len(), 1);
    let names: Vec<String> = must
        .iter()
        .flatten()
        .map(|m| def_label(&graph, m.node))
        .collect();
    assert_eq!(names, ["C1::m", "C2::m", "C3::m"]);
    // az úttal egyező lista helyett a rövid alak
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    assert!(text.ends_with("\nmust pass: every step\n"), "{text}");
    // 1 ugrás: nincs mit mondani
    let direct = find_with_must(
        &graph,
        &id(&graph, "App\\C0::m"),
        &id(&graph, "App\\C1::m"),
        6,
    );
    let text = render(&graph, &direct, ("a", "b"), 6, &ident, Lang::En);
    assert!(!text.contains("must pass"), "{text}");
}

#[test]
fn a_must_pass_point_a_name_only_call_can_bypass_is_uncertain() {
    let graph = choke_project(true);
    let outcome = find_with_must(
        &graph,
        &id(&graph, "App\\Top::run"),
        &id(&graph, "App\\End::finish"),
        6,
    );
    let text = render(&graph, &outcome, ("a", "b"), 6, &ident, Lang::En);
    // a biztos utak mind a `Hub::go`-n mennek át, a találgatott `$m->finish()` megkerüli
    assert!(
        text.starts_with("path Top::run → End::finish  (3 hops)\n"),
        "{text}"
    );
    assert_eq!(
        text.lines().last(),
        Some("must pass: Hub::go :5 ?"),
        "{text}"
    );
}

#[test]
fn an_effect_kind_names_the_common_point_of_all_its_call_sites() {
    let files = [
        file(
            "/p/app/Pay.php",
            "Pay",
            "run",
            &[("Svc::place", Some("App\\Svc::place"), None, 6)],
        ),
        file(
            "/p/app/Svc.php",
            "Svc",
            "place",
            &[
                ("A::send", Some("App\\A::send"), None, 6),
                ("B::send", Some("App\\B::send"), None, 7),
            ],
        ),
        file(
            "/p/app/A.php",
            "A",
            "send",
            &[("Http::post", Some(HTTP_POST), None, 7)],
        ),
        file(
            "/p/app/B.php",
            "B",
            "send",
            &[("Http::post", Some(HTTP_POST), None, 8)],
        ),
    ];
    let graph = CallGraph::build(files.iter().map(|(path, graph)| (path.as_str(), graph)));
    let start = id(&graph, "App\\Pay::run");
    let text = render_kind(
        &graph,
        &start,
        Effect::Http,
        "Pay::run",
        6,
        &ident,
        Lang::En,
    );
    let paths = text.lines().filter(|l| l.starts_with("path ")).count();
    assert_eq!(paths, 2, "{text}");
    assert_eq!(
        text.lines().last(),
        Some("must pass: Svc::place :5"),
        "{text}"
    );
    // a kezdő után azonnal szétágazik: nincs közös pont
    let split = render_kind(
        &graph,
        &id(&graph, "App\\Svc::place"),
        Effect::Http,
        "Svc::place",
        6,
        &ident,
        Lang::En,
    );
    assert!(split.ends_with("\nmust pass: none\n"), "{split}");
    // egyetlen hordozó, egyetlen út: az út maga mondja meg, nincs külön sor
    let one = render_kind(
        &graph,
        &id(&graph, "App\\A::send"),
        Effect::Http,
        "A::send",
        6,
        &ident,
        Lang::En,
    );
    assert!(!one.contains("must pass"), "{one}");
}

#[test]
fn several_targets_share_only_their_common_must_pass_points() {
    let graph = choke_project(false);
    let must = dominators::must_pass(
        &graph,
        &id(&graph, "App\\Top::run"),
        &[
            graph.node_of("App\\Left::a").unwrap(),
            graph.node_of("App\\Right::b").unwrap(),
        ],
    )
    .unwrap();
    let names: Vec<String> = must.iter().map(|m| def_label(&graph, m.node)).collect();
    assert_eq!(names, ["Hub::go"]);
    assert!(must.iter().all(|m| m.sure));
    // elérhetetlen cél: nincs válasz
    let none = dominators::must_pass(
        &graph,
        &id(&graph, "App\\End::finish"),
        &id(&graph, "App\\Top::run"),
    );
    assert!(none.is_none());
}
