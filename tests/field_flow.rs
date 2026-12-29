//! `field` folyam-sorai: a kérés-kulcsból a modell-mezőig (`request  Controller::method Lnn … → …`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const COMPOSER: &str = r#"{ "name": "fixture/flow-app", "require": { "php": "^8.2", "laravel/framework": "^11.0" },
"autoload": { "psr-4": { "App\\": "app/" } } }"#;

const MIGRATION: &str = r"<?php
use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration {
    public function up(): void
    {
        Schema::create('orders', function (Blueprint $table) {
            $table->id();
            $table->string('title');
            $table->string('status');
        });
    }
};
";

const MODEL: &str = r"<?php
namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Order extends Model
{
    protected $fillable = ['title', 'status'];
}
";

const TICKET: &str = r"<?php
namespace App\Models;

class Ticket extends \Illuminate\Database\Eloquent\Model {}
";

const REQUEST: &str = r"<?php
namespace App\Http\Requests;

use Illuminate\Foundation\Http\FormRequest;

class UpdateOrderRequest extends FormRequest
{
    public function rules(): array
    {
        return ['status' => 'required|in:open,closed'];
    }
}
";

const CONTROLLER: &str = r"<?php
namespace App\Http\Controllers;

use App\Http\Requests\UpdateOrderRequest;
use App\Models\Order;
use Illuminate\Http\Request;

class OrderController
{
    public function update(UpdateOrderRequest $request, Order $order)
    {
        $status = $request->validated('status');
        $order->status = $status;
        $order->save();
    }

    public function store(Request $request)
    {
        Order::create($request->only(['title', 'status']));
    }

    public function close(Request $request, Order $order)
    {
        if ($request->boolean('x')) {
            $order->status = $request->input('state');
        }
    }

    public function bulk(UpdateOrderRequest $request, Order $order)
    {
        $order->update($request->validated());
    }
}
";

const SERVICE: &str = r"<?php
namespace App\Services;

use App\Models\Order;

class OrderService
{
    public function cancel(Order $order): void
    {
        $order->status = 'cancelled';
    }
}
";

const OTHER: &str = r"<?php
namespace App\Http\Controllers;

use App\Models\Ticket;
use Illuminate\Http\Request;

class TicketController
{
    private string $status;

    public function store(Request $request, Ticket $ticket)
    {
        $this->status = $request->status;
        $ticket->status = $request->status;
    }
}
";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("callgraph-flow-{id}-{}-{n}", std::process::id()));
        for (path, text) in [
            ("composer.json", COMPOSER),
            (
                "database/migrations/2026_01_01_000000_create_orders_table.php",
                MIGRATION,
            ),
            ("app/Models/Order.php", MODEL),
            ("app/Models/Ticket.php", TICKET),
            ("app/Http/Requests/UpdateOrderRequest.php", REQUEST),
            ("app/Http/Controllers/OrderController.php", CONTROLLER),
            ("app/Http/Controllers/TicketController.php", OTHER),
            ("app/Services/OrderService.php", SERVICE),
        ] {
            let target = root.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn field(&self, target: &str) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(["field", target, "--project"])
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        // Windowson `\` az út-elválasztó
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn requests(out: &str) -> Vec<&str> {
    out.lines().filter(|l| l.starts_with("request ")).collect()
}

#[test]
fn request_keys_reach_model_columns_with_their_lines() {
    let fixture = Fixture::new();
    let out = fixture.field("Order.status");
    assert_eq!(
        requests(&out),
        [
            "request   OrderController::update L12 $request->validated('status') → $order->status (L13)",
            "request   OrderController::store L19 $request->only()['status'] → Order::create[status] (L19)",
            "request   OrderController::bulk L31 $request->validated() → $order->update[status] (L31)",
            "request   OrderController::close L25 $request->input('state') → $order->status (L25)?",
        ],
        "{out}"
    );
    // a literál-írás a meglévő `write` sorban; más osztály azonos nevű mezője nem folyik ide
    assert!(
        out.contains("app/Services/OrderService.php:10 OrderService::cancel ="),
        "{out}"
    );
    // a tárolt tényekből másodszorra is ugyanaz
    assert_eq!(fixture.field("Order.status"), out);
}

#[test]
fn a_validated_bulk_write_only_reaches_listed_keys() {
    let out = Fixture::new().field("Order.title");
    assert_eq!(
        requests(&out),
        [
            "request   OrderController::store L19 $request->only()['title'] → Order::create[title] (L19)"
        ],
        "{out}"
    );
}
