//! `callgraph show --uses <Osztály>` és `--uses <config.kulcs>`: osztály-használat (megvalósítók, konténer-bekötés,
//! konfig-érték, `new`, típusjelzés) és a konfig-kulcs gyerekei / olvasói egy hívásban; a `--format unused` soha nem
//! példányosított megvalósítása, és a PHP nélküli fa fejsora. Kitalált mintaprojekt (a tesztben írva): egy
//! fizetési interfész négy megvalósítással (egy csali, amelyre semmi sem hivatkozik) és egy konfig-vezérelt workflow.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const GATEWAY: &str = "<?php
namespace App\\Payments\\Contracts;
interface PaymentGateway
{
    public function charge(float $amount): bool;
    public function describe(): string;
}
";

const ABSTRACT: &str = "<?php
namespace App\\Payments;
use App\\Payments\\Contracts\\PaymentGateway;
abstract class AbstractGateway implements PaymentGateway
{
    public function charge(float $amount): bool { return $this->send($amount); }
    abstract protected function send(float $amount): bool;
}
";

const CARD: &str = "<?php
namespace App\\Payments;
class CardGateway extends AbstractGateway
{
    public function charge(float $amount): bool { return parent::charge($amount); }
    public function describe(): string { return 'card'; }
    protected function send(float $amount): bool { return true; }
}
";

const PAYPAL: &str = "<?php
namespace App\\Payments;
class PaypalGateway extends AbstractGateway
{
    protected function send(float $amount): bool { return $amount > 0; }
    public function describe(): string { return 'paypal'; }
}
";

const CRYPTO: &str = "<?php
namespace App\\Payments;
use App\\Payments\\Contracts\\PaymentGateway;
class CryptoGateway implements PaymentGateway
{
    public function charge(float $amount): bool { return false; }
    public function describe(): string { return 'crypto'; }
}
";

const MANAGER: &str = "<?php
namespace App\\Payments;
use App\\Payments\\Contracts\\PaymentGateway;
class PaymentManager
{
    public function driver(string $name): PaymentGateway
    {
        $class = config('payment.drivers.' . $name);
        return app($class);
    }
}
";

const PROVIDER: &str = "<?php
namespace App\\Providers;
use App\\Payments\\Contracts\\PaymentGateway;
use App\\Payments\\PaymentManager;
class PaymentServiceProvider
{
    public function register(): void
    {
        $this->app->bind(PaymentGateway::class, fn ($app) => $app->make(PaymentManager::class)->driver('card'));
    }
}
";

const CHECKOUT: &str = "<?php
namespace App\\Payments;
use App\\Payments\\Contracts\\PaymentGateway;
class Checkout
{
    public function __construct(private PaymentGateway $default) {}
    public function pay(float $amount): bool { return $this->default->charge($amount); }
    public function fresh(): CardGateway { return new CardGateway(); }
}
";

const PAYMENT_CONFIG: &str = "<?php
return [
    'default' => 'card',
    'drivers' => [
        'card' => \\App\\Payments\\CardGateway::class,
        'paypal' => \\App\\Payments\\PaypalGateway::class,
    ],
];
";

const WORKFLOW_CONFIG: &str = "<?php
return [
    'actions' => [
        'cancel' => 'App\\Services\\OrderService@cancel',
        'archive' => \\App\\Workflow\\ArchiveAction::class,
        'gone' => 'App\\Missing\\Nope@run',
    ],
];
";

const ORDER_SERVICE: &str = "<?php
namespace App\\Services;
class OrderService
{
    public function cancel($order): void { $order->status = 'cancelled'; }
}
";

const ARCHIVE: &str = "<?php
namespace App\\Workflow;
class ArchiveAction
{
    public function handle($order): void { $order->archived = true; }
}
";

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

const FORMAT_TS: &str = "export function money(value: number): string {
    return value.toFixed(2);
}
";

struct Project(PathBuf);

