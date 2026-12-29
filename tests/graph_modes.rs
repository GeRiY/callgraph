//! Gráf-módok: `trace <cél> --effects` (mellékhatások) és `trace <A> --to <B>` (hívás-út) a CLI-n és az MCP `trace`
//! eszközén. A fixture a `tests/fixtures/web/laravel_app` másolata + extra fájlok (a fixtúrát nem módosítjuk).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// Ideiglenes projekt; a gyorsítótár is benne él.
struct Project(PathBuf);

fn unique_dir() -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "callgraph-graph-modes-{id}-{}-{n}",
        std::process::id()
    ))
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

impl Project {
    /// A Laravel + Inertia fixture másolata, plusz (vagy felülírva) az `extra` fájlok.
    fn laravel(extra: &[(&str, &str)]) -> Self {
        let root = unique_dir();
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/web/laravel_app"),
            &root,
        );
        for (path, text) in extra {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn trace(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("trace")
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_OUT_LIMIT")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A sor, amelyik az adott hatás-szóval kezdődik.
fn line<'a>(out: &'a str, effect: &str) -> &'a str {
    out.lines()
        .find(|l| l.starts_with(effect))
        .unwrap_or_else(|| panic!("no '{effect}' line in:\n{out}"))
}

const ORDER_ROUTES: &str = "<?php\n\nuse App\\Http\\Controllers\\OrderController;\nuse Illuminate\\Support\\Facades\\Route;\n\nRoute::post('/orders', [OrderController::class, 'store'])->name('orders.store');\n";

const ORDER_CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use App\\Mail\\ReceiptMail;
use App\\Services\\Gateway;
use App\\Services\\LoanDesk;
use Illuminate\\Support\\Facades\\Mail;

class OrderController extends Controller
{
    public function store(LoanDesk $desk, Gateway $gateway, array $data)
    {
        $desk->checkout($data, 'web');
        $gateway->charge(5);
        Mail::to('a@example.com')->send(new ReceiptMail());
        $thing->delete();

        return redirect('/');
    }
}
";

const GATEWAY: &str = "<?php

namespace App\\Services;

use Illuminate\\Support\\Facades\\Http;

class Gateway
{
    public function charge(int $amount): void
    {
        Http::post('https://pay.example/charge', ['amount' => $amount]);
    }
}
";

const RECEIPT_MAIL: &str = "<?php

namespace App\\Mail;

class ReceiptMail
{
}
";

/// Rendelés-route: controller → szolgáltatás (mentés + esemény + figyelő) → HTTP-hívás + levél + ismeretlen fogadó.
fn orders() -> Project {
    Project::laravel(&[
        ("routes/web.php", ORDER_ROUTES),
        ("app/Http/Controllers/OrderController.php", ORDER_CONTROLLER),
        ("app/Services/Gateway.php", GATEWAY),
        ("app/Mail/ReceiptMail.php", RECEIPT_MAIL),
    ])
}

#[test]
fn a_route_reaches_db_event_listener_mail_and_http_with_file_and_line() {
    let project = orders();
    let out = project.trace(&["route::orders.store", "--effects"]);
    assert!(
        out.starts_with("effects of OrderController::store  (depth 5; "),
        "{out}"
    );
    // a service mentése (a fogadó típusa lehet ismeretlen: akkor `?::save`)
    let write = line(&out, "db write");
    assert!(write.contains("app/Services/LoanDesk.php:13"), "{out}");
    // az esemény a figyelőjével, a figyelő hatása is látszik
    let event = line(&out, "event");
    assert!(
        event.contains("BookLoaned → SendLoanReceipt::handle  app/Services/LoanDesk.php:15"),
        "{out}"
    );
    assert!(
        line(&out, "log").contains("app/Listeners/SendLoanReceipt.php:16"),
        "{out}"
    );
    let mail = line(&out, "mail");
    assert!(
        mail.contains("Mail::to ReceiptMail  app/Http/Controllers/OrderController.php:16"),
        "{out}"
    );
    assert!(
        line(&out, "http").contains("Http::post  app/Services/Gateway.php:11"),
        "{out}"
    );
    assert!(out.lines().count() <= 25, "{out}");
}

#[test]
fn an_unknown_receiver_write_is_marked_as_a_guess() {
    let project = orders();
    let out = project.trace(&["OrderController::store", "--effects"]);
    // `$thing->delete()`: a fogadó ismeretlen, az írás csak találgatás
    let write = line(&out, "db write");
    assert!(
        write.contains("?::delete  app/Http/Controllers/OrderController.php:17 ?"),
        "{out}"
    );
    // a név szerinti, besorolatlan hívások (`->send`) a láblécben
    let footer = out
        .lines()
        .find(|l| l.contains("name-only call"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(footer.starts_with("? "), "{out}");
    assert!(
        footer.contains(" not followed (->") && footer.contains(".php:"),
        "{out}"
    );
    // a `file::method` alak ugyanazt adja
    let by_file = project.trace(&[
        "app/Http/Controllers/OrderController.php::store",
        "--effects",
    ]);
    assert!(
        by_file.starts_with("effects of OrderController::store"),
        "{by_file}"
    );
}

#[test]
fn depth_limits_how_far_the_effects_are_followed() {
    let project = orders();
    let shallow = project.trace(&["route::orders.store", "--effects", "--depth", "1"]);
    assert!(shallow.contains("(depth 1; "), "{shallow}");
    // a controller maga levelez; a service és a gateway hatásai a mélységen túl vannak
    assert!(line(&shallow, "mail").contains("OrderController.php:16"));
    assert!(!shallow.contains("\nhttp"), "{shallow}");
    assert!(!shallow.contains("\nevent"), "{shallow}");
    assert!(shallow.contains("beyond depth 1"), "{shallow}");
    let deep = project.trace(&["route::orders.store", "--effects", "--depth=2"]);
    assert!(line(&deep, "http").contains("Gateway.php:11"), "{deep}");
    // a határ 8: a nagyobb érték erre szorul
    let capped = project.trace(&["route::orders.store", "--effects", "--depth", "50"]);
    assert!(capped.contains("(depth 8; "), "{capped}");
}

#[test]
fn the_shelf_route_shows_a_model_write_and_a_queued_job() {
    let project = Project::laravel(&[]);
    let out = project.trace(&["route:POST:/shelves", "--effects"]);
    assert!(
        out.starts_with("effects of ShelfController::store  (depth 5; "),
        "{out}"
    );
    assert!(
        line(&out, "db write")
            .contains("Shelf::create  app/Http/Controllers/ShelfController.php:30"),
        "{out}"
    );
    let queue = line(&out, "queue");
    assert!(queue.contains("BuildOverdueDigest"), "{out}");
    assert!(queue.contains("ShelfController.php:31"), "{out}");
}

#[test]
fn an_unknown_target_is_one_hint_line_and_hungarian_labels_follow_the_language() {
    let project = orders();
    let out = project.trace(&["Nope::missing", "--effects"]);
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("? unknown target 'Nope::missing'"), "{out}");
    let hu = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["trace", "route::orders.store", "--effects", "--project"])
        .arg(&project.0)
        .current_dir(&project.0)
        .env("CALLGRAPH_LANG", "hu")
        .env("CALLGRAPH_UPDATE_CHECK", "0")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    let hu = String::from_utf8(hu.stdout).unwrap();
    assert!(
        hu.starts_with("hatások: OrderController::store  (mélység 5; "),
        "{hu}"
    );
}

/// Az MCP-szerver egy munkamenete a projekt-gyökérben.
struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Session {
    fn start(dir: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("mcp")
            .current_dir(dir)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("callgraph mcp starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut session = Self {
            child,
            stdin,
            stdout,
        };
        session.send(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        );
        session.response(1);
        session.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        session
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn response(&mut self, id: u64) -> Value {
        loop {
            let mut text = String::new();
            assert!(
                self.stdout.read_line(&mut text).unwrap() > 0,
                "server closed"
            );
            let value: Value = serde_json::from_str(&text).unwrap();
            if value["id"] == json!(id) {
                return value;
            }
        }
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.response(id)["result"].clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_mcp_trace_tool_has_effects_and_depth_and_returns_the_cli_text() {
    let project = orders();
    let mut session = Session::start(&project.0);
    let list = session.request(2, "tools/list", json!({}));
    let trace = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "trace")
        .expect("trace tool");
    let properties = &trace["inputSchema"]["properties"];
    assert!(properties.get("effects").is_some(), "{properties}");
    assert!(properties.get("depth").is_some(), "{properties}");
    let result = session.request(
        3,
        "tools/call",
        json!({"name": "trace", "arguments": {"target": "route::orders.store", "effects": true, "depth": 3}}),
    );
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with("effects of OrderController::store  (depth 3; "),
        "{result}"
    );
    assert!(
        line(text, "mail").contains("OrderController.php:16"),
        "{text}"
    );
    // `effects` nélkül a szokásos feladat-szelet
    let slice = session.request(
        4,
        "tools/call",
        json!({"name": "trace", "arguments": {"target": "route::orders.store"}}),
    );
    let slice = slice["content"][0]["text"].as_str().unwrap_or_default();
    assert!(!slice.starts_with("effects of"), "{slice}");
}

#[test]
fn the_mcp_trace_tool_takes_one_or_several_to_targets() {
    let project = orders();
    let mut session = Session::start(&project.0);
    let call = |session: &mut Session, id: u64, to: Value| {
        let result = session.request(
            id,
            "tools/call",
            json!({"name": "trace", "arguments": {"target": "OrderController::store", "to": to}}),
        );
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    // egy cél (string): a szokásos irányított út; a lista: az összekötő fa mindhárom szimbólummal
    let single = call(&mut session, 2, json!("Gateway::charge"));
    assert!(
        single.starts_with("path OrderController::store → Gateway::charge  (1 hop)"),
        "{single}"
    );
    let tree = call(
        &mut session,
        3,
        json!(["Gateway::charge", "LoanDesk::checkout"]),
    );
    assert!(
        tree.starts_with("connect 3 symbols · 3 nodes · 2 hops"),
        "{tree}"
    );
    assert!(
        tree.contains("Gateway::charge") && tree.contains("LoanDesk::checkout"),
        "{tree}"
    );
}

const REFUND_ROUTES: &str = "<?php\n\nuse App\\Http\\Controllers\\RefundController;\nuse Illuminate\\Support\\Facades\\Route;\n\nRoute::post('/refunds', [RefundController::class, 'store'])->name('refunds.store');\n";

const REFUND_CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use App\\Events\\RefundRequested;

class RefundController extends Controller
{
    public function store()
    {
        event(new RefundRequested());

        return redirect('/');
    }
}
";

const REFUND_EVENT: &str = "<?php

namespace App\\Events;

class RefundRequested
{
}
";

/// A figyelő a `Listeners` névtérben van, de nem az `app/Listeners` alatt, és nincs regisztrálva.
const REFUND_LISTENER: &str = "<?php

namespace App\\Refunds\\Listeners;

use App\\Events\\RefundRequested;
use Illuminate\\Support\\Facades\\Log;

class LogRefund
{
    public function handle(RefundRequested $event): void
    {
        Log::info('refund');
    }
}
";

#[test]
fn a_listener_found_only_by_its_type_hint_outside_app_listeners_is_a_guess() {
    let project = Project::laravel(&[
        ("routes/web.php", REFUND_ROUTES),
        (
            "app/Http/Controllers/RefundController.php",
            REFUND_CONTROLLER,
        ),
        ("app/Events/RefundRequested.php", REFUND_EVENT),
        ("app/Refunds/Listeners/LogRefund.php", REFUND_LISTENER),
    ]);
    let out = project.trace(&["route::refunds.store", "--effects"]);
    assert!(
        line(&out, "event").contains(
            "RefundRequested → LogRefund::handle  app/Http/Controllers/RefundController.php:11 ?"
        ),
        "{out}"
    );
    assert!(
        line(&out, "log").contains("Log::info  app/Refunds/Listeners/LogRefund.php:12 ?"),
        "{out}"
    );
}

// --- `trace <A> --to <B>`: hívás-út ---

#[test]
fn a_certain_path_through_a_service_shows_the_call_sites() {
    let project = orders();
    let out = project.trace(&["OrderController::store", "--to", "LoanDesk::checkout"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0], "path OrderController::store → LoanDesk::checkout  (1 hop)",
        "{out}"
    );
    // a hívó sora a hívási hely (a controller 14. sora), a végén a definíció sora
    assert!(
        lines[1].starts_with("1. OrderController::store ")
            && lines[1].ends_with("app/Http/Controllers/OrderController.php:14"),
        "{out}"
    );
    assert!(
        lines[2].starts_with("2. LoanDesk::checkout ")
            && lines[2].ends_with("app/Services/LoanDesk.php:10"),
        "{out}"
    );
    assert!(!out.contains(" ?"), "{out}");
    // a route-név ugyanarra a kezdőpontra oldódik fel
    let by_route = project.trace(&["route::orders.store", "--to", "LoanDesk::checkout"]);
    assert_eq!(by_route, out);
}

#[test]
fn a_path_through_an_event_shows_the_wiring_hop() {
    let project = orders();
    let out = project.trace(&["route::orders.store", "--to", "SendLoanReceipt::handle"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0], "path OrderController::store → SendLoanReceipt::handle  (2 hops)",
        "{out}"
    );
    assert!(
        lines[2].starts_with("2. LoanDesk::checkout ")
            && lines[2].ends_with("app/Services/LoanDesk.php:15"),
        "{out}"
    );
    // az `Event::listen` regisztráció helye (EventServiceProvider 19. sor) a hop során
    assert_eq!(
        lines[3], "   event BookLoaned → (app/Providers/EventServiceProvider.php:19)",
        "{out}"
    );
    assert!(
        lines[4].ends_with("app/Listeners/SendLoanReceipt.php:9"),
        "{out}"
    );
    assert!(lines.len() <= 10, "{out}");
}

#[test]
fn a_listener_found_only_by_its_type_hint_gives_a_guess_path_marked_with_a_question_mark() {
    let project = Project::laravel(&[
        ("routes/web.php", REFUND_ROUTES),
        (
            "app/Http/Controllers/RefundController.php",
            REFUND_CONTROLLER,
        ),
        ("app/Events/RefundRequested.php", REFUND_EVENT),
        ("app/Refunds/Listeners/LogRefund.php", REFUND_LISTENER),
    ]);
    let out = project.trace(&["route::refunds.store", "--to", "LogRefund::handle"]);
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines[0].starts_with("path RefundController::store → LogRefund::handle  (1 hop; ? = "),
        "{out}"
    );
    assert!(
        lines[1].ends_with("app/Http/Controllers/RefundController.php:11 ?"),
        "{out}"
    );
    assert_eq!(lines[2], "   event RefundRequested →", "{out}");
}

#[test]
fn without_a_path_one_line_and_the_nearest_reached_methods_are_shown() {
    let project = orders();
    // fordítva nincs hívás: a checkout-ból a controllerbe nem vezet út
    let out = project.trace(&["LoanDesk::checkout", "--to", "OrderController::store"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0], "? no path LoanDesk::checkout → OrderController::store within depth 6",
        "{out}"
    );
    assert!(
        lines[1].starts_with("reached: ") && lines[1].contains("SendLoanReceipt::print"),
        "{out}"
    );
    assert!(
        lines[1].ends_with("(--depth 8 / callers OrderController::store)"),
        "{out}"
    );
    assert_eq!(lines.len(), 2, "{out}");
}

#[test]
fn the_depth_limit_cuts_the_path() {
    let project = orders();
    let shallow = project.trace(&[
        "OrderController::store",
        "--to",
        "SendLoanReceipt::handle",
        "--depth",
        "1",
    ]);
    assert!(
        shallow.starts_with(
            "? no path OrderController::store → SendLoanReceipt::handle within depth 1"
        ),
        "{shallow}"
    );
    let deep = project.trace(&[
        "OrderController::store",
        "--to=SendLoanReceipt::handle",
        "--depth=2",
    ]);
    assert!(deep.contains("(2 hops)"), "{deep}");
}

#[test]
fn to_and_effects_exclude_each_other_and_an_unknown_end_is_one_line() {
    let project = orders();
    let clash = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args([
            "trace",
            "OrderController::store",
            "--to",
            "LoanDesk::checkout",
            "--effects",
            "--project",
        ])
        .arg(&project.0)
        .current_dir(&project.0)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_UPDATE_CHECK", "0")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    assert!(!clash.status.success());
    let stderr = String::from_utf8_lossy(&clash.stderr);
    assert!(stderr.contains("--to <B>"), "{stderr}");
    let unknown = project.trace(&["OrderController::store", "--to", "Nope::missing"]);
    assert_eq!(unknown.lines().count(), 1, "{unknown}");
    assert!(
        unknown.starts_with("? unknown target 'Nope::missing'"),
        "{unknown}"
    );
}

#[test]
fn the_mcp_trace_tool_has_a_to_parameter_and_returns_the_path() {
    let project = orders();
    let mut session = Session::start(&project.0);
    let list = session.request(2, "tools/list", json!({}));
    let trace = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "trace")
        .expect("trace tool");
    assert!(
        trace["inputSchema"]["properties"].get("to").is_some(),
        "{trace}"
    );
    let result = session.request(
        3,
        "tools/call",
        json!({"name": "trace", "arguments": {"target": "route::orders.store", "to": "SendLoanReceipt::handle", "depth": 3}}),
    );
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with("path OrderController::store → SendLoanReceipt::handle  (2 hops)"),
        "{result}"
    );
}

