//! `callgraph show --uses <X>`: minden, ami egy névhez nyúl (PHP) — def / write / read / call / key / const / tpl.
//! Kitalált mintaprojekt (a tesztben írva): két osztály azonos nevű mezővel (családszűrés), tömb-kulcsok, request-kulcsok,
//! validációs szabály, Blade-sablon, konfig, konstans; a korlátok és a `--full`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const ORDER: &str = "<?php
namespace App\\Models;
class Order extends Base
{
    protected string $status = 'new';
    protected $fillable = ['status', 'total'];
    const STATUS_NEW = 'new';
    public function cancel() { $this->status = 'cancelled'; }
    public function label() { return $this->status; }
    public function total() { return 1; }
}
";

const BASE: &str = "<?php
abstract class Base
{
    public function reset() { $this->status = 'new'; }
}
";

const TICKET: &str = "<?php
class Ticket
{
    private string $status;
    public function open() { $this->status = 'open'; return Other::STATUS_NEW; }
}
";

const BILLING: &str = "<?php
class Billing
{
    public function close(Order $order, $item)
    {
        $order->status = 'closed';
        $item->status .= '!';
        $x = $order->total();
        return Order::STATUS_NEW;
    }
}
";

const CONTROLLER: &str = "<?php
class OrderController
{
    public function index($request)
    {
        $a = request('status');
        $b = $request->validate(['status' => 'required|in:new,closed']);
        $c = $request->input('status');
        $d = ['status' => 1];
    }
}
";

const BLADE: &str = "<span>{{ $order->status }}</span>
<b>{{ $o->total() }}</b>
";

const CONFIG: &str = "<?php
return ['status' => 'x'];
";

struct Project(PathBuf);

