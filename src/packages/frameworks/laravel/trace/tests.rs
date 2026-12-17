use super::*;

#[test]
fn uri_pattern_accepts_params_and_trailing_slashes() {
    assert!(uri_fits("/events/{event}", "/events/7"));
    assert!(uri_fits("/events/{event}/", "/events/{event}"));
    assert!(!uri_fits("/events/{event}", "/events"));
    assert!(!uri_fits("/events/new", "/events/7"));
}

#[test]
fn method_line_needs_the_whole_name() {
    let text = "<?php\nclass A {\n  function showAll() {}\n  public function show() {}\n}";
    assert_eq!(method_line(text, "show"), 4);
    assert_eq!(method_line(text, "gone"), 1);
}

use super::super::tests::{MemFiles, call, graph, root};
use crate::model::{Container, Method};

/// Egy PHP-osztály gráfja: (metódus, sor, láthatóság) hármasok és a hívások.
fn class_graph(
    rel: &str,
    namespace: &str,
    name: &str,
    kind: &str,
    methods: &[(&str, u32, &str)],
    calls: Vec<Call>,
) -> FileGraph {
    let mut out = graph(&format!("/p/{rel}"), None, &[], calls);
    out.namespace = Some(namespace.to_owned());
    out.containers.push(Container {
        kind: kind.to_owned(),
        name: name.to_owned(),
        line: 5,
        end_line: 90,
        is_abstract: None,
        is_final: None,
        extends: None,
        implements: None,
        traits: None,
        doc: None,
    });
    for (method, line, visibility) in methods {
        out.methods.push(Method {
            container: Some(name.to_owned()),
            name: (*method).to_owned(),
            line: *line,
            end_line: None,
            visibility: Some((*visibility).to_owned()),
            is_static: false,
            is_abstract: false,
            kind: None,
            params: Vec::new(),
            return_type: None,
            doc_types: None,
            doc: None,
            body: None,
        });
    }
    out
}

/// Egy hívás a `class` osztály `method` metódusából.
fn from(
    class: &str,
    method: &str,
    kind: &str,
    target: &str,
    resolved: Option<&str>,
    line: u32,
) -> Call {
    let category = if resolved.is_none() && kind == "method_call" {
        "internal_helper"
    } else {
        "external_call"
    };
    let mut out = call(kind, target, resolved, category, line);
    out.container = Some(class.to_owned());
    out.caller = Some(method.to_owned());
    out
}

const CONTROLLER: &str = "App\\Http\\Controllers\\RegistrationController";