// --- regisztráció helye és string-nevű eventek ---

const NAMED_PROVIDER: &str = "<?php

namespace App\\Providers;

use App\\Events\\OrderPlaced;
use App\\Listeners\\ArchiveAudit;
use App\\Listeners\\AuditTrail;
use App\\Listeners\\ReserveStock;
use Illuminate\\Support\\Facades\\Event;
use Illuminate\\Support\\ServiceProvider;

class EventServiceProvider extends ServiceProvider
{
    protected $listen = [
        OrderPlaced::class => [
            ReserveStock::class,
        ],
        'order.archived' => [
            AuditTrail::class,
        ],
    ];

    public function boot(): void
    {
        Event::listen('order.archived', [ArchiveAudit::class, 'onArchived']);
    }
}
";

fn event_fixture(namespace: &str, class: &str, body: &str, uses: &[&str]) -> String {
    let uses: String = uses.iter().map(|u| format!("use {u};\n")).collect();
    format!("<?php\n\nnamespace App\\{namespace};\n\n{uses}\nclass {class}\n{{\n{body}\n}}\n")
}

fn named_events() -> Project {
    let flow = event_fixture(
        "Services",
        "OrderFlow",
        "    public function place(array $order): void\n    {\n        OrderPlaced::dispatch($order);\n    }\n\n    public function ship(array $order): void\n    {\n        OrderShipped::dispatch($order);\n    }",
        &["App\\Events\\OrderPlaced", "App\\Events\\OrderShipped"],
    );
    let archive = event_fixture(
        "Actions",
        "ArchiveAction",
        "    public function handle(array $order): void\n    {\n        event('order.archived', $order);\n    }",
        &[],
    );
    let listener = |class: &str, method: &str, param: &str, uses: &[&str]| {
        event_fixture(
            "Listeners",
            class,
            &format!(
                "    public function {method}({param}): void\n    {{\n        Log::info('x');\n    }}"
            ),
            uses,
        )
    };
    Project::laravel(&[
        ("app/Providers/EventServiceProvider.php", NAMED_PROVIDER),
        ("app/Services/OrderFlow.php", &flow),
        ("app/Actions/ArchiveAction.php", &archive),
        (
            "app/Events/OrderPlaced.php",
            &event_fixture("Events", "OrderPlaced", "", &[]),
        ),
        (
            "app/Events/OrderShipped.php",
            &event_fixture("Events", "OrderShipped", "", &[]),
        ),
        (
            "app/Listeners/ReserveStock.php",
            &listener(
                "ReserveStock",
                "handle",
                "OrderPlaced $event",
                &["App\\Events\\OrderPlaced"],
            ),
        ),
        (
            "app/Listeners/NotifyShipped.php",
            &listener(
                "NotifyShipped",
                "handle",
                "OrderShipped $event",
                &["App\\Events\\OrderShipped"],
            ),
        ),
        (
            "app/Listeners/AuditTrail.php",
            &listener("AuditTrail", "handle", "array $payload", &[]),
        ),
        (
            "app/Listeners/ArchiveAudit.php",
            &listener("ArchiveAudit", "onArchived", "array $payload", &[]),
        ),
    ])
}

