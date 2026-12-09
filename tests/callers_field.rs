//! `callgraph callers <Osztály>.<mező> [--depth N]`: „ki változtathatja meg” — a 0. szint a mező írás-helyei
//! metódusonként, az 1…N. szint az író metódusok hívói (a route belépési pontként), egy hívásban. Kitalált
//! mintaprojekt (a tesztben írva): egy `Order` a `status` mezővel, négy biztos író (kettő a saját osztályban), egy
//! bizonytalan (`?`, típus nélküli fogadó), egy másik osztály azonos nevű mezője (csali) és két route.
//! Ugyanitt: az `api` formátum `inherited:` szakasza több fájlból (trait a projektből, szülő a `vendor` mappából).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const COMPOSER: &str = r#"{"name":"fixture/app","require":{"laravel/framework":"^11.0"},"autoload":{"psr-4":{"App\\":"app/"}}}
"#;

const ORDER: &str = "<?php
namespace App;
class Order
{
    public string $status = 'new';

    public function markPaid(): void
    {
        $this->status = 'paid';
    }

    public function cancel(): void
    {
        $this->status = 'cancelled';
    }
}
";

const ORDER_SERVICE: &str = "<?php
namespace App;
class OrderService
{
    public function settle(Order $order): void
    {
        $order->markPaid();
    }

    public function place(Order $order): void
    {
        $order->status = 'new';
        $this->settle($order);
    }
}
";

const ORDER_CONTROLLER: &str = "<?php
namespace App;
class OrderController
{
    public function __construct(private OrderService $service)
    {
    }

    public function update(Order $order): void
    {
        $order->status = 'updated';
    }

    public function store(Order $order): void
    {
        $this->service->place($order);
    }
}
";

/// Csali: másik osztály azonos nevű mezője.
const TICKET: &str = "<?php
namespace App;
class Ticket
{
    public string $status = 'open';

    public function close(): void
    {
        $this->status = 'closed';
    }
}
";

/// Típus nélküli fogadó: bizonytalan (`?`) írás.
const SLOPPY: &str = "<?php
namespace App;
class Sloppy
{
    public function touch($thing): void
    {
        $thing->status = 'x';
    }
}
";

/// Író, akit senki sem hív közvetlenül (konfigból hívott akció).
const ARCHIVE: &str = "<?php
namespace App;
class ArchiveAction
{
    public function handle(Order $order): void
    {
        $order->status = 'archived';
    }
}
";

const ROUTES: &str = "<?php
use App\\OrderController;
use Illuminate\\Support\\Facades\\Route;

Route::put('orders/{order}', [OrderController::class, 'update']);
Route::post('orders', [OrderController::class, 'store']);
";

/// Trait a projektből és modell a `vendor`-beli szülővel (az `api` `inherited:` szakaszához).
const AUDITED: &str = "<?php
namespace App\\Concerns;
trait Audited
{
    public function describe(): string
    {
        return 'audited';
    }
}
";

const INVOICE: &str = "<?php
namespace App\\Models;
use App\\Concerns\\Audited;
use Illuminate\\Database\\Eloquent\\Model;
class Invoice extends Model
{
    use Audited;

    public function save(): bool
    {
        return true;
    }
}
";

const VENDOR_MODEL: &str = "<?php
namespace Illuminate\\Database\\Eloquent;
abstract class Model
{
    public function save()
    {
        return true;
    }

    public function delete()
    {
        return true;
    }

    public function fresh()
    {
        return $this;
    }

    protected function boot()
    {
    }
}
";

const PSR4: &str = "<?php
$vendorDir = dirname(__DIR__);
$baseDir = dirname($vendorDir);

return array(
    'Illuminate\\\\' => array($vendorDir . '/laravel/framework/src/Illuminate'),
    'App\\\\' => array($baseDir . '/app'),
);
";

struct Project(PathBuf);

impl Project {
    fn shop() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-callers-field-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let files = [
            ("composer.json", COMPOSER),
            ("app/Order.php", ORDER),
            ("app/OrderService.php", ORDER_SERVICE),
            ("app/OrderController.php", ORDER_CONTROLLER),
            ("app/Ticket.php", TICKET),
            ("app/Sloppy.php", SLOPPY),
            ("app/ArchiveAction.php", ARCHIVE),
            ("app/Concerns/Audited.php", AUDITED),
            ("app/Models/Invoice.php", INVOICE),
            ("routes/api.php", ROUTES),
            ("vendor/composer/autoload_psr4.php", PSR4),
            (
                "vendor/laravel/framework/src/Illuminate/Database/Eloquent/Model.php",
                VENDOR_MODEL,
            ),
        ];
        for (path, text) in files {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        Self(dir.canonicalize().unwrap())
    }

    fn raw(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env_remove("CALLGRAPH_NO_GRAPH")
            .output()
            .expect("callgraph runs")
    }