/// Controller → akció-osztály → (statikus segéd, interfészen át hívott service), értesítéssel és jobbal.
fn app_calls() -> AppCalls {
    let controller = class_graph(
        "app/Http/Controllers/RegistrationController.php",
        "App\\Http\\Controllers",
        "RegistrationController",
        "class",
        &[("destroy", 10, "public"), ("event", 18, "private")],
        vec![
            from(
                "RegistrationController",
                "destroy",
                "method_call",
                "event",
                None,
                11,
            ),
            from(
                "RegistrationController",
                "destroy",
                "method_call",
                "handle",
                Some("App\\Actions\\CancelRegistration::handle"),
                12,
            ),
            from(
                "RegistrationController",
                "destroy",
                "method_call",
                "user",
                Some("Illuminate\\Http\\Request::user"),
                12,
            ),
            // a saját segédmetódus hívása az akció hatásköréhez tartozik
            from(
                "RegistrationController",
                "event",
                "static_call",
                "Audit::log",
                Some("App\\Services\\Audit::log"),
                20,
            ),
        ],
    );
    let action = class_graph(
        "app/Actions/CancelRegistration.php",
        "App\\Actions",
        "CancelRegistration",
        "class",
        &[("handle", 9, "public"), ("guard", 30, "private")],
        vec![
            from(
                "CancelRegistration",
                "handle",
                "method_call",
                "hasStarted",
                Some("App\\Models\\Event::hasStarted"),
                11,
            ),
            from(
                "CancelRegistration",
                "handle",
                "static_call",
                "NotifyOrganizers::send",
                Some("App\\Actions\\NotifyOrganizers::send"),
                14,
            ),
            from(
                "CancelRegistration",
                "handle",
                "new",
                "RegistrationChanged",
                Some("App\\Notifications\\RegistrationChanged"),
                14,
            ),
            from(
                "CancelRegistration",
                "handle",
                "method_call",
                "deliver",
                Some("App\\Contracts\\Mailer::deliver"),
                16,
            ),
        ],
    );
    let mut notify = class_graph(
        "app/Actions/NotifyOrganizers.php",
        "App\\Actions",
        "NotifyOrganizers",
        "class",
        &[("send", 7, "public")],
        // feloldatlan statikus hívás: az osztály a fájl `use`-aiból
        vec![from(
            "NotifyOrganizers",
            "send",
            "static_call",
            "PingJob::dispatch",
            None,
            8,
        )],
    );
    notify
        .imports
        .insert("PingJob".to_owned(), "App\\Jobs\\PingJob".to_owned());
    let contract = class_graph(
        "app/Contracts/Mailer.php",
        "App\\Contracts",
        "Mailer",
        "interface",
        &[("deliver", 6, "public")],
        Vec::new(),
    );
    let mut mailer = class_graph(
        "app/Services/SmtpMailer.php",
        "App\\Services",
        "SmtpMailer",
        "class",
        &[("deliver", 8, "public")],
        Vec::new(),
    );
    mailer.containers[0].implements = Some(vec!["App\\Contracts\\Mailer".to_owned()]);
    let audit = class_graph(
        "app/Services/Audit.php",
        "App\\Services",
        "Audit",
        "class",
        &[("log", 6, "public")],
        Vec::new(),
    );
    let job = class_graph(
        "app/Jobs/PingJob.php",
        "App\\Jobs",
        "PingJob",
        "class",
        &[("handle", 6, "public")],
        Vec::new(),
    );
    let mut calls = AppCalls::default();
    for (rel, graph) in [
        (
            "app/Http/Controllers/RegistrationController.php",
            &controller,
        ),
        ("app/Actions/CancelRegistration.php", &action),
        ("app/Actions/NotifyOrganizers.php", &notify),
        ("app/Contracts/Mailer.php", &contract),
        ("app/Services/SmtpMailer.php", &mailer),
        ("app/Services/Audit.php", &audit),
        ("app/Jobs/PingJob.php", &job),
        // a `vendor/` osztályai nem követhetők
        ("vendor/acme/Audit.php", &audit),
    ] {
        calls.add_file(rel, graph);
    }
    calls
}

fn laravel_with_route() -> (Laravel, MemFiles) {
    let web = "<?php\nRoute::delete('registrations/{id}', [RegistrationController::class, 'destroy'])->name('registrations.destroy');\n";
    let files = MemFiles::new(&[("routes/web.php", web)]);
    let routes = graph(
        "/p/routes/web.php",
        None,
        &[("RegistrationController", CONTROLLER)],
        Vec::new(),
    );
    let path = root().join("routes/web.php");
    let mut laravel = Laravel::new(&root());
    laravel.scan([(path.as_path(), &routes)], &files, false);
    (laravel, files)
}

#[test]
fn an_action_follows_resolved_project_calls_two_levels_deep() {
    let calls = app_calls();
    let (laravel, files) = laravel_with_route();
    let lines = laravel.call_lines(&calls, CONTROLLER, "destroy", &files);
    assert_eq!(
        lines,
        vec![
            "calls CancelRegistration::handle  app/Actions/CancelRegistration.php:9 → notifies RegistrationChanged",
            "  calls NotifyOrganizers::send  app/Actions/NotifyOrganizers.php:7 → dispatches PingJob",
            "  calls SmtpMailer::deliver  app/Services/SmtpMailer.php:8",
            "calls Audit::log  app/Services/Audit.php:6",
        ]
    );
    // a rövid név is jó, ha egyértelmű; ismeretlen osztálynál nincs sor
    assert_eq!(
        laravel.call_lines(&calls, "RegistrationController", "destroy", &files),
        lines
    );
    assert!(
        laravel
            .call_lines(&calls, "Nope", "destroy", &files)
            .is_empty()
    );
}