impl Project {
    fn files(files: &[(&str, &str)]) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-uses-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        Self(dir.canonicalize().unwrap())
    }

    fn shop() -> Self {
        Self::files(&[
            ("app/Models/Order.php", ORDER),
            ("app/Models/Base.php", BASE),
            ("app/Models/Ticket.php", TICKET),
            ("app/Services/Billing.php", BILLING),
            ("app/Http/Controllers/OrderController.php", CONTROLLER),
            ("resources/views/orders/show.blade.php", BLADE),
            ("config/orders.php", CONFIG),
        ])
    }

    /// `<args> --project <dir>` (a `field` parancs).
    fn field(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .output()
            .expect("callgraph runs");
        String::from_utf8(out.stdout).unwrap().replace('\\', "/")
    }

    /// `show <args> --project <dir>`; Windowson `\` az elválasztó: az elvárt sorok `/`-rel vannak írva.
    fn run(&self, args: &[&str]) -> String {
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

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_class_member_is_filtered_to_the_family_and_marks_uncertain_receivers() {
    let out = Project::shop().run(&["--uses", "Order.status"]);
    assert!(
        out.starts_with("uses Order.status · def 1 · write 4 · read 1 · key 5 · tpl 1\n"),
        "{out}"
    );
    assert!(
        out.contains("def   app/Models/Order.php:5 protected string $status\n"),
        "{out}"
    );
    // az ős és a leszármazott írása is a családé; a változó neve az osztályra utal (`$order`): biztos
    assert!(
        out.contains("write app/Models/Base.php:4 Base::reset =\n"),
        "{out}"
    );
    assert!(
        out.contains("write app/Models/Order.php:8 cancel =\n"),
        "{out}"
    );
    assert!(
        out.contains("write app/Services/Billing.php:6 Billing::close =\n"),
        "{out}"
    );
    // a `Ticket` is deklarál `status`-t: a `$item` receiver nem bizonyítható
    assert!(
        out.contains("write app/Services/Billing.php:7 .= ?\n"),
        "{out}"
    );
    assert!(
        out.contains("read  app/Models/Order.php:9 label\n"),
        "{out}"
    );
    // a kulcsok az osztályra hivatkozó fájlokból is (controller `validate` / `input`), négy hely után összesítve
    assert!(
        out.contains("key   app/Http/Controllers/OrderController.php:6 $a = request('status');\n"),
        "{out}"
    );
    assert!(
        out.contains("      +1 in 1 file (--full / full: true lists all)\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "tpl   resources/views/orders/show.blade.php:1 <span>{{ $order->status }}</span>\n"
        ),
        "{out}"
    );
    // a másik osztály saját mezője és a konfig nem a modell családjáé
    assert!(!out.contains("Ticket.php"), "{out}");
    assert!(!out.contains("config/"), "{out}");
}

#[test]
fn a_bare_name_lists_the_method_its_calls_the_array_key_and_the_blade_use() {
    let out = Project::shop().run(&["--uses", "total"]);
    assert!(
        out.contains("def   app/Models/Order.php:10 public function total() { return 1; }\n"),
        "{out}"
    );
    assert!(
        out.contains("call  app/Services/Billing.php:8 $x = $order->total();\n"),
        "{out}"
    );
    assert!(
        out.contains("key   app/Models/Order.php:6 protected $fillable = ['status', 'total'];\n"),
        "{out}"
    );
    assert!(
        out.contains("tpl   resources/views/orders/show.blade.php:2 <b>{{ $o->total() }}</b>\n"),
        "{out}"
    );
}

#[test]
fn a_bare_name_that_is_no_method_has_no_call_lines() {
    // a `status` sehol sem metódus: a `->status(` jellegű hívások nem számítanak (nincs ilyen), a mező-írás igen
    let out = Project::shop().run(&["--uses", "status"]);
    assert!(!out.contains("\ncall "), "{out}");
    assert!(
        out.contains("write app/Services/Billing.php:6 Billing::close =\n"),
        "{out}"
    );
    // a másik osztály mezője csupasz névnél is a lista része
    assert!(out.contains("app/Models/Ticket.php:5"), "{out}");
}

#[test]
fn a_quoted_name_finds_only_keys_and_caps_the_list() {
    let project = Project::shop();
    let out = project.run(&["--uses", "'status'"]);
    assert!(out.starts_with("uses 'status' · def 1 · key 5\n"), "{out}");
    assert!(
        out.contains("key   app/Http/Controllers/OrderController.php:6 $a = request('status');\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "key   app/Http/Controllers/OrderController.php:7 $b = $request->validate(['status' => 'required|in:new,closed']);\n"
        ) || out.contains("OrderController.php:7 $b = $request->validate(['status' => 'required|in:new,clo"),
        "{out}"
    );
    assert!(
        out.contains("OrderController.php:8 $c = $request->input('status');"),
        "{out}"
    );
    // a konfig-kulcs deklaráció
    assert!(
        out.contains("def   config/orders.php:2 return ['status' => 'x'];\n"),
        "{out}"
    );
    // négy hely: előbb fájlonként egy (a modell egyetlen kulcsa nem szorul ki), a többi összesítve; a mező-hozzáférés
    // nem kulcs
    assert!(out.contains("key   app/Models/Order.php:6 "), "{out}");
    assert!(!out.contains("OrderController.php:9"), "{out}");
    assert!(
        out.contains("      +1 in 1 file (--full / full: true lists all)\n"),
        "{out}"
    );
    assert!(!out.contains("\nwrite"), "{out}");

    let full = project.run(&["--uses", "'status'", "--full"]);
    assert!(full.contains("key   app/Models/Order.php:6 "), "{full}");
    assert!(
        full.contains("OrderController.php:9 $d = ['status' => 1];"),
        "{full}"
    );
    assert!(!full.contains(" in "), "{full}");
}

#[test]
fn a_class_constant_lists_the_declaration_and_the_qualified_uses() {
    let out = Project::shop().run(&["--uses", "Order::STATUS_NEW"]);
    assert!(
        out.starts_with("uses Order::STATUS_NEW · def 1 · const 1\n"),
        "{out}"
    );
    assert!(
        out.contains("def   app/Models/Order.php:7 const STATUS_NEW = 'new';\n"),
        "{out}"
    );
    assert!(
        out.contains("const app/Services/Billing.php:9 return Order::STATUS_NEW;\n"),
        "{out}"
    );
    // `Other::STATUS_NEW` másik osztályé
    assert!(!out.contains("Ticket.php"), "{out}");
}

#[test]
fn the_per_kind_caps_apply_and_full_lifts_them() {
    let mut files: Vec<(String, String)> = Vec::new();
    for i in 0..8 {
        files.push((
            format!("app/W{i}.php"),
            format!(
                "<?php\nclass W{i}\n{{\n    public function run() {{ $this->flag = {i}; }}\n    public function get() {{ return $this->flag; }}\n}}\n"
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let project = Project::files(&refs);
    let out = project.run(&["--uses", "flag"]);
    assert!(out.starts_with("uses flag · write 8 · read 8\n"), "{out}");
    // write: legfeljebb 6 fájl; read: 4 hely
    assert!(out.contains("write app/W5.php:4 W5::run =\n"), "{out}");
    assert!(!out.contains("write app/W6.php"), "{out}");
    assert!(
        out.contains("      +2 in 2 files (--full / full: true lists all)\n"),
        "{out}"
    );
    assert!(out.contains("read  app/W3.php:5 W3::get\n"), "{out}");
    assert!(!out.contains("read  app/W4.php"), "{out}");
    assert!(
        out.contains("      +4 in 4 files (--full / full: true lists all)\n"),
        "{out}"
    );

    let full = project.run(&["--uses", "flag", "--full"]);
    assert!(full.contains("write app/W7.php:4 W7::run =\n"), "{full}");
    assert!(full.contains("read  app/W7.php:5 W7::get\n"), "{full}");
    assert!(!full.contains(" in "), "{full}");
}

#[test]
fn a_path_narrows_the_listing_but_not_the_class_family() {
    let out = Project::shop().run(&["app/Services", "--uses", "Order.status"]);
    assert!(out.contains("app/Services/Billing.php:6"), "{out}");
    assert!(!out.contains("Order.php"), "{out}");
    assert!(!out.contains("Base.php"), "{out}");
}

#[test]
fn an_unknown_class_and_a_bad_target_get_one_line_answers() {
    let project = Project::shop();
    let out = project.run(&["--uses", "Ordr.status"]);
    assert!(
        out.starts_with("class Ordr not found in the project's PHP files\n"),
        "{out}"
    );
    assert!(out.contains("status is declared in: "), "{out}");
    let none = project.run(&["--uses", "nothing_like_this"]);
    assert!(
        none.starts_with("nothing_like_this: no touchpoint found (searched "),
        "{none}"
    );
    assert_eq!(none.lines().count(), 1, "{none}");
}

const COMPOSER: &str =
    r#"{"name": "fixture/uses-app", "require": {"php": "^8.2", "laravel/framework": "^12.0"}}"#;

const MIGRATION: &str = r"<?php

use Illuminate\Database\Migrations\Migration;
use Illuminate\Database\Schema\Blueprint;
use Illuminate\Support\Facades\Schema;

return new class extends Migration {
    public function up(): void
    {
        Schema::create('clients', function (Blueprint $table) {
            $table->id();
            $table->string('name');
            $table->string('phone', 50)->nullable();
        });
    }
};
";

const MODEL: &str = r"<?php

namespace App\Models;

use Illuminate\Database\Eloquent\Model;

class Client extends Model
{
    protected $fillable = ['name', 'phone'];

    public function call(): string
    {
        return $this->phone;
    }
}
";

const REQUEST: &str = r"<?php

namespace App\Http\Requests;

use Illuminate\Foundation\Http\FormRequest;

class StoreClientRequest extends FormRequest
{
    public function rules(): array
    {
        return [
            'name' => ['required', 'string'],
            'phone' => ['nullable', 'string', 'max:50'],
        ];
    }
}
";

const RESOURCE: &str = r"<?php

namespace App\Http\Resources;

use Illuminate\Http\Resources\Json\JsonResource;

class ClientResource extends JsonResource
{
    public function toArray($request): array
    {
        return [
            'phone' => $this->phone,
        ];
    }
}
";

const FACTORY: &str = r"<?php

namespace Database\Factories;

use Illuminate\Database\Eloquent\Factories\Factory;

class ClientFactory extends Factory
{
    public function definition(): array
    {
        return [
            'phone' => fake()->phoneNumber(),
        ];
    }
}
";

const TS_TYPE: &str = "export interface Client {
    id: number;
    phone: string | null;
}
";

/// A Laravel-modellnél a `--uses` a `field` érintési pontjait is hozza (col / model / rule / res / fact / fe), ugyanazon a
/// `fájl:soron` egyszer; a `field` minden `fájl:sora` benne van.
#[test]
fn a_laravel_model_member_includes_every_field_touchpoint() {
    let project = Project::files(&[
        ("composer.json", COMPOSER),
        (
            "database/migrations/2026_01_01_000000_create_clients_table.php",
            MIGRATION,
        ),
        ("app/Models/Client.php", MODEL),
        ("app/Http/Requests/StoreClientRequest.php", REQUEST),
        ("app/Http/Resources/ClientResource.php", RESOURCE),
        ("database/factories/ClientFactory.php", FACTORY),
        ("resources/js/types/client.ts", TS_TYPE),
    ]);
    let uses = project.run(&["--uses", "Client.phone"]);
    for kind in ["col   ", "model ", "rule  ", "res   ", "fact  ", "fe    "] {
        assert!(
            uses.lines().any(|l| l.starts_with(kind)),
            "missing {kind}: {uses}"
        );
    }
    assert!(
        uses.contains("col   database/migrations/2026_01_01_000000_create_clients_table.php:13 string(50) nullable\n"),
        "{uses}"
    );
    // a kimenet sorrendje: col, model, rule, res, fact, (def / write / read …), fe
    let order: Vec<usize> = ["col ", "model ", "rule ", "res ", "fact ", "fe "]
        .iter()
        .map(|k| uses.lines().position(|l| l.starts_with(k)).unwrap())
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{uses}");
    // a `field` kimenetének minden `fájl:sora` megvan a `--uses` kimenetében
    let field = project.field(&["field", "Client.phone"]);
    for line in field.lines().skip(1) {
        let Some(place) = line.split_whitespace().nth(1) else {
            continue;
        };
        if place.contains(':') && !line.starts_with("missing") {
            let place = place.trim_end_matches('?');
            assert!(
                uses.contains(place),
                "{place} not in:\n{uses}\nfield:\n{field}"
            );
        }
    }
    // a mező-olvasás a modellből (`call()`), a fillable-sor csak egyszer (a modell-sorban)
    assert!(uses.contains("read  app/Models/Client.php:13"), "{uses}");
    assert!(!uses.contains("\nkey   app/Models/Client.php:9"), "{uses}");
}

const TYPED_ORDER: &str = "<?php
namespace App\\Models;
class Order
{
    public string $status = 'new';
}
";

const TYPED_TICKET: &str = "<?php
namespace App\\Models;
class Ticket
{
    public string $status = 'open';
}
";

const TICKET_CONTROLLER: &str = "<?php
namespace App\\Http;
use App\\Models\\Ticket;
class TicketController
{
    public function close(Ticket $ticket, $thing)
    {
        $ticket->status = 'closed';
        $thing->status = 'x';
    }
}
";

const REPORT_CONTROLLER: &str = "<?php
namespace App\\Http;
use App\\Models\\Order;
use App\\Models\\Ticket;
class ReportController
{
    /** @var Order */
    private $current;

    public function __construct(private Order $latest, private Ticket $ticket)
    {
    }

    public function summary()
    {
        $made = new Order();
        return [$this->current->status, $this->latest->status, $this->ticket->status, $made->status];
    }
}
";

/// A fogadó típusa dönt, ha ismert: a más osztályra típusozott paraméter / property helye kimarad (nem `?`), a
/// `@var` / promotált property és a `new X` helye biztos; típus nélkül a régi szabály (`?`).
#[test]
fn a_typed_receiver_decides_and_an_untyped_one_keeps_the_mark() {
    let project = Project::files(&[
        ("app/Models/Order.php", TYPED_ORDER),
        ("app/Models/Ticket.php", TYPED_TICKET),
        ("app/Http/TicketController.php", TICKET_CONTROLLER),
        ("app/Http/ReportController.php", REPORT_CONTROLLER),
    ]);
    let out = project.run(&["--uses", "Order.status"]);
    assert!(
        out.starts_with("uses Order.status · def 1 · write 1 · read 1\n"),
        "{out}"
    );
    // `Ticket $ticket`: a Ticket mezője, nem szerepel; a típus nélküli `$thing` bizonytalan
    assert!(!out.contains("TicketController.php:8"), "{out}");
    assert!(
        out.contains("write app/Http/TicketController.php:9 TicketController::close = ?\n"),
        "{out}"
    );
    // `@var Order`, promotált `Order $latest`, `new Order()`: mind biztos (egy sorban három olvasás → egy hely)
    assert!(
        out.contains("read  app/Http/ReportController.php:17 ReportController::summary\n"),
        "{out}"
    );
    // a `field` ugyanígy dönt
    let field = project.field(&["field", "Order.status"]);
    assert!(!field.contains("TicketController.php:8"), "{field}");
    assert!(
        field.contains("write     app/Http/TicketController.php:9 TicketController::close =?"),
        "{field}"
    );
    assert!(
        field.contains("app/Http/ReportController.php:17 ReportController::summary"),
        "{field}"
    );
    assert!(!field.contains("summary?"), "{field}");
}

const BILLING_INVOICE: &str = "<?php
namespace App\\Billing;
class Invoice
{
    public function total(): float { return 1.0; }
}
";

const LEGACY_INVOICE: &str = "<?php
namespace App\\Legacy;
class Invoice
{
    public function total(): float { return 2.0; }
}
";

const INVOICE_SERVICE: &str = "<?php
namespace App\\Billing;
class InvoiceService
{
    public function render(array $lines, $cart): string
    {
        $invoice = new Invoice($lines);
        $sum = $cart->total;
        return (string) $invoice->total();
    }
}
";

const LEGACY_EXPORTER: &str = "<?php
namespace App\\Legacy;
class LegacyExporter
{
    public function export(array $rows): string
    {
        $invoice = new Invoice($rows);
        return (string) $invoice->total();
    }
}
";

/// `Osztály::metódus`: a hívások a hívó-indexből (a típusra feloldott hívás biztos), a `->total` tulajdonság-olvasás
/// nem szerepel. Két azonos rövid nevű osztály: a rövid névre az első sor mindkettőt megnevezi, a teljes név egyet
/// választ (a másik osztály hívója és deklarációja kimarad).
#[test]
fn a_method_takes_its_calls_from_the_index_and_a_full_name_picks_one_class() {
    let project = Project::files(&[
        ("app/Billing/Invoice.php", BILLING_INVOICE),
        ("app/Legacy/Invoice.php", LEGACY_INVOICE),
        ("app/Billing/InvoiceService.php", INVOICE_SERVICE),
        ("app/Legacy/LegacyExporter.php", LEGACY_EXPORTER),
    ]);
    // a kimenetben a `\` `/`-re cserélve áll (lásd `run`)
    let both = project.run(&["--uses", "Invoice::total"]);
    let mut lines = both.lines();
    let first = lines.next().unwrap_or_default();
    assert!(
        first.starts_with("2 classes named Invoice, merged below: "),
        "{both}"
    );
    assert!(
        first.contains("App/Billing/Invoice (app/Billing/Invoice.php:3)"),
        "{both}"
    );
    assert!(
        first.contains("App/Legacy/Invoice (app/Legacy/Invoice.php:3)"),
        "{both}"
    );
    assert_eq!(
        lines.next(),
        Some("uses Invoice::total · def 2 · call 2"),
        "{both}"
    );
    assert!(
        both.contains(
            "call  app/Billing/InvoiceService.php:9 return (string) $invoice->total();\n"
        ),
        "{both}"
    );
    assert!(
        both.contains("call  app/Legacy/LegacyExporter.php:8 return (string) $invoice->total();\n"),
        "{both}"
    );
    // a `$cart->total` tulajdonság-olvasás nem a metódus helye
    assert!(!both.contains("\nread "), "{both}");
    assert!(!both.contains("InvoiceService.php:8"), "{both}");

    let one = project.run(&["--uses", "App\\Billing\\Invoice::total"]);
    assert!(
        one.starts_with("uses App/Billing/Invoice::total · def 1 · call 1\n"),
        "{one}"
    );
    assert!(
        one.contains(
            "def   app/Billing/Invoice.php:5 public function total(): float { return 1.0; }\n"
        ),
        "{one}"
    );
    assert!(
        one.contains("call  app/Billing/InvoiceService.php:9 return (string) $invoice->total();\n"),
        "{one}"
    );
    assert!(!one.contains("Legacy"), "{one}");
    assert!(!one.contains(" ?\n"), "{one}");
}

/// Fajtánként négy hely, de előbb fájlonként egy: egy fájl sok helye nem szorítja ki a másik fájl egyetlen helyét; a
/// `key` sor kimarad, ha ugyanaz a `fájl:sor` már `write` / `read`.
#[test]
fn the_cap_takes_one_site_per_file_first_and_a_key_on_an_access_line_is_dropped() {
    let project = Project::files(&[
        (
            "app/A.php",
            "<?php\nclass A\n{\n    public $rate;\n    public function f($r) {\n        $a = ['rate' => 1];\n        $b = ['rate' => 2];\n        $c = ['rate' => 3];\n        $d = ['rate' => 4];\n        $e = ['rate' => $this->rate];\n    }\n}\n",
        ),
        (
            "app/B.php",
            "<?php\nclass B\n{\n    public function g(A $a) { return ['rate' => 5]; }\n}\n",
        ),
    ]);
    let out = project.run(&["--uses", "A.rate"]);
    // az A.php:10 olvasás is: ott nincs külön `key` sor
    assert!(
        out.starts_with("uses A.rate · def 1 · read 1 · key 5\n"),
        "{out}"
    );
    assert!(out.contains("read  app/A.php:10 f\n"), "{out}");
    assert!(!out.contains("key   app/A.php:10"), "{out}");
    // a B.php egyetlen kulcsa a négy hely között van, az A.php negyedik kulcsa összesítve
    assert!(out.contains("key   app/B.php:4 "), "{out}");
    assert!(out.contains("key   app/A.php:8 "), "{out}");
    assert!(!out.contains("key   app/A.php:9 "), "{out}");
    assert!(
        out.contains("      +1 in 1 file (--full / full: true lists all)\n"),
        "{out}"
    );
}