impl Project {
    fn shop() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-uses-class-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let files = [
            ("app/Payments/Contracts/PaymentGateway.php", GATEWAY),
            ("app/Payments/AbstractGateway.php", ABSTRACT),
            ("app/Payments/CardGateway.php", CARD),
            ("app/Payments/PaypalGateway.php", PAYPAL),
            ("app/Payments/CryptoGateway.php", CRYPTO),
            ("app/Payments/PaymentManager.php", MANAGER),
            ("app/Payments/Checkout.php", CHECKOUT),
            ("app/Providers/PaymentServiceProvider.php", PROVIDER),
            ("app/Services/OrderService.php", ORDER_SERVICE),
            ("app/Workflow/ArchiveAction.php", ARCHIVE),
            ("app/Workflow/Dispatcher.php", DISPATCHER),
            ("config/payment.php", PAYMENT_CONFIG),
            ("config/workflow.php", WORKFLOW_CONFIG),
            ("services/format.ts", FORMAT_TS),
        ];
        for (path, text) in files {
            let full = dir.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        Self(dir.canonicalize().unwrap())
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
fn an_interface_lists_implementers_binding_and_type_hints() {
    let out = Project::shop().run(&["--uses", "PaymentGateway"]);
    assert!(
        out.starts_with("uses PaymentGateway · def 1 · impl 4 · bind 1 · type 2\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "def   app/Payments/Contracts/PaymentGateway.php:3 interface PaymentGateway\n"
        ),
        "{out}"
    );
    // az absztrakt ős a saját megvalósított metódusával
    assert!(
        out.contains(
            "impl  app/Payments/AbstractGateway.php:4 AbstractGateway (abstract) · :6 charge\n"
        ),
        "{out}"
    );
    // a megvalósított interfész-metódusok sora és a konfig-kulcs, amely alá be van kötve
    assert!(
        out.contains(
            "impl  app/Payments/CardGateway.php:3 CardGateway extends AbstractGateway · :5 charge · :6 describe · cfg payment.drivers.card\n"
        ),
        "{out}"
    );
    // a `send` nem az interfész metódusa: nem szerepel
    assert!(
        out.contains(
            "impl  app/Payments/PaypalGateway.php:3 PaypalGateway extends AbstractGateway · :6 describe · cfg payment.drivers.paypal\n"
        ),
        "{out}"
    );
    // a csali: semmi sem hivatkozik rá, a metódusai nem szerepelnek
    assert!(
        out.contains("impl  app/Payments/CryptoGateway.php:4 CryptoGateway · never referenced\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "bind  app/Providers/PaymentServiceProvider.php:9 $this->app->bind(PaymentGateway::class"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "type  app/Payments/Checkout.php:6 Checkout::__construct(PaymentGateway $default)\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "type  app/Payments/PaymentManager.php:6 PaymentManager::driver(): PaymentGateway\n"
        ),
        "{out}"
    );
}

/// A konténer címkézése (`tag([...], 'név')`, több sorban is; `tagged(X::class)`) bekötés (`bind`), nem `static`.
#[test]
fn container_tagging_is_a_binding_with_the_tag_name() {
    let project = Project::shop();
    fs::write(
        project.0.join("app/Providers/TagServiceProvider.php"),
        "<?php
namespace App\\Providers;
use App\\Payments\\CardGateway;
use App\\Payments\\Contracts\\PaymentGateway;
use App\\Payments\\PaypalGateway;
class TagServiceProvider
{
    public function register(): void
    {
        $this->app->tag([CardGateway::class], 'gateways');
        $this->app->tag([
            PaypalGateway::class,
        ], PaymentGateway::class);
        $all = $this->app->tagged(PaymentGateway::class);
        $kind = PaymentGateway::class;
    }
}
",
    )
    .unwrap();
    let file = "app/Providers/TagServiceProvider.php";
    let interface = project.run(&["--uses", "PaymentGateway"]);
    assert!(interface.contains(" · bind 3 · "), "{interface}");
    // a címke maga az interfész: a több soros hívás záró sorában, a `tag <címke>` jelöléssel
    assert!(
        interface.contains(&format!(
            "bind  {file}:13 tag PaymentGateway::class · ], PaymentGateway::class);\n"
        )),
        "{interface}"
    );
    assert!(
        interface.contains(&format!(
            "bind  {file}:14 $all = $this->app->tagged(PaymentGateway::class);\n"
        )),
        "{interface}"
    );
    // a címkézésen kívüli `::class` marad `static`
    assert!(
        interface.contains(&format!("{file}:15 $kind = PaymentGateway::class;\n")),
        "{interface}"
    );
    assert!(
        !interface.contains(&format!("bind  {file}:15")),
        "{interface}"
    );
    // a több soros lista eleme: a sorból nem látszik a címke, ezért elé kerül
    let listed = project.run(&["--uses", "PaypalGateway"]);
    assert!(
        listed.contains(&format!(
            "bind  {file}:12 tag PaymentGateway::class · PaypalGateway::class,\n"
        )),
        "{listed}"
    );
    // egysoros hívás: a forrássor maga mutatja a címkét
    let inline = project.run(&["--uses", "CardGateway"]);
    assert!(
        inline.contains(&format!(
            "bind  {file}:10 $this->app->tag([CardGateway::class], 'gateways');\n"
        )),
        "{inline}"
    );
}

#[test]
fn a_concrete_class_lists_config_value_instantiation_and_the_full_name_works() {
    let project = Project::shop();
    let out = project.run(&["--uses", "CardGateway"]);
    assert!(
        out.contains(
            "def   app/Payments/CardGateway.php:3 class CardGateway extends AbstractGateway\n"
        ),
        "{out}"
    );
    // a konfig `::class` értéke a kulcs-úttal (ugyanaz a sor nem jelenik meg `static`-ként is)
    assert!(
        out.contains("cfg   config/payment.php:5 payment.drivers.card\n"),
        "{out}"
    );
    assert!(!out.contains("static"), "{out}");
    assert!(
        out.contains("new   app/Payments/Checkout.php:8 public function fresh(): CardGateway"),
        "{out}"
    );
    assert!(
        out.contains("type  app/Payments/Checkout.php:8 Checkout::fresh(): CardGateway\n"),
        "{out}"
    );
    assert!(!out.contains("never referenced"), "{out}");
    // teljes névvel ugyanaz az osztály
    let full = project.run(&["--uses", "App\\Payments\\CardGateway"]);
    assert!(
        full.contains("def   app/Payments/CardGateway.php:3 class CardGateway"),
        "{full}"
    );
    // a csali a saját `def` sorában is jelölt
    let decoy = project.run(&["--uses", "CryptoGateway"]);
    assert!(
        decoy.contains(
            "def   app/Payments/CryptoGateway.php:4 class CryptoGateway implements PaymentGateway · never referenced\n"
        ),
        "{decoy}"
    );
}

#[test]
fn a_name_that_is_not_a_class_keeps_the_name_mode() {
    let out = Project::shop().run(&["--uses", "Nothing"]);
    assert!(
        out.starts_with("Nothing: no touchpoint found (searched "),
        "{out}"
    );
}

#[test]
fn a_config_key_lists_children_with_what_runs_and_its_readers() {
    let project = Project::shop();
    let out = project.run(&["--uses", "workflow.actions"]);
    assert!(
        out.starts_with("uses workflow.actions · def 1 · cfg 3 · read 1 · call 1\n"),
        "{out}"
    );
    assert!(
        out.contains("def   config/workflow.php:3 actions\n"),
        "{out}"
    );
    // `'Osztály@metódus'` → a metódus helye; `X::class` → a `handle`
    assert!(
        out.contains(
            "cfg   config/workflow.php:4 cancel → OrderService::cancel app/Services/OrderService.php:5\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "cfg   config/workflow.php:5 archive → ArchiveAction::handle app/Workflow/ArchiveAction.php:5\n"
        ),
        "{out}"
    );
    // a projektben nem létező osztály: az érték, bizonytalanul
    assert!(
        out.contains("cfg   config/workflow.php:6 gone → App/Missing/Nope@run ?\n"),
        "{out}"
    );
    // az olvasó a kulcs alatt olvas (`'kulcs.' . $x`): biztos; a dinamikus hívás, ahol az érték lefut: `?`
    assert!(
        out.contains(
            "read  app/Workflow/Dispatcher.php:7 $spec = config('workflow.actions.' . $action);\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "call  app/Workflow/Dispatcher.php:9 return app($class)->{$method}($order); ?\n"
        ),
        "{out}"
    );

    // osztály-értékek metódus nélkül: maga az osztály
    let drivers = project.run(&["--uses", "payment.drivers"]);
    assert!(
        drivers.contains(
            "cfg   config/payment.php:5 card → CardGateway app/Payments/CardGateway.php:3\n"
        ),
        "{drivers}"
    );
    assert!(
        drivers.contains(
            "read  app/Payments/PaymentManager.php:8 $class = config('payment.drivers.' . $name);\n"
        ),
        "{drivers}"
    );
}

#[test]
fn a_leaf_key_shows_its_value_and_a_prefix_read_is_uncertain() {
    let project = Project::shop();
    let leaf = project.run(&["--uses", "payment.default"]);
    assert!(
        leaf.contains("def   config/payment.php:3 default = 'card'\n"),
        "{leaf}"
    );
    let child = project.run(&["--uses", "workflow.actions.cancel"]);
    assert!(
        child.contains(
            "def   config/workflow.php:4 cancel → OrderService::cancel app/Services/OrderService.php:5\n"
        ),
        "{child}"
    );
    // `config('workflow.actions.' . $action)`: lehet, hogy ezt a gyereket olvassa
    assert!(
        child.contains(
            "read  app/Workflow/Dispatcher.php:7 $spec = config('workflow.actions.' . $action); ?\n"
        ),
        "{child}"
    );
}

#[test]
fn an_unknown_config_key_lists_the_existing_keys() {
    let project = Project::shop();
    let out = project.run(&["--uses", "payment.nope"]);
    assert_eq!(
        out,
        "payment.nope: no such key in config/payment.php · keys under payment: default, drivers\n"
    );
    let deep = project.run(&["--uses", "payment.drivers.crypto"]);
    assert_eq!(
        deep,
        "payment.drivers.crypto: no such key in config/payment.php · keys under payment.drivers: card, paypal\n"
    );
}

#[test]
fn unused_reports_the_implementation_nothing_references() {
    let project = Project::shop();
    let out = project.run(&["app/Payments", "--format", "unused"]);
    assert!(
        out.contains(
            "CryptoGateway  app/Payments/CryptoGateway.php:4  (never instantiated: no new / ::class / config / type-hint reference; parents: PaymentGateway)\n"
        ),
        "{out}"
    );
    // a konfigból bekötött megvalósítások nem
    assert!(!out.contains("CardGateway  app/Payments"), "{out}");
    assert!(!out.contains("PaypalGateway  app/Payments"), "{out}");
}

#[test]
fn unused_on_a_tree_without_php_says_it_checks_php_only() {
    let out = Project::shop().run(&["services", "--format", "unused"]);
    assert_eq!(
        out,
        "unused in services: no PHP source here — unused checks PHP only (other-language source files not checked: 1)\n"
    );
}