#[test]
fn the_wire_mark_is_only_on_lines_of_methods_that_may_fire_and_only_when_asked() {
    let mut calls = app_calls();
    let (laravel, files) = laravel_with_route();
    // jelölés nélkül (alapállapot) nincs jel
    assert_eq!(calls.wire_mark("NotifyOrganizers", "send"), "");
    calls.mark_wires();
    // a jobot indító metódus sora: jel, az osztály teljes neve, jel, a hatáskör metódusai
    assert_eq!(
        calls.wire_mark("NotifyOrganizers", "send"),
        "\u{1}App\\Actions\\NotifyOrganizers\u{1}send"
    );
    // értesítés-példányosítás nem event / job; ismeretlen osztálynál sincs jel
    assert_eq!(calls.wire_mark("CancelRegistration", "handle"), "");
    assert_eq!(calls.wire_mark("Nope", "handle"), "");
    let lines = laravel.call_lines(&calls, CONTROLLER, "destroy", &files);
    assert_eq!(
        lines[1],
        "  calls NotifyOrganizers::send  app/Actions/NotifyOrganizers.php:7 → dispatches PingJob\u{1}App\\Actions\\NotifyOrganizers\u{1}send"
    );
    assert!(!lines[0].contains(WIRE_MARK), "{lines:?}");
}

#[test]
fn triggers_are_event_and_dispatch_calls_and_event_or_job_instances() {
    let trigger = |kind: &str, target: &str, resolved: Option<&str>| {
        is_trigger(&from("X", "run", kind, target, resolved, 5))
    };
    assert!(trigger("func_call", "event", None));
    assert!(trigger("func_call", "dispatch", None));
    assert!(trigger("static_call", "PingJob::dispatch", None));
    assert!(trigger("static_call", "Event::dispatch", None));
    assert!(trigger("method_call", "dispatchSync", None));
    assert!(trigger("new", "Placed", Some("App\\Events\\Placed")));
    assert!(!trigger(
        "new",
        "Changed",
        Some("App\\Notifications\\Changed")
    ));
    assert!(!trigger("func_call", "config", None));
    assert!(!trigger("method_call", "save", None));
}

#[test]
fn a_class_target_traces_its_entry_methods_and_callers() {
    let calls = app_calls();
    let (laravel, files) = laravel_with_route();
    let expected = [
        "class CancelRegistration  app/Actions/CancelRegistration.php:5",
        "entry handle  app/Actions/CancelRegistration.php:9 → notifies RegistrationChanged",
        "calls NotifyOrganizers::send  app/Actions/NotifyOrganizers.php:7 → dispatches PingJob",
        "calls SmtpMailer::deliver  app/Services/SmtpMailer.php:8",
        "called by RegistrationController@destroy  DELETE /registrations/{id}",
    ];
    for target in [
        "CancelRegistration",
        "App\\Actions\\CancelRegistration",
        "CancelRegistration::handle",
        "CancelRegistration@handle",
    ] {
        assert_eq!(
            laravel.class_trace(&calls, target, &files),
            Some(expected.iter().map(|line| (*line).to_owned()).collect()),
            "{target}"
        );
    }
    // az interfészen át hívott megvalósító hívója is látszik
    let mailer = laravel.class_trace(&calls, "SmtpMailer", &files).unwrap();
    assert_eq!(
        mailer,
        vec![
            "class SmtpMailer  app/Services/SmtpMailer.php:5",
            "entry deliver  app/Services/SmtpMailer.php:8",
            "called by CancelRegistration@handle",
        ]
    );
    assert_eq!(
        laravel.class_trace(&calls, "CancelRegistration::nope", &files),
        None
    );
    assert_eq!(laravel.class_trace(&calls, "Nope", &files), None);
    assert_eq!(laravel.class_trace(&calls, "Pages/Home.vue", &files), None);
}

