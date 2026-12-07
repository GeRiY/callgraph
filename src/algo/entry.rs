//! Belépési pontok: a definíciók, amelyeket nem a projekt saját kódja hív (keretrendszer, teszt-futtató, futtatókörnyezet),
//! ezért a „nincs hívója” nem jelent halott kódot. A felismerés közelítő: a hívásgráf csomópontjából (név, konténer,
//! fájl, jelzők) és a bejövő bekötés-élekből (`wire_*`) dönt.
//!
//! Közelítések: a route csak ott `Route`, ahol a Laravel-bekötés élt adott (`LinkKind::Route`: controller-csoport,
//! `'X@m'`, Wayfinder); a más úton (pl. `Route::get([X::class, 'm'])`) bekötött akció a route-tábla közvetlen
//! olvasását igényelné (később). Az életciklus- és mágikus-metódus nevek nyelvenként rövid, kézi listák.

use super::graph::{CallGraph, FIRST_WIRE, FLAG_TEST, NodeId};

/// Miért nem „árva” egy definíció a hívások hiányában.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum EntryKind {
    /// Útvonalról hívott controller-akció (bejövő `wire_route` él).
    Route,
    /// Tesztfájl vagy tesztként jelölt metódus.
    Test,
    /// Event-figyelő (bejövő `wire_event` él).
    Listener,
    /// Sorba állított job (bejövő `wire_job` él).
    Job,
    /// Modell-observer (bejövő `wire_observer` él).
    Observer,
    /// Értesítés (`toMail` / `via`; bejövő `wire_notification` él).
    Notification,
    /// Nyelvi / keretrendszer-szintű varázs-metódus: `__construct`, `__invoke`, `__call`, `handle`, `Drop::drop` …
    Magic,
    /// Keretrendszer-életciklus: `boot`, `register`, `mounted`, `setUp`, `viewDidLoad` …
    Lifecycle,
    /// Program belépési pont: konténer nélküli `main`.
    Main,
}

/// A mindig a keretrendszer / futtatókörnyezet által hívott metódusnevek (kisbetűvel).
const MAGIC: [&str; 14] = [
    "__construct",
    "__destruct",
    "__invoke",
    "__call",
    "__callstatic",
    "__get",
    "__set",
    "__tostring",
    "handle",
    "__init__",
    "__new__",
    "__call__",
    "__enter__",
    "__exit__",
];

/// Életciklus-metódusok (kisbetűvel): Laravel provider / PHPUnit / Vue / Angular / UIKit / Android.
const LIFECYCLE: [&str; 21] = [
    "boot",
    "register",
    "setup",
    "teardown",
    "setupbeforeclass",
    "teardownafterclass",
    "mounted",
    "created",
    "beforemount",
    "unmounted",
    "ngoninit",
    "ngondestroy",
    "viewdidload",
    "viewwillappear",
    "applicationdidfinishlaunching",
    "oncreate",
    "onstart",
    "onresume",
    "ondestroy",
    "setuplistener",
    "up",
];

/// A csomópont belépési pont-fajtái (üres: nem az). Leaf-nek nincs.
pub(crate) fn entry_kinds(graph: &CallGraph, node: NodeId) -> Vec<EntryKind> {
    let info = graph.node(node);
    let mut kinds = Vec::new();
    if info.is_leaf() {
        return kinds;
    }
    for (_, edge) in graph.callers(node) {
        let kind = match edge.category.checked_sub(FIRST_WIRE) {
            Some(0) => EntryKind::Listener,
            Some(1) => EntryKind::Observer,
            Some(2) => EntryKind::Job,
            Some(3) => EntryKind::Notification,
            Some(4) => EntryKind::Route,
            _ => continue,
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if info.has(FLAG_TEST) {
        kinds.push(EntryKind::Test);
    }
    let name = info.name.to_ascii_lowercase();
    if MAGIC.contains(&name.as_str()) && (info.container.is_some() || name.starts_with("__")) {
        kinds.push(EntryKind::Magic);
    }
    if info.container.is_some() && LIFECYCLE.contains(&name.as_str()) {
        kinds.push(EntryKind::Lifecycle);
    }
    if info.container.is_none() && &*info.name == "main" {
        kinds.push(EntryKind::Main);
    }
    kinds
}