#[test]
fn a_listen_array_registration_shows_its_site_on_the_event_hop() {
    let out = named_events().trace(&["OrderFlow::place", "--to", "ReserveStock::handle"]);
    assert!(
        out.lines()
            .any(|l| l == "   event OrderPlaced → (app/Providers/EventServiceProvider.php:16)"),
        "{out}"
    );
}

#[test]
fn a_listener_found_only_by_its_handle_type_hint_has_no_registration_suffix() {
    let out = named_events().trace(&["OrderFlow::ship", "--to", "NotifyShipped::handle"]);
    assert!(out.lines().any(|l| l == "   event OrderShipped →"), "{out}");
}

#[test]
fn a_string_named_event_links_the_dispatch_to_the_registered_listener_method() {
    let project = named_events();
    let out = project.trace(&["ArchiveAction::handle", "--to", "ArchiveAudit::onArchived"]);
    assert!(
        out.starts_with("path ArchiveAction::handle → ArchiveAudit::onArchived  (1 hop)"),
        "{out}"
    );
    assert!(
        out.lines().any(
            |l| l == "   event 'order.archived' → (app/Providers/EventServiceProvider.php:25)"
        ),
        "{out}"
    );
    // a `$listen` tömb string kulcsa is
    let out = project.trace(&["ArchiveAction::handle", "--to", "AuditTrail::handle"]);
    assert!(
        out.lines().any(
            |l| l == "   event 'order.archived' → (app/Providers/EventServiceProvider.php:19)"
        ),
        "{out}"
    );
}

#[test]
fn the_effects_of_a_string_event_dispatcher_list_the_string_event() {
    let out = named_events().trace(&["ArchiveAction::handle", "--effects"]);
    let event = line(&out, "event");
    assert!(
        event.contains("'order.archived' → ArchiveAudit::onArchived")
            && event.contains("app/Actions/ArchiveAction.php:10"),
        "{out}"
    );
}

// --- `show <mappa> --format hotspots|arch`: PageRank, rétegek, szabálysértések, körök ---