#[test]
fn call_lines_are_capped() {
    let mut calls = AppCalls::default();
    let mut hub_calls = Vec::new();
    for n in 0..10u32 {
        let service = format!("S{n}");
        let target = format!("App\\Services\\S{n}::go");
        hub_calls.push(from(
            "Hub",
            "run",
            "method_call",
            "go",
            Some(&target),
            10 + n,
        ));
        let leaf = format!("App\\Services\\T{n}::go");
        let graph = class_graph(
            &format!("app/Services/S{n}.php"),
            "App\\Services",
            &service,
            "class",
            &[("go", 6, "public")],
            vec![from(&service, "go", "method_call", "go", Some(&leaf), 7)],
        );
        calls.add_file(&format!("app/Services/S{n}.php"), &graph);
        let graph = class_graph(
            &format!("app/Services/T{n}.php"),
            "App\\Services",
            &format!("T{n}"),
            "class",
            &[("go", 6, "public")],
            Vec::new(),
        );
        calls.add_file(&format!("app/Services/T{n}.php"), &graph);
    }
    let hub = class_graph(
        "app/Hub.php",
        "App",
        "Hub",
        "class",
        &[("run", 8, "public")],
        hub_calls,
    );
    calls.add_file("app/Hub.php", &hub);
    let laravel = Laravel::new(&root());
    let lines = laravel.call_lines(&calls, "App\\Hub", "run", &MemFiles::new(&[]));
    // szintenként legfeljebb 6 követett hívás (6 + 6 sor), ebből 7 marad és egy összegző sor
    assert_eq!(lines.len(), MAX_CALL_LINES);
    assert_eq!(lines[0], "calls S0::go  app/Services/S0.php:6");
    assert_eq!(lines[1], "  calls T0::go  app/Services/T0.php:6");
    assert_eq!(lines.last().map(String::as_str), Some("calls +5"));
}

#[test]
fn a_route_names_its_client_callers_certain_first() {
    let (laravel, _) = laravel_with_route();
    let rel = "resources/js/api/registrations.ts";
    let source = "import axios from 'axios';\nexport const drop = (id) => axios.delete(`/registrations/${id}`);\nexport const dropFirst = () => axios.delete('/registrations/1');\n";
    let files = MemFiles::new(&[(rel, source)]);
    let http = |caller: &str, line: u32| {
        Call::new("method_call", "axios.delete", "http_call")
            .at(line)
            .within(Some("registrations".to_owned()), Some(caller.to_owned()))
            .resolved(Some("axios::axios.delete".to_owned()))
    };
    let mut client = graph(
        &format!("/p/{rel}"),
        Some(rel),
        &[],
        vec![http("drop", 2), http("dropFirst", 3)],
    );
    // a szűkített gráfban a hívás sorának string-literálja jelzi, hogy van mit kiolvasni a forrásból
    for line in [2, 3] {
        client.strings.push(crate::model::StringLit {
            container: Some("registrations".to_owned()),
            caller: None,
            line,
            end_line: None,
            value: "/registrations/1".to_owned(),
            inline: false,
        });
    }
    let page_rel = "resources/js/Pages/List.vue";
    let page = graph(
        &format!("/p/{page_rel}"),
        Some(page_rel),
        &[],
        vec![
            Call::new("func_call", "dropFirst", "module_use")
                .at(9)
                .within(Some("List".to_owned()), Some("remove".to_owned()))
                .resolved(Some(format!("{rel}::dropFirst"))),
        ],
    );
    let mut calls = AppCalls::default();
    calls.add_client(rel, &root().join(rel), &client, &files);
    calls.add_client(page_rel, &root().join(page_rel), &page, &files);
    let route = &laravel.route_table()[0];
    // a literál szegmens a `{id}` helyén biztos (elöl, a hívójával), a sablon-literál `?`
    assert_eq!(
        laravel.called_from(&calls, route).as_deref(),
        Some(
            "called from resources/js/api/registrations.ts:3 dropFirst ← List.vue:9 remove · ? resources/js/api/registrations.ts:2 drop"
        )
    );
    // kliens-hívó nélkül nincs sor
    assert_eq!(laravel.called_from(&AppCalls::default(), route), None);
}