    /// `<args> --project <dir>` kimenete; Windowson `\` az elválasztó: az elvárt sorok `/`-rel vannak írva.
    fn run(&self, args: &[&str]) -> String {
        let out = self.raw(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_writers_of_a_field_and_their_callers_come_in_one_call() {
    let project = Project::shop();
    let out = project.run(&["callers", "Order.status", "--depth", "2"]);
    assert!(
        out.starts_with(
            "Order.status  app/Order.php:5\n== level 0 — writes (6; ? = receiver type unknown, callers not followed)\n"
        ),
        "{out}"
    );
    let (writes, rest) = out
        .split_once("== level 1 — callers of the writers\n")
        .expect(&out);
    // 0. szint: metódusonként az írás sora a kóddal; a saját osztály és a típusos fogadó biztos
    for expected in [
        "  app/Order.php  Order::markPaid()  L7-10\n    L9 │ $this->status = 'paid';\n",
        "  app/Order.php  Order::cancel()  L12-15\n    L14 │ $this->status = 'cancelled';\n",
        "  app/OrderService.php  OrderService::place()  L10-14\n    L12 │ $order->status = 'new';\n",
        "  app/OrderController.php  OrderController::update()  L9-12\n    L11 │ $order->status = 'updated';\n",
        "  app/ArchiveAction.php  ArchiveAction::handle()  L5-8\n    L7 │ $order->status = 'archived';\n",
        // típus nélküli fogadó: `?`, és a hívóit nem követi
        "  app/Sloppy.php  Sloppy::touch()  L5-8\n    L7 ? │ $thing->status = 'x';\n",
    ] {
        assert!(writes.contains(expected), "{expected}\n{out}");
    }
    // a másik osztály azonos nevű mezője nem ennek a mezőnek az írása
    assert!(!out.contains("Ticket"), "{out}");
    let (level1, level2) = rest
        .split_once("== level 2 — calls the previous level\n")
        .expect(&out);
    // 1. szint: az írók hívói, `← író` jelöléssel; a route belépési pont
    assert!(
        level1.contains(
            "  routes/api.php:5 (route)  ← OrderController::update │ Route::put('orders/{order}'"
        ),
        "{out}"
    );
    assert!(
        level1.contains("  app/OrderService.php  OrderService::settle()  L5-8  ← "),
        "{out}"
    );
    assert!(level1.contains("    L7 │ $order->markPaid();\n"), "{out}");
    assert!(
        level1.contains("  app/OrderController.php  OrderController::store()  L14-17  ← "),
        "{out}"
    );
    // akinek nincs biztos hívója (konfigból hívott akció lehet): egy sorban megnevezve
    assert!(
        level1.contains("  no certain caller: ArchiveAction::handle, Order::cancel\n"),
        "{out}"
    );
    assert!(!level1.contains("Sloppy"), "{out}");
    // 2. szint: a hívók hívói
    assert!(
        level2.contains(
            "  app/OrderService.php  OrderService::place()  L10-14  ← settle\n    L13 │ $this->settle($order);\n"
        ),
        "{out}"
    );
    assert!(
        level2.contains(
            "  routes/api.php:6 (route)  ← OrderController::store │ Route::post('orders'"
        ),
        "{out}"
    );
}

#[test]
fn the_default_depth_is_the_writers_and_their_direct_callers() {
    let project = Project::shop();
    let out = project.run(&["callers", "Order.status"]);
    assert!(out.contains("== level 0 — writes (6"), "{out}");
    assert!(
        out.contains("== level 1 — callers of the writers\n"),
        "{out}"
    );
    assert!(!out.contains("== level 2"), "{out}");
    // a teljes (névteres) osztálynév és a `<fájl>::<mező>` cél ugyanazt adja
    let full = project.run(&["callers", "App\\Order.status"]);
    assert_eq!(out, full);
    let file = project.0.join("app").join("Order.php");
    let anchored = project.run(&["callers", &format!("{}::status", file.display())]);
    assert_eq!(out, anchored);
}

#[test]
fn a_dotted_target_that_is_no_php_field_stays_a_pattern() {
    let project = Project::shop();
    // az osztály megvan, de ilyen mezője nincs: minta-keresés, mint eddig (nulla találat: egy sor a hibakimeneten)
    let out = project.raw(&["callers", "Order.nothing"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no call target matches 'Order.nothing'"),
        "{out:?}"
    );
    // a `--format json` mindig a minta-keresésé
    let json = project.raw(&["callers", "Order.status", "--format", "json"]);
    assert!(json.status.success(), "{json:?}");
    assert!(
        !String::from_utf8_lossy(&json.stdout).contains("level 0"),
        "{json:?}"
    );
}

#[test]
fn the_api_lists_inherited_members_across_files_and_sums_up_the_vendor_parent() {
    let project = Project::shop();
    let out = project.run(&["show", "app/Models/Invoice.php", "--format", "api"]);
    // a saját metódus a vendor-szülő törzsét írja felül
    assert!(
        out.contains("    save(): bool  L9  overrides Model::save\n"),
        "{out}"
    );
    // a projekt trait-je soronként (úttal), a vendor-szülő publikus metódusai összegezve
    assert!(
        out.contains(
            "  inherited:\n    describe(): string  ← Audited app/Concerns/Audited.php:5 (trait)\n    +2 from Model\n"
        ),
        "{out}"
    );
    assert!(!out.contains("delete") && !out.contains("fresh"), "{out}");
}