impl Project {
    /// Üres projekt (nem a Laravel fixture másolata) a megadott fájlokkal.
    fn plain(files: &[(&str, &str)]) -> Self {
        let root = unique_dir();
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    /// `show <args> --project <gyökér>` angol kimenettel, `/` elválasztós utakkal.
    fn show(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("show")
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_OUT_LIMIT")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

/// Egy `App\Http\Controllers` osztály, amelynek `go` metódusa a hubot hívja.
fn hub_controller(name: &str) -> String {
    format!(
        "<?php\n\nnamespace App\\Http\\Controllers;\n\nuse App\\Services\\HubService;\n\nclass {name}Controller\n{{\n    public function go()\n    {{\n        return HubService::run();\n    }}\n}}\n"
    )
}

const HUB_SERVICE: &str = "<?php

namespace App\\Services;

use App\\Support\\Leaf;

class HubService
{
    public static function run()
    {
        Leaf::a();
        Leaf::b();
        Leaf::c();
    }
}
";

const LEAF: &str = "<?php

namespace App\\Support;

class Leaf
{
    public static function a()
    {
    }

    public static function b()
    {
    }

    public static function c()
    {
    }
}
";

fn hub_project() -> Project {
    let controllers: Vec<(String, String)> = ["A", "B", "C", "D"]
        .iter()
        .map(|name| {
            (
                format!("app/Http/Controllers/{name}Controller.php"),
                hub_controller(name),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = controllers
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("app/Services/HubService.php", HUB_SERVICE));
    files.push(("app/Support/Leaf.php", LEAF));
    Project::plain(&files)
}

#[test]
fn directory_hotspots_rank_the_hub_service_method_above_the_leaves() {
    let out = hub_project().show(&["app", "--format", "hotspots"]);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("hotspots by PageRank, top "), "{out}");
    assert!(
        lines[1].starts_with("HubService::run  app/Services/HubService.php:9-"),
        "{out}"
    );
    assert!(lines[1].contains("pr:1000 in:4 out:3"), "{out}");
    let position = |needle: &str| lines.iter().position(|l| l.starts_with(needle)).unwrap();
    for leaf in ["Leaf::a", "Leaf::b", "Leaf::c"] {
        assert!(position(leaf) > 1, "{out}");
    }
    assert!(lines.len() <= 18, "{out}");
}

#[test]
fn single_file_hotspots_keep_the_file_local_output() {
    let out = hub_project().show(&["app/Services/HubService.php", "--format", "hotspots"]);
    // a fájl-nézet: rövid nevek, szóközzel tagolt mezők, a fejsor kimondja, hogy az `in` csak a fájl hívóit látja
    assert!(out.starts_with("hotspots in "), "{out}");
    assert!(out.contains(" in:") && out.contains(" cc:"), "{out}");
    assert!(!out.contains('\t'), "{out}");
    assert!(!out.contains("PageRank"), "{out}");
}

/// Egy `App\Cyc` osztály `method` metódusa a 9. sorban hívja a `next`-et (`Osztály::metódus`).
fn cycle_class(name: &str, method: &str, next: Option<&str>) -> String {
    let call = next.map_or(String::new(), |n| format!("        {n}();\n"));
    format!(
        "<?php\n\nnamespace App\\Cyc;\n\nclass {name}\n{{\n    public static function {method}()\n    {{\n{call}    }}\n}}\n"
    )
}

fn cycle_project(dir: &str, close: bool) -> Project {
    let (a, b) = (
        cycle_class("A", "x", Some("B::y")),
        cycle_class("B", "y", Some("C::z")),
    );
    let c = cycle_class("C", "z", close.then_some("A::x"));
    let (pa, pb, pc) = (
        format!("app/{dir}/A.php"),
        format!("app/{dir}/B.php"),
        format!("app/{dir}/C.php"),
    );
    Project::plain(&[
        (pa.as_str(), a.as_str()),
        (pb.as_str(), b.as_str()),
        (pc.as_str(), c.as_str()),
    ])
}

#[test]
fn a_three_class_method_cycle_is_found_with_call_sites() {
    let out = cycle_project("Cyc", true).show(&["app", "--format", "arch"]);
    let line = out
        .lines()
        .find(|l| l.contains("method cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("A::x → B::y → C::z → A::x"), "{out}");
    assert!(
        line.contains("(calls: app/Cyc/{A.php:9, B.php:9, C.php:9})"),
        "{out}"
    );
    assert!(out.lines().count() <= 25, "{out}");
}

#[test]
fn a_near_cycle_is_not_reported() {
    let out = cycle_project("Near", false).show(&["app", "--format", "arch"]);
    assert!(out.contains("cycles: none"), "{out}");
}

fn ctor_class(name: &str, dep: &str) -> String {
    format!(
        "<?php\n\nnamespace App\\Ctor;\n\nclass {name}\n{{\n    public function __construct(private {dep} $dep)\n    {{\n    }}\n}}\n"
    )
}

#[test]
fn a_constructor_injection_cycle_is_found() {
    let (a, b, c) = (
        ctor_class("A", "B"),
        ctor_class("B", "C"),
        ctor_class("C", "A"),
    );
    let project = Project::plain(&[
        ("app/Ctor/A.php", a.as_str()),
        ("app/Ctor/B.php", b.as_str()),
        ("app/Ctor/C.php", c.as_str()),
    ]);
    let out = project.show(&["app", "--format", "arch"]);
    let line = out
        .lines()
        .find(|l| l.contains("ctor cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("A → B → C → A"), "{out}");
    assert!(
        line.contains("(ctor: app/Ctor/{A.php:7, B.php:7, C.php:7})"),
        "{out}"
    );
}

const REPORT_CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use App\\Repositories\\ReportRepository;

class ReportController
{
    public function index()
    {
        return ReportRepository::find(1);
    }

    public function viaHelper()
    {
        return fetch_report(2);
    }
}
";

const REPORT_REPOSITORY: &str = "<?php

namespace App\\Repositories;

class ReportRepository
{
    public static function find($id)
    {
        return $id;
    }
}
";

const HELPERS: &str = "<?php

use App\\Repositories\\ReportRepository;

function fetch_report($id)
{
    return ReportRepository::find($id);
}
";

fn service(name: &str) -> String {
    format!(
        "<?php\n\nnamespace App\\Services;\n\nclass {name}Service\n{{\n    public function run()\n    {{\n    }}\n}}\n"
    )
}

fn layered_project() -> Project {
    let (billing, orders, stock) = (service("Billing"), service("Orders"), service("Stock"));
    Project::plain(&[
        (
            "app/Http/Controllers/ReportController.php",
            REPORT_CONTROLLER,
        ),
        ("app/Repositories/ReportRepository.php", REPORT_REPOSITORY),
        ("app/helpers.php", HELPERS),
        ("app/Services/BillingService.php", billing.as_str()),
        ("app/Services/OrdersService.php", orders.as_str()),
        ("app/Services/StockService.php", stock.as_str()),
    ])
}

#[test]
fn a_controller_calling_the_repository_directly_is_a_violation() {
    let out = layered_project().show(&["app", "--format", "arch"]);
    assert!(out.starts_with("layers ("), "{out}");
    let line = out
        .lines()
        .find(|l| l.contains("ReportController::index →"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("skip"), "{out}");
    assert!(line.contains("controller→repository"), "{out}");
    assert!(
        line.contains("ReportRepository::find")
            && line.contains("app/Http/Controllers/ReportController.php:11"),
        "{out}"
    );
    assert!(out.lines().count() <= 25, "{out}");
}

#[test]
fn a_violation_through_a_global_helper_function_is_found() {
    let out = layered_project().show(&["app", "--format", "arch"]);
    let line = out
        .lines()
        .find(|l| l.contains("ReportController::viaHelper"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        line.contains("ReportController::viaHelper → fetch_report() (app/helpers.php:5) → ReportRepository::find"),
        "{out}"
    );
    assert!(
        line.contains("app/Http/Controllers/ReportController.php:16, app/helpers.php:7"),
        "{out}"
    );
}

#[test]
fn an_absolute_project_path_answers_like_the_project_switch() {
    let project = layered_project();
    let elsewhere = Project::plain(&[("note.txt", "x")]);
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .current_dir(&elsewhere.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .env_remove("CALLGRAPH_OUT_LIMIT")
            .output()
            .expect("callgraph runs");
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    };
    let root = project.0.to_string_lossy().into_owned();
    let arch = run(&[root.as_str(), "--format", "arch"]);
    assert_eq!(arch, project.show(&[".", "--format", "arch"]));
    assert!(arch.starts_with("layers ("), "{arch}");
    // a gyökéren kívüli mappa elrendezése abszolút marad (a vezető `/` megvan)
    let layout = run(&[root.as_str(), "--format", "layout"]);
    let shown = root.replace('\\', "/");
    let shown = shown.strip_prefix("//?/").unwrap_or(&shown);
    assert!(layout.starts_with(shown), "{layout}");
}

#[test]
fn the_budget_layout_is_small_and_lists_folders_only() {
    let out = layered_project().show(&[".", "--format", "layout", "--budget", "300"]);
    assert!(out.len() <= 300, "{out}");
    assert!(out.starts_with("./  6 files\n"), "{out}");
    assert!(out.contains("app/  6\n"), "{out}");
    assert!(!out.contains(".php"), "{out}");
    assert!(
        out.ends_with("open one: callgraph <folder> --format layout\n"),
        "{out}"
    );
}

const ORDER_PLACED: &str = "<?php

namespace App\\Events;

class OrderPlaced extends BaseEvent
{
    public function broadcastOn()
    {
    }
}
";

const SEND_RECEIPT: &str = "<?php

namespace App\\Refunds\\Listeners;

use App\\Events\\OrderPlaced;

class SendReceipt
{
    public function handle(OrderPlaced $event)
    {
    }
}
";

#[test]
fn event_and_listener_classes_are_layers_too() {
    let project = Project::plain(&[
        ("app/Events/OrderPlaced.php", ORDER_PLACED),
        ("app/Refunds/Listeners/SendReceipt.php", SEND_RECEIPT),
    ]);
    let out = project.show(&["app", "--format", "arch"]);
    let layer = |name: &str, folder: &str| {
        out.lines()
            .any(|l| l.trim_start().starts_with(name) && l.contains(folder))
    };
    assert!(layer("event ", "app/Events"), "{out}");
    assert!(layer("listener ", "Listeners"), "{out}");
}

#[test]
fn a_small_constructor_group_shows_the_whole_cycle() {
    let ctor = |name: &str, deps: &[&str]| {
        let params: Vec<String> = deps
            .iter()
            .map(|dep| format!("private {dep} $dep{dep}"))
            .collect();
        format!(
            "<?php\n\nnamespace App\\Ctor;\n\nclass {name}\n{{\n    public function __construct({})\n    {{\n    }}\n}}\n",
            params.join(", ")
        )
    };
    let (o, p, s) = (
        ctor("OrderService", &["PaymentService", "StockService"]),
        ctor("PaymentService", &["StockService"]),
        ctor("StockService", &["OrderService"]),
    );
    let project = Project::plain(&[
        ("app/Ctor/OrderService.php", o.as_str()),
        ("app/Ctor/PaymentService.php", p.as_str()),
        ("app/Ctor/StockService.php", s.as_str()),
    ]);
    let out = project.show(&["app", "--format", "arch"]);
    let line = out
        .lines()
        .find(|l| l.contains("ctor cycle"))
        .unwrap_or_else(|| panic!("{out}"));
    // a kör bármelyik tagjától indulhat: a három forgatás bármelyike jó
    let rotations = [
        "OrderService → PaymentService → StockService → OrderService",
        "PaymentService → StockService → OrderService → PaymentService",
        "StockService → OrderService → PaymentService → StockService",
    ];
    assert!(rotations.iter().any(|r| line.contains(r)), "{out}");
    assert!(!line.contains("group of"), "{out}");
}

#[test]
fn the_mcp_outline_schema_offers_the_arch_format_and_runs_it() {
    let project = cycle_project("Cyc", true);
    let mut session = Session::start(&project.0);
    let list = session.request(2, "tools/list", json!({}));
    let outline = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "outline")
        .expect("outline tool");
    let schema = outline["inputSchema"].to_string();
    assert!(schema.contains("\"arch\""), "{schema}");
    let result = session.request(
        3,
        "tools/call",
        json!({"name": "outline", "arguments": {"path": "app", "format": "arch"}}),
    );
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("A::x → B::y → C::z → A::x"), "{result}");
}

// --- őszinte hiány a `trace` módokban: kétértelmű osztálynév, dinamikus hívás, Python / Rust hatások ---

const BILLING_INVOICE: &str = "<?php

namespace App\\Billing;

class Invoice
{
    public function total(): float
    {
        return 1.0;
    }
}
";

const LEGACY_INVOICE: &str = "<?php

namespace App\\Legacy;

class Invoice
{
    public function total(): float
    {
        return 2.0;
    }
}
";

const INVOICE_SERVICE: &str = "<?php

namespace App\\Billing;

class InvoiceService
{
    public function render(Invoice $invoice): string
    {
        return 'total ' . $invoice->total();
    }
}
";

/// Két `Invoice` osztály (más névtérben) azonos `total` metódussal, és az egyik hívója.
fn two_invoices() -> Project {
    Project::plain(&[
        ("app/Billing/Invoice.php", BILLING_INVOICE),
        ("app/Legacy/Invoice.php", LEGACY_INVOICE),
        ("app/Billing/InvoiceService.php", INVOICE_SERVICE),
    ])
}

#[test]
fn a_short_class_name_shared_by_two_classes_is_one_line_in_budget_mode() {
    let project = two_invoices();
    let out = project.trace(&["Invoice::total", "--budget", "300"]);
    // nem az egyik osztályt adja szó nélkül: egy sor a két fájllal
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("2 classes named Invoice: "), "{out}");
    assert!(out.contains("app/Billing/Invoice.php"), "{out}");
    assert!(out.contains("app/Legacy/Invoice.php"), "{out}");
    assert!(out.trim_end().ends_with("— use file::method"), "{out}");
    // a teljes név (más kis-/nagybetűvel is) és a `fájl::metódus` alak egyértelmű
    for target in [
        "App\\Billing\\Invoice::total",
        "app\\billing\\Invoice::total",
        "app/Billing/Invoice.php::total",
    ] {
        let exact = project.trace(&[target, "--budget", "300"]);
        assert!(
            exact.starts_with("context Invoice::total  app/Billing/Invoice.php:"),
            "{target}: {exact}"
        );
        assert!(!exact.contains("app/Legacy/"), "{target}: {exact}");
    }
}

#[test]
fn effects_and_to_name_the_ambiguity_in_the_header() {
    let project = two_invoices();
    let effects = project.trace(&["Invoice::total", "--effects"]);
    assert!(
        effects.starts_with(
            "effects of Invoice::total (2 classes named Invoice)  (depth 5; 2 methods)\n"
        ),
        "{effects}"
    );
    // a teljes névvel csak az az egy osztály indul
    let exact = project.trace(&["App\\Legacy\\Invoice::total", "--effects"]);
    assert!(
        exact.starts_with("effects of Invoice::total  (depth 5; 1 method)\n"),
        "{exact}"
    );
    // `--to`: a kétértelmű végpont megjegyzése az első sor végén, az út sorai változatlanok
    let path = project.trace(&["InvoiceService::render", "--to", "Invoice::total"]);
    let mut lines = path.lines();
    let head = lines.next().unwrap_or_default();
    assert!(
        head.starts_with("path InvoiceService::render → Invoice::total"),
        "{path}"
    );
    assert!(head.ends_with("(2 classes named Invoice)"), "{path}");
    assert!(
        lines.next().is_some_and(|line| line.starts_with("1. ")),
        "{path}"
    );
    let single = project.trace(&[
        "InvoiceService::render",
        "--to",
        "App\\Billing\\Invoice::total",
    ]);
    assert!(!single.contains("classes named"), "{single}");
}

const DISPATCHER: &str = "<?php

namespace App\\Workflow;

class Dispatcher
{
    public function run(string $action, $order)
    {
        $spec = config('workflow.actions.' . $action);
        [$class, $method] = explode('@', $spec) + [1 => 'handle'];
        return app($class)->{$method}($order);
    }
}
";

#[test]
fn a_dynamic_call_is_reported_in_the_effects_footer() {
    let project = Project::plain(&[("app/Workflow/Dispatcher.php", DISPATCHER)]);
    let out = project.trace(&["Dispatcher::run", "--effects"]);
    assert!(
        out.starts_with("effects of Dispatcher::run  (depth 5; 1 method)\n"),
        "{out}"
    );
    assert!(
        out.lines()
            .any(|line| line == "? 1 dynamic call not followed (app/Workflow/Dispatcher.php:11)"),
        "{out}"
    );
}

const SYNC_MAIN_RS: &str = "mod store;

use std::process::Command;

fn main() {
    let rows = store::load(\"orders.csv\");
    store::save(\"paid.csv\", &rows);
    notify(rows.len());
}

fn notify(count: usize) {
    let _ = Command::new(\"logger\").arg(format!(\"synced {count}\")).status();
}
";

const SYNC_STORE_RS: &str = "use std::fs;

pub fn load(path: &str) -> Vec<String> {
    fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

pub fn save(path: &str, rows: &[String]) {
    write_atomic(path, &rows.join(\"\\n\"));
}

fn write_atomic(path: &str, text: &str) {
    let tmp = format!(\"{path}.tmp\");
    fs::write(&tmp, text).expect(\"write\");
    fs::rename(&tmp, path).expect(\"rename\");
}

pub fn describe() -> &'static str {
    \"DELETE FROM orders is never run here\"
}
";

#[test]
fn rust_effects_list_file_and_process_calls_down_the_call_chain() {
    let project = Project::plain(&[
        ("tools/sync/src/main.rs", SYNC_MAIN_RS),
        ("tools/sync/src/store.rs", SYNC_STORE_RS),
    ]);
    let out = project.trace(&["tools/sync/src/main.rs::main", "--effects"]);
    let files = line(&out, "files");
    assert!(
        files.contains("fs::read_to_string  tools/sync/src/store.rs:4"),
        "{out}"
    );
    assert!(files.contains("fs::write  :15"), "{out}");
    assert!(files.contains("fs::rename  :16"), "{out}");
    let exec = line(&out, "exec");
    assert!(
        exec.contains("Command::new  tools/sync/src/main.rs:12"),
        "{out}"
    );
    // a feloldott `std::process::Command` biztos; a soha le nem futó SQL-szöveg nem hatás
    assert!(!exec.contains('?'), "{out}");
    assert!(!out.contains("db "), "{out}");
    assert!(!out.contains("no side effects"), "{out}");
    assert!(!out.contains("no effect rules"), "{out}");
}

const SYNC_PY: &str = "import subprocess
import requests


def sync(path):
    with open(path, \"w\") as fh:
        fh.write(\"x\")
    subprocess.run([\"logger\", \"done\"])
    requests.post(\"https://example.test/hook\")
";

#[test]
fn python_effects_list_file_process_and_http_calls() {
    let project = Project::plain(&[("tools/sync.py", SYNC_PY)]);
    let out = project.trace(&["tools/sync.py::sync", "--effects"]);
    assert!(
        line(&out, "files").contains("open()  tools/sync.py:6"),
        "{out}"
    );
    assert!(
        line(&out, "exec").contains("subprocess.run  tools/sync.py:8"),
        "{out}"
    );
    assert!(
        line(&out, "http").contains("requests.post  tools/sync.py:9"),
        "{out}"
    );
    assert!(!out.contains("no effect rules"), "{out}");
}

// --- P7: a `--to` záró sora és hatás-fajta célja, a hatás belépő hívása, számozott `--budget` törzs, hívott-jelölések,
// az MCP `find_callers` őszinte hibája nem létező fájlra ---

#[test]
fn p7_the_path_ends_with_what_the_target_does() {
    let project = orders();
    let out = project.trace(&["OrderController::store", "--to", "Gateway::charge"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0], "path OrderController::store → Gateway::charge  (1 hop)",
        "{out}"
    );
    assert!(lines[2].ends_with("app/Services/Gateway.php:9"), "{out}");
    // a cél közvetlen hatása a saját fájljának sorszámával
    assert_eq!(lines[3], "   ⇒ http Http::post :11", "{out}");
    assert_eq!(lines.len(), 4, "{out}");
}

#[test]
fn p7_an_effect_kind_held_by_the_start_is_listed_in_the_connect_tree() {
    let project = orders();
    let out = project.trace(&[
        "OrderController::store",
        "--to",
        "Gateway::charge",
        "--to",
        "mail",
    ]);
    // a fejléc szimbólum-száma = a fa + a felsorolt (a `mail` hordozója a gyökér: külön sor)
    assert!(out.starts_with("connect 3 symbols · "), "{out}");
    assert!(out.contains("→ Gateway::charge"), "{out}");
    assert!(
        out.lines().any(|l| l.starts_with("⇒ mail ")),
        "the effect holder's call is listed:\n{out}"
    );
    assert!(!out.contains("missing"), "{out}");
}
#[test]
fn p7_an_effect_kind_as_the_target_gives_the_path_to_the_effect_call_site() {
    let project = orders();
    let out = project.trace(&["route::orders.store", "--to", "http"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0], "path OrderController::store → http  (1 hop)",
        "{out}"
    );
    assert!(
        lines[1].ends_with("app/Http/Controllers/OrderController.php:15"),
        "{out}"
    );
    // az utolsó lépés helye maga a HTTP-hívás sora
    assert!(
        lines[2].starts_with("2. Gateway::charge ")
            && lines[2].ends_with("app/Services/Gateway.php:11"),
        "{out}"
    );
    assert_eq!(lines[3], "   ⇒ http Http::post :11", "{out}");
    // a kezdő metódus saját hatása: 0 ugrás, a hely a hívás sora
    let mail = project.trace(&["OrderController::store", "--to", "mail"]);
    assert!(
        mail.starts_with("path OrderController::store → mail  (0 hops)\n"),
        "{mail}"
    );
    assert!(
        mail.contains(
            "app/Http/Controllers/OrderController.php:16\n   ⇒ mail Mail::to ReceiptMail :16\n"
        ),
        "{mail}"
    );
    // a szóközös fajta idézőjelben vagy kötőjellel; legfeljebb három út
    for kind in ["db write", "db-write"] {
        let writes = project.trace(&["OrderController::store", "--to", kind]);
        assert!(
            writes.starts_with("path OrderController::store → db write  ("),
            "{kind}: {writes}"
        );
        let paths = writes.lines().filter(|l| l.starts_with("path ")).count();
        assert!((1..=3).contains(&paths), "{kind}: {writes}");
    }
    // nincs ilyen hatás: egy sor; ami se metódus, se fajta: az ismeretlen cél sora
    let none = project.trace(&["OrderController::store", "--to", "storage"]);
    assert_eq!(
        none,
        "? no storage effect reachable from OrderController::store within depth 6  (trace OrderController::store --effects)\n"
    );
    let unknown = project.trace(&["OrderController::store", "--to", "Nope"]);
    assert_eq!(unknown.lines().count(), 1, "{unknown}");
    assert!(unknown.starts_with("? unknown target 'Nope'"), "{unknown}");
}

#[test]
fn p7_a_deep_effect_names_the_call_that_enters_its_method() {
    let project = orders();
    let out = project.trace(&["route::orders.store", "--effects"]);
    // store → checkout → (event) handle → print: a naplózás a `print`-ben van, a folyam a `handle` 11. során lép be
    assert!(
        line(&out, "log")
            .ends_with("app/Listeners/SendLoanReceipt.php:16 ← SendLoanReceipt.php:11"),
        "{out}"
    );
    // a kezdő közvetlen hívottjában lévő hatásnál nincs belépő hely
    assert!(!line(&out, "http").contains('←'), "{out}");
    assert!(!line(&out, "mail").contains('←'), "{out}");
}

#[test]
fn p7_the_budget_body_is_numbered_and_a_file_level_caller_has_no_duplicate_path() {
    let project = orders();
    let out = project.trace(&["LoanDesk::checkout", "--budget", "1500"]);
    assert!(
        out.contains(
            "== body\n10 │ public function checkout(array $data, string $channel): Loan\n"
        ),
        "{out}"
    );
    assert!(
        out.contains("\n15 │     BookLoaned::dispatch($loan, $channel);\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "app/Http/Controllers/OrderController.php:14  OrderController::store  $desk->checkout($data, 'web');"
        ),
        "{out}"
    );
    // a route-fájl a hívó: `út:sor  kód`, a fájl útja nem ismétlődik hívó-névként
    assert!(
        out.contains(
            "  routes/web.php:6  Route::post('/orders', [OrderController::class, 'store'])"
        ),
        "{out}"
    );
    assert!(!out.contains("routes/web.php  Route::post"), "{out}");
}

const P7_GATEWAY_CONTRACT: &str = "<?php

namespace App\\Payments\\Contracts;

interface PaymentGateway
{
    public function charge(float $amount): bool;
}
";

const P7_AUDIT_TRAIT: &str = "<?php

namespace App\\Payments\\Concerns;

trait HasAuditTrail
{
    protected array $trail = [];

    protected function log(string $event, float $amount): void
    {
        $this->trail[] = [$event, $amount];
    }
}
";

const P7_ABSTRACT_GATEWAY: &str = "<?php

namespace App\\Payments;

use App\\Payments\\Concerns\\HasAuditTrail;
use App\\Payments\\Contracts\\PaymentGateway;

abstract class AbstractGateway implements PaymentGateway
{
    use HasAuditTrail;

    public function charge(float $amount): bool
    {
        $this->log('charge', $amount);
        return $this->send($amount);
    }

    abstract protected function send(float $amount): bool;
}
";

const P7_CARD_GATEWAY: &str = "<?php

namespace App\\Payments;

class CardGateway extends AbstractGateway
{
    public function charge(float $amount): bool
    {
        $amount = $this->applyFee($amount);
        return parent::charge($amount);
    }

    protected function applyFee(float $amount): float
    {
        return $amount * 1.02;
    }

    protected function send(float $amount): bool
    {
        return $amount > 0;
    }
}
";

const P7_CHECKOUT_PAYMENT: &str = "<?php

namespace App\\Payments;

use App\\Payments\\Contracts\\PaymentGateway;

class CheckoutPayment
{
    public function __construct(private PaymentGateway $default)
    {
    }

    public function payDefault(float $amount): bool
    {
        return $this->default->charge($amount);
    }
}
";

fn p7_payments() -> Project {
    Project::plain(&[
        (
            "composer.json",
            "{\"autoload\": {\"psr-4\": {\"App\\\\\": \"app/\"}}}",
        ),
        (
            "app/Payments/Contracts/PaymentGateway.php",
            P7_GATEWAY_CONTRACT,
        ),
        ("app/Payments/Concerns/HasAuditTrail.php", P7_AUDIT_TRAIT),
        ("app/Payments/AbstractGateway.php", P7_ABSTRACT_GATEWAY),
        ("app/Payments/CardGateway.php", P7_CARD_GATEWAY),
        ("app/Payments/CheckoutPayment.php", P7_CHECKOUT_PAYMENT),
    ])
}

#[test]
fn p7_budget_callees_are_labelled_by_the_kind_of_their_owner() {
    let project = p7_payments();
    let out = project.trace(&["CardGateway::charge", "--budget", "600"]);
    // az absztrakt osztály törzs nélküli metódusa nem interfész, a trait metódusa nem megvalósítás
    assert!(
        out.contains(
            "AbstractGateway::send(float $amount): bool  app/Payments/AbstractGateway.php:18 (abstract)\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "HasAuditTrail::log(string $event, float $amount): void  app/Payments/Concerns/HasAuditTrail.php:9 (trait)\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "CardGateway::send(float $amount): bool  app/Payments/CardGateway.php:18 (impl)\n"
        ),
        "{out}"
    );
    // az interfész metódusa marad `(interface)`
    let default = project.trace(&["CheckoutPayment::payDefault", "--budget", "600"]);
    assert!(
        default.contains(
            "PaymentGateway::charge(float $amount): bool  app/Payments/Contracts/PaymentGateway.php:7 (interface)\n"
        ),
        "{default}"
    );
}

#[test]
fn p7_mcp_find_callers_says_so_when_nothing_matches_or_the_file_is_missing() {
    let project = orders();
    let mut session = Session::start(&project.0);
    // nem illeszkedő minta: egy őszinte sor, nem üres válasz
    let none = session.request(
        2,
        "tools/call",
        json!({"name": "find_callers", "arguments": {"pattern": "zzzNoSuchCallee"}}),
    );
    let text = none["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("no call target matches zzzNoSuchCallee"),
        "{none}"
    );
    // fájlnak látszó cél, amelynek a fájlja nincs meg (elgépelt mappa): hiba a leghasonlóbb fájllal
    let missing = session.request(
        3,
        "tools/call",
        json!({"name": "find_callers", "arguments": {"pattern": "app/Servces/Gateway.php::charge"}}),
    );
    assert_eq!(missing["isError"], json!(true), "{missing}");
    let text = missing["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .replace('\\', "/");
    assert!(
        text.contains("Not found: app/Servces/Gateway.php (and no call target matches 'app/Servces/Gateway.php::charge')"),
        "{text}"
    );
    assert!(text.contains("app/Services/Gateway.php::charge"), "{text}");
}

// --- P5: a frontend előre-irányú gráfja (Vue → ts modul) és a HTTP-határ (kliens-kérés → route → controller-akció) ---

const REFUND_API_ROUTES: &str = "<?php

use App\\Http\\Controllers\\RefundController;
use Illuminate\\Support\\Facades\\Route;

Route::post('orders', [RefundController::class, 'orders']);
Route::post('refunds', [RefundController::class, 'store']);
Route::post('refunds/{refund}/cancel', [RefundController::class, 'cancel']);
";

const P5_REFUND_CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use Illuminate\\Support\\Facades\\DB;

class RefundController
{
    public function store()
    {
        DB::table('refunds')->insert(['amount' => 1]);
    }

    public function cancel(int $refund)
    {
        DB::table('refunds')->where('id', $refund)->delete();
    }

    public function orders()
    {
        return [];
    }
}
";

const REFUND_CLIENT: &str = "import axios from 'axios';

export async function requestRefund(orderId: number, amount: number) {
  const { data } = await axios.post<{ id: number }>('/api/refunds', { order_id: orderId, amount });
  return data;
}

export async function cancelRefund(id: number) {
  await axios.post(`/api/refunds/${id}/cancel`);
}
";

const REFUND_PAGE: &str = "<script setup lang=\"ts\">
import { ref } from 'vue';
import { requestRefund } from '../../api/refunds';

const amount = ref(0);

async function submit() {
  await requestRefund(1, amount.value);
}
</script>

<template>
  <form @submit.prevent=\"submit\"><button type=\"submit\">Refund</button></form>
</template>
";

fn refunds() -> Project {
    Project::laravel(&[
        ("routes/api.php", REFUND_API_ROUTES),
        (
            "app/Http/Controllers/RefundController.php",
            P5_REFUND_CONTROLLER,
        ),
        ("resources/js/api/refunds.ts", REFUND_CLIENT),
        ("resources/js/pages/Refunds/Create.vue", REFUND_PAGE),
    ])
}

#[test]
fn p5_a_vue_handler_reaches_the_controller_action_through_the_client_module_and_the_route() {
    let project = refunds();
    let out = project.trace(&[
        "resources/js/pages/Refunds/Create.vue::submit",
        "--to",
        "RefundController::store",
    ]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0], "path Create::submit → RefundController::store  (3 hops)",
        "{out}"
    );
    // Vue → ts modul (fájl-kulcsú import-cél) → a route sora (az `/api` előtaggal) → a controller-akció
    for (at, (label, site)) in [
        (
            "1. Create::submit",
            "resources/js/pages/Refunds/Create.vue:8",
        ),
        ("2. refunds::requestRefund", "resources/js/api/refunds.ts:4"),
        ("3. POST /api/refunds", "routes/api.php:7"),
        (
            "4. RefundController::store",
            "app/Http/Controllers/RefundController.php:9",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let line = lines[at + 1];
        assert!(line.starts_with(label) && line.ends_with(site), "{out}");
    }
    // a page-név alakú cél (kiterjesztés nélkül) ugyanazt az utat adja
    let by_page = project.trace(&["Refunds/Create::submit", "--to", "RefundController::store"]);
    assert_eq!(by_page, out);
}

#[test]
fn p5_effects_cross_the_http_boundary_from_the_vue_page() {
    let project = refunds();
    let out = project.trace(&["resources/js/pages/Refunds/Create.vue::submit", "--effects"]);
    assert!(out.starts_with("effects of Create::submit  ("), "{out}");
    assert!(
        line(&out, "db write").contains("app/Http/Controllers/RefundController.php:11"),
        "{out}"
    );
    assert!(!out.contains("no side effects"), "{out}");
    // a másik akció törlése nem ennek a kérésnek a hatása
    assert!(!out.contains("RefundController.php:16"), "{out}");
    // a fájl maga is cél: a komponens minden függvényéből indul
    let page = project.trace(&["resources/js/pages/Refunds/Create.vue", "--effects"]);
    assert!(page.starts_with("effects of Create::"), "{page}");
    assert!(
        line(&page, "db write").contains("app/Http/Controllers/RefundController.php:11"),
        "{page}"
    );
}

#[test]
fn p5_a_template_literal_uri_is_only_a_guess() {
    let project = refunds();
    let out = project.trace(&[
        "resources/js/api/refunds.ts::cancelRefund",
        "--to",
        "RefundController::cancel",
    ]);
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines[0].starts_with("path refunds::cancelRefund → RefundController::cancel  (2 hops; ?"),
        "{out}"
    );
    assert!(
        lines[1].ends_with("resources/js/api/refunds.ts:9 ?"),
        "{out}"
    );
    assert!(
        lines[2].starts_with("2. POST /api/refunds/{refund}/cancel")
            && lines[2].ends_with("routes/api.php:8"),
        "{out}"
    );
    // más ige + URI (`POST /api/orders`) felé nincs út
    let none = project.trace(&[
        "resources/js/api/refunds.ts::requestRefund",
        "--to",
        "RefundController::orders",
    ]);
    assert!(none.starts_with("? no path "), "{none}");
}

#[test]
fn p5_the_route_trace_names_its_client_callers() {
    let project = refunds();
    let out = project.trace(&["route:POST:/api/refunds"]);
    assert!(
        out.lines().any(|l| l
            == "called from resources/js/api/refunds.ts:4 requestRefund ← Create.vue:8 submit"),
        "{out}"
    );
    // a sablon-literál URI csak `?`-lel
    let cancel = project.trace(&["route:POST:/api/refunds/{refund}/cancel"]);
    assert!(
        cancel
            .lines()
            .any(|l| l == "called from ? resources/js/api/refunds.ts:9 cancelRefund"),
        "{cancel}"
    );
    // akit a kliens nem hív, annál nincs ilyen sor
    let orders = project.trace(&["route:POST:/api/orders"]);
    assert!(orders.starts_with("route POST /api/orders"), "{orders}");
    assert!(!orders.contains("called from"), "{orders}");
}

// --- terepi jelentés: névteres cél a route-akció mellett, vendor-hívások, minden hívási hely, lezárt reláció-lánc ---

const FA_LEDGER_ROUTES: &str = "<?php\n\nuse App\\Http\\Controllers\\FaLedgerController;\nuse Illuminate\\Support\\Facades\\Route;\n\nRoute::get('/fa-ledger', [FaLedgerController::class, 'index'])->name('fa.ledger');\n";

const FA_LEDGER_ROOT: &str = "<?php

namespace App\\Http\\Controllers;

class FaLedgerController
{
    public function index(): int
    {
        return 1;
    }
}
";

const FA_LEDGER_ADMIN: &str = "<?php

namespace App\\Http\\Controllers\\Admin;

use Illuminate\\Support\\Facades\\Log;

class FaLedgerController
{
    public function index(): int
    {
        Log::info('admin ledger');
        return 2;
    }
}
";

/// Két azonos rövid nevű controller (a gyökér- és az `Admin` al-névtérben); a route a gyökérbelire mutat.
fn fa_ledgers() -> Project {
    Project::laravel(&[
        ("routes/web.php", FA_LEDGER_ROUTES),
        (
            "app/Http/Controllers/FaLedgerController.php",
            FA_LEDGER_ROOT,
        ),
        (
            "app/Http/Controllers/Admin/FaLedgerController.php",
            FA_LEDGER_ADMIN,
        ),
    ])
}

#[test]
fn fa_a_full_class_name_wins_over_the_route_action_of_a_same_named_class() {
    const ROOT: &str =
        "context FaLedgerController::index  app/Http/Controllers/FaLedgerController.php:";
    const ADMIN: &str =
        "context FaLedgerController::index  app/Http/Controllers/Admin/FaLedgerController.php:";
    let project = fa_ledgers();
    // az al-névtér osztálya teljes névvel (más kis-/nagybetűvel is) önmaga, nem a route akciója
    for target in [
        "App\\Http\\Controllers\\Admin\\FaLedgerController::index",
        "\\App\\Http\\Controllers\\Admin\\FaLedgerController::index",
        "app\\http\\controllers\\admin\\FaLedgerController::index",
    ] {
        let out = project
            .trace(&[target, "--budget", "300"])
            .replace('\\', "/");
        assert!(out.starts_with(ADMIN), "{target}: {out}");
    }
    let root = project
        .trace(&[
            "App\\Http\\Controllers\\FaLedgerController::index",
            "--budget",
            "300",
        ])
        .replace('\\', "/");
    assert!(root.starts_with(ROOT), "{root}");
    // a route maga a gyökérbeli akció
    let route = project
        .trace(&["route::fa.ledger", "--budget", "300"])
        .replace('\\', "/");
    assert!(route.starts_with(ROOT), "{route}");
    // a rövid név kétértelmű: egy sor a két fájllal
    let short = project.trace(&["FaLedgerController::index", "--budget", "300"]);
    assert_eq!(short.lines().count(), 1, "{short}");
    assert!(
        short.starts_with("2 classes named FaLedgerController: "),
        "{short}"
    );
    // az `--effects` is az al-névtér osztályából indul
    let effects = project
        .trace(&[
            "App\\Http\\Controllers\\Admin\\FaLedgerController::index",
            "--effects",
        ])
        .replace('\\', "/");
    assert!(
        effects.starts_with("effects of FaLedgerController::index  (depth 5; 1 method)\n"),
        "{effects}"
    );
    assert!(
        line(&effects, "log").contains("app/Http/Controllers/Admin/FaLedgerController.php:11"),
        "{effects}"
    );
}

/// A sorok: `push` vendor-lánca a 12., `ping` kliens-hívása a 17. sorban.
const FA_SYNC: &str = "<?php

namespace App\\Services;

use Acme\\Sdk\\BillingApi;
use Acme\\Sdk\\Client;

class FaSync
{
    public function push(): array
    {
        return app(Client::class)->table('orders')->query();
    }

    public function ping(): void
    {
        resolve(BillingApi::class)->post('/ping');
    }
}
";

#[test]
fn fa_container_resolved_vendor_calls_are_named_as_not_followed() {
    let project = Project::plain(&[("app/Services/FaSync.php", FA_SYNC)]);
    let out = project
        .trace(&["FaSync::push", "--effects"])
        .replace('\\', "/");
    // a vendor-kliens lánca nem hatás, de a lábléc megnevezi: mögé a bejárás nem lát be
    let footer = out
        .lines()
        .find(|l| l.starts_with("? 2 vendor calls not followed ("))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(footer.contains("Client::table"), "{out}");
    assert!(footer.contains("Client::query"), "{out}");
    assert!(
        footer.contains(" app/Services/FaSync.php:12, Client::"),
        "{out}"
    );
    assert!(!out.contains("name-only"), "{out}");
    // a `--to <fajta>` „nincs” sora is kimondja
    let none = project
        .trace(&["FaSync::push", "--to", "http"])
        .replace('\\', "/");
    assert!(
        none.starts_with(
            "? no http effect reachable from FaSync::push within depth 6; 2 vendor calls not followed (Client::"
        ),
        "{none}"
    );
    assert!(
        none.ends_with(" app/Services/FaSync.php:12 …)  (trace FaSync::push --effects)\n"),
        "{none}"
    );
    // kliens-nevű vendor-osztály kérés-igéje: http, találgatásként
    let ping = project
        .trace(&["FaSync::ping", "--effects"])
        .replace('\\', "/");
    assert_eq!(
        line(&ping, "http"),
        "http       BillingApi::post  app/Services/FaSync.php:17 ?",
        "{ping}"
    );
    assert!(!ping.contains("vendor call"), "{ping}");
}

const FA_ORDER: &str = "<?php

namespace App\\Models;

use Illuminate\\Database\\Eloquent\\Model;

class FaOrder extends Model
{
    public function items()
    {
        return $this->hasMany(FaOrder::class);
    }

    public function notes()
    {
        return $this->hasMany(FaOrder::class);
    }

    public function refunds()
    {
        return $this->hasMany(FaOrder::class);
    }

    public function payments()
    {
        return $this->hasMany(FaOrder::class);
    }
}
";

/// A sorok: `store` mentései a 12., 14., 16. sorban (három ág), az `again`-é a 23. és a 24. sorban.
const FA_STORE: &str = "<?php

namespace App\\Services;

use App\\Models\\FaOrder;

class FaStore
{
    public function store(FaOrder $order, bool $a, bool $b): void
    {
        if ($a) {
            $order->save();
        } elseif ($b) {
            $order->save();
        } else {
            $order->save();
        }
        $this->again($order);
    }

    public function again(FaOrder $order): void
    {
        $order->save();
        $order->save();
    }
}
";

/// A sorok: a négy reláció-számlálás a 11–14. sorban.
const FA_HELPER: &str = "<?php

namespace App\\Services;

use App\\Models\\FaOrder;

class FaHelper
{
    public function isEmpty(FaOrder $m): bool
    {
        return $m->items()->count() === 0
            && $m->notes()->count() === 0
            && $m->refunds()->count() === 0
            && $m->payments()->count() === 0;
    }
}
";

fn fa_orders() -> Project {
    Project::plain(&[
        ("app/Models/FaOrder.php", FA_ORDER),
        ("app/Services/FaStore.php", FA_STORE),
        ("app/Services/FaHelper.php", FA_HELPER),
    ])
}

#[test]
fn fa_every_call_site_of_an_effect_target_is_listed() {
    let project = fa_orders();
    let out = project
        .trace(&["FaStore::store", "--effects"])
        .replace('\\', "/");
    // mindhárom ág mentése és a segédé is: négy hely, a többi megszámolva
    assert_eq!(
        line(&out, "db write"),
        "db write   FaOrder::save  app/Services/FaStore.php:12 · :14 · :16 · :23 +1 (--full)",
        "{out}"
    );
    // a `--to <fajta>` záró sora metódusonként sorolja a helyeket
    let path = project.trace(&["FaStore::store", "--to", "db write"]);
    assert!(
        path.contains("   ⇒ db write FaOrder::save :12 · :14 · :16\n"),
        "{path}"
    );
    assert!(
        path.contains("   ⇒ db write FaOrder::save :23 · :24\n"),
        "{path}"
    );
}

#[test]
fn fa_relation_counts_are_db_reads_without_a_loop() {
    let project = fa_orders();
    let out = project
        .trace(&["FaHelper::isEmpty", "--effects"])
        .replace('\\', "/");
    let read = line(&out, "db read");
    assert!(
        read.contains("FaOrder::items  app/Services/FaHelper.php:11"),
        "{out}"
    );
    for site in [
        "FaOrder::notes  :12",
        "FaOrder::refunds  :13",
        "FaOrder::payments  :14",
    ] {
        assert!(read.contains(site), "{site}: {out}");
    }
    // nincs ciklus: nincs ciklus-jel; a `->count()` a reláció találatába olvadt
    assert!(!out.contains("×loop"), "{out}");
    assert!(!out.contains("no side effects"), "{out}");
    assert!(!out.contains("name-only"), "{out}");
}

const OZ_ROUTES: &str = "<?php\n\nuse App\\Http\\Controllers\\OzController;\nuse Illuminate\\Support\\Facades\\Route;\n\nRoute::post('/oz', [OzController::class, 'store'])->name('oz.store');\n";

const OZ_CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use App\\Services\\OzDesk;

class OzController extends Controller
{
    public function store(OzDesk $desk)
    {
        $desk->place();

        return redirect('/');
    }
}
";

const OZ_DESK: &str = "<?php

namespace App\\Services;

use App\\Events\\OzPlaced;
use App\\Jobs\\OzSync;

class OzDesk
{
    public function place(): void
    {
        event(new OzPlaced());
        OzSync::dispatch(7);
    }
}
";

const OZ_EVENT: &str = "<?php

namespace App\\Events;

use Illuminate\\Foundation\\Events\\Dispatchable;

class OzPlaced
{
    use Dispatchable;
}
";

const OZ_LISTENER: &str = "<?php

namespace App\\Listeners;

use App\\Events\\OzPlaced;
use App\\Mail\\OzMail;
use Illuminate\\Support\\Facades\\Mail;

class OzMailer
{
    public function handle(OzPlaced $event): void
    {
        Mail::to('a@example.com')->send(new OzMail());
    }
}
";

const OZ_MAIL: &str = "<?php

namespace App\\Mail;

class OzMail
{
}
";

const OZ_JOB: &str = "<?php

namespace App\\Jobs;

use Illuminate\\Contracts\\Queue\\ShouldQueue;
use Illuminate\\Foundation\\Bus\\Dispatchable;
use Illuminate\\Support\\Facades\\Http;

class OzSync implements ShouldQueue
{
    use Dispatchable;

    public function __construct(public int $no)
    {
    }

    public function handle(): void
    {
        Http::post('https://stock.example/sync', ['no' => $this->no]);
    }
}
";

const OZ_MODEL: &str = "<?php

namespace App\\Models;

use Illuminate\\Database\\Eloquent\\Model;

class OzCustomer extends Model
{
    public function save(array $options = [])
    {
        $this->email = strtolower($this->email);

        return parent::save($options);
    }
}
";

const OZ_REPOSITORY: &str = "<?php

namespace App\\Services;

use App\\Models\\OzCustomer;

class OzRepository
{
    public function save(OzCustomer $customer): OzCustomer
    {
        $customer->save();

        return $customer;
    }
}
";

/// Route → controller → service, amely eventet vált ki (figyelő: levél) és jobot indít (HTTP); plusz egy modell
/// felülírt `save`-vel és a repository-ja.
fn oz_project() -> Project {
    Project::laravel(&[
        ("routes/web.php", OZ_ROUTES),
        ("app/Http/Controllers/OzController.php", OZ_CONTROLLER),
        ("app/Services/OzDesk.php", OZ_DESK),
        ("app/Events/OzPlaced.php", OZ_EVENT),
        ("app/Listeners/OzMailer.php", OZ_LISTENER),
        ("app/Mail/OzMail.php", OZ_MAIL),
        ("app/Jobs/OzSync.php", OZ_JOB),
        ("app/Models/OzCustomer.php", OZ_MODEL),
        ("app/Services/OzRepository.php", OZ_REPOSITORY),
    ])
}

/// A kimenet `/`-es utakkal (Windowson a gráf útjai `\`-esek lehetnek).
fn oz_trace(project: &Project, args: &[&str]) -> String {
    project.trace(args).replace('\\', "/")
}

#[test]
fn oz_plain_trace_shows_the_listener_and_the_job_with_their_direct_effects() {
    let project = oz_project();
    let out = oz_trace(&project, &["OzDesk::place"]);
    assert!(
        out.contains(
            "entry place  app/Services/OzDesk.php:10 → fires OzPlaced · dispatches OzSync\n"
        ),
        "{out}"
    );
    // az event figyelője a helyével és a közvetlen hatásával (a sorszám a figyelő fájljában)
    assert!(
        out.contains(
            "\n  → OzPlaced: OzMailer::handle  app/Listeners/OzMailer.php:11 ⇒ mail Mail::to OzMail :13\n"
        ),
        "{out}"
    );
    // a job belépő metódusa event-név nélkül
    assert!(
        out.contains("\n  → OzSync::handle  app/Jobs/OzSync.php:17 ⇒ http Http::post :19\n"),
        "{out}"
    );
    // a belső jel nem kerül a kimenetbe; a tipp az utolsó sor
    assert!(!out.contains('\u{1}'), "{out:?}");
    assert_eq!(
        out.lines().last(),
        Some("more: --effects · --to <B> · --budget"),
        "{out}"
    );
    assert!(out.lines().count() <= 30, "{out}");
    // a route felől ugyanez a `calls` sor alatt
    let route = oz_trace(&project, &["route::oz.store"]);
    let lines: Vec<&str> = route.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("calls OzDesk::place  app/Services/OzDesk.php:10"))
        .unwrap_or_else(|| panic!("{route}"));
    assert!(
        lines[at + 1].starts_with("  → OzPlaced: OzMailer::handle  app/Listeners/OzMailer.php:11"),
        "{route}"
    );
    assert!(
        lines[at + 2].starts_with("  → OzSync::handle  app/Jobs/OzSync.php:17"),
        "{route}"
    );
    assert_eq!(
        lines.last().copied(),
        Some("more: --effects · --to <B> · --budget"),
        "{route}"
    );
}

#[test]
fn oz_plain_trace_names_the_registration_site_and_has_no_tip_for_an_unknown_target() {
    let project = oz_project();
    // a fixture figyelője `Event::listen`-nel regisztrált: a regisztráció helye zárójelben
    let out = oz_trace(&project, &["LoanDesk::checkout"]);
    assert!(
        out.contains(
            "  → BookLoaned: SendLoanReceipt::handle  app/Listeners/SendLoanReceipt.php:9 (app/Providers/EventServiceProvider.php:19)"
        ),
        "{out}"
    );
    let unknown = oz_trace(&project, &["OzNope::missing"]);
    assert_eq!(unknown.lines().count(), 1, "{unknown}");
    assert!(!unknown.contains("more:"), "{unknown}");
    // magyarul a tipp címkéje más, a kapcsolók ugyanazok
    let hu = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["trace", "OzDesk::place", "--project"])
        .arg(&project.0)
        .current_dir(&project.0)
        .env("CALLGRAPH_LANG", "hu")
        .env("CALLGRAPH_UPDATE_CHECK", "0")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    let hu = String::from_utf8(hu.stdout).unwrap();
    assert_eq!(
        hu.lines().last(),
        Some("több: --effects · --to <B> · --budget"),
        "{hu}"
    );
}

#[test]
fn oz_a_model_override_of_save_is_a_db_write() {
    let project = oz_project();
    // `$customer->save()` a projekt felülírására oldódik fel: a hívás helyén db write, egyszer
    let out = oz_trace(&project, &["OzRepository::save", "--effects"]);
    assert_eq!(
        line(&out, "db write"),
        "db write   OzCustomer::save  app/Services/OzRepository.php:11",
        "{out}"
    );
    assert!(!out.contains("no side effects"), "{out}");
    // a felülírásból indulva a `parent::save(..)` a db write
    let own = oz_trace(&project, &["OzCustomer::save", "--effects"]);
    assert_eq!(
        line(&own, "db write"),
        "db write   Model::save  app/Models/OzCustomer.php:13",
        "{own}"
    );
}

#[test]
fn oz_name_only_calls_are_named_in_the_footer() {
    let project = orders();
    let out = oz_trace(&project, &["OrderController::store", "--effects"]);
    let footer = out
        .lines()
        .find(|l| l.contains("name-only call"))
        .unwrap_or_else(|| panic!("{out}"));
    // a név és a hely is ott áll, a régi összevont „not followed:” sor nélkül
    assert!(footer.starts_with("? "), "{out}");
    assert!(footer.contains(" not followed (->"), "{out}");
    assert!(
        footer.contains(" app/") && footer.contains(".php:"),
        "{out}"
    );
    assert!(!out.contains("? not followed: 1 name-only"), "{out}");
}

// --- G3: kötelező pontok (`must pass`) a `trace --to` végén ---

const G3_CONTROLLER: &str = "<?php

namespace App\\Http\\Controllers;

use App\\Services\\G3Orders;

class G3CheckoutController
{
    public function store()
    {
        return G3Orders::place();
    }
}
";

/// A `place` (7. sor) két kliensre ágazik; mindkettő HTTP-t hív és a naplóba ír.
const G3_ORDERS: &str = "<?php

namespace App\\Services;

class G3Orders
{
    public static function place()
    {
        G3PayClient::send();
        G3AuditClient::send();
    }
}
";

fn g3_client(name: &str) -> String {
    format!(
        "<?php\n\nnamespace App\\Services;\n\nuse Illuminate\\Support\\Facades\\Http;\n\nclass {name}\n{{\n    public static function send()\n    {{\n        Http::post('https://x.example/{name}', []);\n        G3Ledger::book();\n    }}\n}}\n"
    )
}

const G3_LEDGER: &str = "<?php

namespace App\\Services;

class G3Ledger
{
    public static function book()
    {
    }
}
";

fn g3_project() -> Project {
    let pay = g3_client("G3PayClient");
    let audit = g3_client("G3AuditClient");
    Project::laravel(&[
        (
            "app/Http/Controllers/G3CheckoutController.php",
            G3_CONTROLLER,
        ),
        ("app/Services/G3Orders.php", G3_ORDERS),
        ("app/Services/G3PayClient.php", pay.as_str()),
        ("app/Services/G3AuditClient.php", audit.as_str()),
        ("app/Services/G3Ledger.php", G3_LEDGER),
    ])
}

#[test]
fn g3_alternative_paths_name_the_method_every_path_goes_through() {
    let project = g3_project();
    let out = project.trace(&["G3CheckoutController::store", "--to", "G3Ledger::book"]);
    assert!(
        out.starts_with("path G3CheckoutController::store → G3Ledger::book  (3 hops)\n"),
        "{out}"
    );
    assert!(out.lines().any(|l| l.starts_with("alt: ")), "{out}");
    assert_eq!(
        out.lines().last(),
        Some("must pass: G3Orders::place :7"),
        "{out}"
    );
    // egyetlen út, amelynek minden lépése kötelező: a rövid alak
    let single = project.trace(&["G3CheckoutController::store", "--to", "G3PayClient::send"]);
    assert_eq!(
        single.lines().last(),
        Some("must pass: every step"),
        "{single}"
    );
}

#[test]
fn g3_an_effect_kind_names_where_all_its_calls_can_be_guarded() {
    let project = g3_project();
    let out = project.trace(&["G3CheckoutController::store", "--to", "http"]);
    assert_eq!(
        out.lines().filter(|l| l.starts_with("path ")).count(),
        2,
        "{out}"
    );
    assert_eq!(
        out.lines().last(),
        Some("must pass: G3Orders::place :7"),
        "{out}"
    );
}

#[test]
fn a_job_dispatched_through_a_facade_or_an_instance_is_wired_to_its_handle() {
    let job = "<?php\nnamespace App\\Jobs;\n\nclass SbJob { public function handle(): void { } }";
    let facade = "<?php\nnamespace App\\Http\\Controllers;\n\nuse App\\Facades\\Dispatcher;\nuse App\\Jobs\\SbJob;\n\nclass SbFacadeController { public function run() { Dispatcher::dispatch(new SbJob()); } }";
    let instance = "<?php\nnamespace App\\Http\\Controllers;\n\nuse App\\Jobs\\SbJob;\n\nclass SbInstanceController { public function run($bus) { $bus->dispatchNow(new SbJob()); } }";
    let project = Project::laravel(&[
        ("app/Jobs/SbJob.php", job),
        ("app/Http/Controllers/SbFacadeController.php", facade),
        ("app/Http/Controllers/SbInstanceController.php", instance),
    ]);
    for controller in ["SbFacadeController::run", "SbInstanceController::run"] {
        let out = project.trace(&[controller, "--to", "SbJob::handle"]);
        assert!(out.contains("job →"), "{controller}: {out}");
    }
}
