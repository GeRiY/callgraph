//! `show <mappa> --format unused` (nem használt metódusok) és `trace <cél> --budget` (kontextus) a CLI-n és az MCP-n,
//! egy kis Laravel-szerű projekten (a keretrendszer-bekötések, a dinamikus hívások, a sablon- és tesztből hívott
//! metódusok csapdáival).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// Ideiglenes projekt.
struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-unused-context-{id}-{}-{n}",
            std::process::id()
        ));
        for (path, text) in [("composer.json", COMPOSER)].iter().chain(files) {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn run(&self, command: &str, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg(command)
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

    fn unused(&self, dir: &str, extra: &[&str]) -> String {
        let mut args = vec![dir, "--format", "unused"];
        args.extend_from_slice(extra);
        self.run("show", &args)
    }

    fn context(&self, target: &str, budget: &str) -> String {
        self.run("trace", &[target, "--budget", budget])
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const COMPOSER: &str = r#"{
    "name": "fixture/shop",
    "require": {"php": "^8.2", "laravel/framework": "^12.0"},
    "autoload": {"psr-4": {"App\\": "app/"}}
}"#;

const ROUTES: &str = r#"<?php

use App\Http\Controllers\CheckoutController;
use App\Http\Controllers\OrderController;
use App\Http\Controllers\PingController;
use App\Http\Controllers\ReportController;
use Illuminate\Support\Facades\Route;

Route::post('/orders', [OrderController::class, 'store']);
Route::post('/checkout', [CheckoutController::class, 'pay']);
Route::get('/ping', PingController::class);
Route::get('/reports/archive', [ReportController::class, 'archive']);
"#;

const ORDER_CONTROLLER: &str = r#"<?php

namespace App\Http\Controllers;

use App\Models\Order;
use App\Services\OrderService;
use App\Services\PricingService;

class OrderController extends Controller
{
    public function store(OrderService $service, PricingService $pricing, Order $order)
    {
        $pricing->total([1, 2]);
        $service->place($order);

        return redirect('/');
    }
}
"#;

const CHECKOUT_CONTROLLER: &str = r#"<?php

namespace App\Http\Controllers;

use App\Models\Order;
use App\Services\OrderService;

class CheckoutController extends Controller
{
    public function pay(OrderService $service, Order $order)
    {
        $service->place($order);

        return redirect('/');
    }
}
"#;

const PING_CONTROLLER: &str = r#"<?php

namespace App\Http\Controllers;

class PingController extends Controller
{
    public function __invoke()
    {
        return 'pong';
    }
}
"#;

const REPORT_CONTROLLER: &str = r#"<?php

namespace App\Http\Controllers;

class ReportController extends Controller
{
    public function archive()
    {
        return 'archive';
    }

    public function forgotten()
    {
        return 'forgotten';
    }
}
"#;

const ORDER_SERVICE: &str = r#"<?php

namespace App\Services;

use App\Models\Order;

class OrderService
{
    public function place(Order $order): Order
    {
        $order->addItem(1);
        $this->settle($order);

        return $order;
    }

    private function settle(Order $order): void
    {
        $order->save();
    }

    public function legacyTotal(Order $order): int
    {
        return 0;
    }

    public function archiveOld(): void
    {
    }

    public function viaDynamic(): void
    {
        foreach (['onlyDynamic'] as $method) {
            $this->$method();
        }
    }

    public function export(string $type)
    {
        $method = 'export' . ucfirst($type);

        return $this->$method();
    }

    protected function exportCsv(): string
    {
        return '';
    }

    protected function exportJson(): string
    {
        return '';
    }

    public function onlyDynamic(): void
    {
    }

    public function viaCallable(): void
    {
        call_user_func([$this, 'callableTarget']);
    }

    public function callableTarget(): void
    {
    }

    public function testedOnly(): int
    {
        return 1;
    }
}
"#;

const STOCK_SERVICE: &str = r#"<?php

namespace App\Services;

class StockService
{
    public function debugDump(): array
    {
        return [];
    }
}
"#;

const PRICING_SERVICE: &str = r#"<?php

namespace App\Services;

class PricingService
{
    public function total(array $items): int
    {
        return array_sum($items);
    }

    public function vat(int $net): int
    {
        return (int) ($net * 0.27);
    }

    public function applyCoupon(int $total, string $code): int
    {
        return $total;
    }
}
"#;

const ORDER_MODEL: &str = r#"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\HasMany;

class Order extends Model
{
    public function items(): HasMany
    {
        return $this->hasMany(Item::class);
    }

    public function getStatusLabelAttribute(): string
    {
        return 'open';
    }

    public function scopeOpen($query)
    {
        return $query;
    }

    public function addItem(int $id): static
    {
        return $this;
    }

    public function isOverdue(): bool
    {
        return false;
    }
}
"#;

const PRODUCT_MODEL: &str = r#"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Product extends Model
{
    public function oldPrice(): int
    {
        return 0;
    }
}
"#;

const TICKET_MODEL: &str = r#"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Ticket extends Model
{
    public function open(): void
    {
    }

    public function isOpen(): bool
    {
        return true;
    }
}
"#;

const ORDER_VIEW: &str = r#"<div>
@if ($order->isOverdue())
    <p>{{ $order->status_label }}</p>
@endif
</div>
"#;

const DISCOUNTS: &str = r#"<?php

namespace App\Billing;

class Discounts
{
    public function seasonalDiscount(int $total): int
    {
        return $total;
    }

    /**
     * Replaced long ago; nothing calls calledByNobody() any more.
     */
    public function calledByNobody(): void
    {
    }
}
"#;

const BILLING_CONFIG: &str = r#"<?php

return [
    'discount' => 'App\\Billing\\Discounts@seasonalDiscount',
];
"#;

const SERVICE_TEST: &str = r#"<?php

namespace Tests\Feature;

use App\Models\Order;
use App\Services\OrderService;

class OrderServiceTest
{
    public function test_place(OrderService $service, Order $order)
    {
        $service->place($order);
    }

    public function test_tested_only(OrderService $service)
    {
        $service->testedOnly();
    }
}
"#;

const MAIL: &str = r#"<?php

namespace App\Mail;

class ReceiptMail
{
    public function build()
    {
        return $this;
    }
}
"#;

/// A jelentés sorai a fejsor nélkül (a fejsor név szerint felsorolja a kihagyott belépési pontokat / dinamikusakat).
fn body(out: &str) -> &str {
    out.split_once('\n').map_or("", |(_, rest)| rest)
}

fn shop() -> Project {
    Project::new(&[
        ("routes/web.php", ROUTES),
        ("app/Http/Controllers/OrderController.php", ORDER_CONTROLLER),
        (
            "app/Http/Controllers/CheckoutController.php",
            CHECKOUT_CONTROLLER,
        ),
        ("app/Http/Controllers/PingController.php", PING_CONTROLLER),
        (
            "app/Http/Controllers/ReportController.php",
            REPORT_CONTROLLER,
        ),
        ("app/Services/OrderService.php", ORDER_SERVICE),
        ("app/Services/StockService.php", STOCK_SERVICE),
        ("app/Services/PricingService.php", PRICING_SERVICE),
        ("app/Models/Order.php", ORDER_MODEL),
        ("app/Models/Product.php", PRODUCT_MODEL),
        ("app/Models/Ticket.php", TICKET_MODEL),
        ("app/Billing/Discounts.php", DISCOUNTS),
        ("app/Mail/ReceiptMail.php", MAIL),
        ("config/billing.php", BILLING_CONFIG),
        ("resources/views/orders/show.blade.php", ORDER_VIEW),
        ("tests/Feature/OrderServiceTest.php", SERVICE_TEST),
    ])
}

#[test]
fn dead_service_methods_are_found_and_dynamic_or_test_only_ones_are_not_reported() {
    let out = shop().unused("app/Services", &["--full"]);
    for dead in [
        "OrderService::legacyTotal",
        "OrderService::archiveOld",
        "StockService::debugDump",
        "PricingService::vat",
        "PricingService::applyCoupon",
    ] {
        assert!(out.contains(dead), "{dead}: {out}");
    }
    assert!(out.contains("unused in app/Services: "), "{out}");
    // `$this->$method()` és `call_user_func([$this, 'x'])`: dinamikusan hívott
    assert!(!body(&out).contains("OrderService::onlyDynamic"), "{out}");
    // `'export' . ucfirst($type)` → `$this->$method()`: a név elejét adó literál minden láthatóságra
    assert!(!body(&out).contains("OrderService::exportCsv"), "{out}");
    assert!(!body(&out).contains("OrderService::exportJson"), "{out}");
    assert!(
        out.contains("OrderService::legacyTotal  app/Services/OrderService.php:")
            && out.contains("(high: public)"),
        "{out}"
    );
    assert!(
        !body(&out).contains("OrderService::callableTarget"),
        "{out}"
    );
    // csak tesztből hívott: külön sor, nem „unused”
    assert!(
        out.contains("tests only (1): OrderService::testedOnly"),
        "{out}"
    );
    assert!(!body(&out).contains("OrderService::testedOnly  "), "{out}");
    // hívott metódusok
    assert!(!body(&out).contains("OrderService::place"), "{out}");
    assert!(!body(&out).contains("OrderService::settle"), "{out}");
    assert!(!body(&out).contains("PricingService::total"), "{out}");
    assert!(out.contains("(high: public)"), "{out}");
}

#[test]
fn model_dead_methods_are_found_but_not_relations_accessors_scopes_or_blade_calls() {
    let out = shop().unused("app/Models", &["--full"]);
    for dead in ["Product::oldPrice", "Ticket::open", "Ticket::isOpen"] {
        assert!(out.contains(dead), "{dead}: {out}");
    }
    for used in [
        "Order::items",
        "Order::getStatusLabelAttribute",
        "Order::scopeOpen",
        "Order::isOverdue",
        "Order::addItem",
    ] {
        assert!(!body(&out).contains(used), "{used}: {out}");
    }
}

#[test]
fn route_actions_invokables_and_mail_hooks_are_entry_points() {
    let out = shop().unused("app", &["--full"]);
    for entry in [
        "OrderController::store",
        "CheckoutController::pay",
        "PingController::__invoke",
        "ReportController::archive",
        "ReceiptMail::build",
    ] {
        assert!(!body(&out).contains(entry), "{entry}: {out}");
    }
    assert!(out.contains("ReportController::forgotten"), "{out}");
    assert!(out.contains("entry points "), "{out}");
}

#[test]
fn a_docblock_mention_is_unused_but_a_config_class_at_method_string_is_not() {
    let out = shop().unused("app/Billing", &[]);
    assert!(out.contains("Discounts::calledByNobody"), "{out}");
    assert!(!body(&out).contains("seasonalDiscount"), "{out}");
}

#[test]
fn the_default_output_is_short_and_in_hungarian_when_asked() {
    let project = shop();
    let out = project.unused("app", &[]);
    assert!(out.lines().count() <= 20, "{out}");
    assert!(out.contains(" high · "), "{out}");
    let hu = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["show", "app", "--format", "unused", "--project"])
        .arg(&project.0)
        .current_dir(&project.0)
        .env("CALLGRAPH_LANG", "hu")
        .env("CALLGRAPH_UPDATE_CHECK", "0")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .expect("callgraph runs");
    let hu = String::from_utf8(hu.stdout).unwrap();
    assert!(hu.contains("nem használt itt: app: "), "{hu}");
}

const REFUND_ROUTES: &str = r#"<?php

use App\Http\Controllers\RefundController;
use Illuminate\Support\Facades\Route;

Route::post('/refunds', [RefundController::class, 'store']);
"#;

const REFUND_CONTROLLER: &str = r#"<?php

namespace App\Http\Controllers;

use App\Services\RefundService;

class RefundController extends Controller
{
    public function store(RefundService $service)
    {
        $service->request(1, 5);

        return redirect('/');
    }
}
"#;

const REFUND_SERVICE: &str = r#"<?php

namespace App\Services;

use App\Events\RefundRequested;
use App\Models\Refund;
use App\Repositories\RefundRepository;

class RefundService
{
    public function request(RefundRepository $refunds, int $orderId, int $amount): Refund
    {
        $refund = $refunds->create($orderId, $amount);
        event(new RefundRequested($refund));

        return $refund;
    }
}
"#;

const REFUND_REPOSITORY: &str = r#"<?php

namespace App\Repositories;

use App\Models\Refund;

class RefundRepository
{
    public function create(int $orderId, int $amount): Refund
    {
        return new Refund();
    }
}
"#;

const REFUND_EVENT: &str = r#"<?php

namespace App\Events;

class RefundRequested
{
}
"#;

const NOTIFY_FINANCE: &str = r#"<?php

namespace App\Listeners;

use App\Events\RefundRequested;

class NotifyFinance
{
    public function handle(RefundRequested $event): void
    {
    }
}
"#;

const LOG_REFUND: &str = r#"<?php

namespace App\Refunds\Listeners;

use App\Events\RefundRequested;

class LogRefund
{
    public function handle(RefundRequested $event): void
    {
    }
}
"#;

const REFUND_PROVIDER: &str = r#"<?php

namespace App\Providers;

use App\Events\RefundRequested;
use App\Listeners\NotifyFinance;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\ServiceProvider;

class EventServiceProvider extends ServiceProvider
{
    public function boot(): void
    {
        Event::listen(RefundRequested::class, NotifyFinance::class);
    }
}
"#;

const REFUND_TEST: &str = r#"<?php

namespace Tests\Feature;

use App\Services\RefundService;

class RefundServiceTest
{
    public function test_request(RefundService $service)
    {
        $service->request(1, 5);
    }
}
"#;

fn refunds() -> Project {
    let mut files: Vec<(&str, &str)> = vec![
        ("routes/web.php", REFUND_ROUTES),
        (
            "app/Http/Controllers/RefundController.php",
            REFUND_CONTROLLER,
        ),
        ("app/Services/RefundService.php", REFUND_SERVICE),
        ("app/Repositories/RefundRepository.php", REFUND_REPOSITORY),
        ("app/Events/RefundRequested.php", REFUND_EVENT),
        ("app/Listeners/NotifyFinance.php", NOTIFY_FINANCE),
        ("app/Refunds/Listeners/LogRefund.php", LOG_REFUND),
        ("app/Providers/EventServiceProvider.php", REFUND_PROVIDER),
        ("tests/Feature/RefundServiceTest.php", REFUND_TEST),
    ];
    files.push((
        "app/Models/Refund.php",
        "<?php\n\nnamespace App\\Models;\n\nclass Refund\n{\n}\n",
    ));
    Project::new(&files)
}

#[test]
fn the_context_of_a_service_method_has_body_callers_callee_definition_and_the_test() {
    let out = shop().context("OrderService::place", "600");
    assert!(
        out.starts_with("context OrderService::place  app/Services/OrderService.php:"),
        "{out}"
    );
    assert!(out.contains("== body\n"), "{out}");
    assert!(
        out.contains("public function place(Order $order): Order"),
        "{out}"
    );
    assert!(out.contains("$this->settle($order);"), "{out}");
    assert!(
        out.contains("app/Http/Controllers/OrderController.php:14  OrderController::store  $service->place($order);"),
        "{out}"
    );
    assert!(out.contains("CheckoutController::pay"), "{out}");
    assert!(
        out.contains("Order::addItem(int $id): static  app/Models/Order.php:"),
        "{out}"
    );
    assert!(out.contains("== tests\n"), "{out}");
    assert!(out.contains("OrderServiceTest::test_place"), "{out}");
    assert!(out.contains("tokens of 600"), "{out}");
    assert!(out.len() <= 600 * 4 + 100, "{} bytes\n{out}", out.len());
}

#[test]
fn the_context_of_a_refund_request_has_the_repository_the_event_and_both_listeners() {
    let out = refunds().context("RefundService::request", "600");
    assert!(
        out.contains("RefundRepository::create(int $orderId, int $amount): Refund  app/Repositories/RefundRepository.php:"),
        "{out}"
    );
    assert!(out.contains("== wiring\n"), "{out}");
    assert!(
        out.contains("event(new RefundRequested($refund));"),
        "{out}"
    );
    assert!(out.contains("NotifyFinance::handle"), "{out}");
    // a csak a `handle(RefundRequested $e)` típus-jelzésből felismert (nem regisztrált, nem `app/Listeners` alatti)
    // figyelő is ott van, `?`-lel — mint az `--effects` és a `--format events` kimenetében
    let wide = refunds().context("RefundService::request", "1500");
    let unsure = wide
        .lines()
        .find(|line| line.contains("-> LogRefund::handle"))
        .unwrap_or_else(|| panic!("{wide}"));
    assert!(unsure.ends_with(" ?"), "{wide}");
    let registered = wide
        .lines()
        .find(|line| line.contains("-> NotifyFinance::handle"))
        .unwrap_or_else(|| panic!("{wide}"));
    assert!(!registered.ends_with(" ?"), "{wide}");
    assert!(out.contains("RefundController::store"), "{out}");
    assert!(out.contains("RefundServiceTest::test_request"), "{out}");
}

#[test]
fn a_small_budget_omits_lines_and_says_so() {
    let project = shop();
    let small = project.context("OrderService::place", "120");
    assert!(small.contains("omitted — raise --budget)"), "{small}");
    let large = project.context("OrderService::place", "1500");
    assert!(large.len() > small.len());
    // `--budget` szám nélkül az alapérték (600)
    let default = project.run("trace", &["OrderService::place", "--budget"]);
    assert!(default.contains("tokens of 600"), "{default}");
}

#[test]
fn an_unknown_budget_target_is_one_hint_line() {
    let out = shop().context("Nope::missing", "600");
    assert!(out.starts_with("? unknown target 'Nope::missing'"), "{out}");
    assert_eq!(out.lines().count(), 1, "{out}");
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
fn the_mcp_outline_unused_format_and_trace_budget_return_the_cli_text() {
    let project = shop();
    let mut session = Session::start(&project.0);
    let list = session.request(2, "tools/list", json!({}));
    let schema = list["tools"].to_string();
    assert!(schema.contains("\"unused\""), "{schema}");
    assert!(schema.contains("\"budget\""), "{schema}");
    let unused = session.request(
        3,
        "tools/call",
        json!({"name": "outline", "arguments": {"path": "app/Services", "format": "unused"}}),
    );
    let text = unused["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("OrderService::legacyTotal"), "{unused}");
    let context = session.request(
        4,
        "tools/call",
        json!({"name": "trace", "arguments": {"target": "OrderService::place", "budget": 600}}),
    );
    let text = context["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.starts_with("context OrderService::place"), "{context}");
}
