//! A gráf-csomag 1. fázis (G) javításai: a kimeneti korlátok, a típus-lekérés névvel, a mappa-elrendezés nézet és a
//! `search` / `locate` javított viselkedése — kitalált mintaprojekttel, a kész binárison.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

impl Project {
    fn files(files: &[(&str, &str)]) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "callgraph-pkg1-{}-{nanos}-{}",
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

    /// `callgraph <args> --project <dir>`; a kimenet `/`-rel írt utakkal (Windowson is).
    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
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
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        text.replace('\\', "/")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn strings_skip_test_files_with_a_count_line_unless_asked() {
    let project = Project::files(&[
        (
            "src/lib.rs",
            "pub fn a() -> &'static str {\n    \"policy check\"\n}\n",
        ),
        (
            "tests/t.rs",
            "#[test]\nfn t() {\n    let _ = \"policy fixture\";\n}\n",
        ),
    ]);
    let out = project.run(&["show", "--strings", "policy"]);
    assert!(out.contains("src/lib.rs"), "{out}");
    assert!(!out.contains("tests/t.rs"), "{out}");
    assert!(
        out.contains("(tests: 1 hit in 1 file — add --tests)"),
        "{out}"
    );
    let out = project.run(&["show", "--strings", "policy", "--tests"]);
    assert!(out.contains("tests/t.rs"), "{out}");
    assert!(!out.contains("(tests:"), "{out}");
    // csak teszt-találat: azok maradnak
    let out = project.run(&["show", "--strings", "fixture"]);
    assert!(out.contains("tests/t.rs"), "{out}");
}

#[test]
fn a_type_is_fetched_by_name() {
    let project = Project::files(&[
        (
            "src/a.rs",
            "pub struct Header {\n    pub version: u32,\n}\n\npub enum Kind {\n    One,\n    Two,\n}\n\npub type Pair =\n    (u8, u8);\n\npub trait Shape {\n    fn area(&self) -> u32;\n}\n\nimpl Header {\n    pub fn bump(&self) -> u32 {\n        1\n    }\n}\n",
        ),
        (
            "app/Order.php",
            "<?php\nclass Order {\n    public function total() {}\n}\n\ninterface Payable {\n    public function pay();\n}\n",
        ),
        (
            "web/types.ts",
            "export interface Ticket {\n  id: number;\n}\n",
        ),
    ]);
    let body = |target: &str| project.run(&[target, "--body"]);
    let out = body("src/a.rs::Header");
    assert!(out.contains("pub struct Header {"), "{out}");
    assert!(out.contains("pub version: u32"), "{out}");
    let out = body("src/a.rs::Kind");
    assert!(
        out.contains("pub enum Kind {") && out.contains("Two,"),
        "{out}"
    );
    let out = body("src/a.rs::Shape");
    assert!(out.contains("pub trait Shape {"), "{out}");
    let out = body("src/a.rs::Pair");
    assert!(
        out.contains("pub type Pair =") && out.contains("(u8, u8);"),
        "{out}"
    );
    let out = body("app/Order.php::Order");
    assert!(out.contains("class Order {"), "{out}");
    let out = body("app/Order.php::Payable");
    assert!(out.contains("interface Payable {"), "{out}");
    let out = body("web/types.ts::Ticket");
    assert!(out.contains("interface Ticket {"), "{out}");
    let out = body("src/a.rs::Nothing");
    assert!(out.contains("No such method"), "{out}");
}

#[test]
fn a_rust_struct_field_lists_its_reads_and_writes_even_next_to_php_files() {
    let project = Project::files(&[
        (
            "src/call.rs",
            "pub struct Call {\n    pub args: Vec<u8>,\n}\n",
        ),
        (
            "src/user.rs",
            "use crate::call::Call;\n\npub fn make() -> Call {\n    let mut c = Call { args: Vec::new() };\n    c.args = vec![1];\n    c\n}\n\npub fn size(c: &Call) -> usize {\n    c.args.len()\n}\n",
        ),
        ("fixtures/Foo.php", "<?php\nclass Foo {}\n"),
    ]);
    let out = project.run(&["show", "--uses", "Call.args"]);
    assert!(!out.contains("not found in the project"), "{out}");
    assert!(out.contains("src/call.rs:2"), "{out}");
    assert!(out.contains("src/user.rs:4"), "{out}");
    assert!(out.contains("src/user.rs:5"), "{out}");
    assert!(out.contains("src/user.rs:10"), "{out}");
}

#[test]
fn locate_names_a_gitignored_file_it_does_not_index() {
    let project = Project::files(&[
        (".gitignore", "/.measure/\n"),
        (".measure/KOVETELMENYEK.md", "# requirements\n"),
        ("src/a.rs", "pub fn a() {}\n"),
    ]);
    let out = project.run(&["locate", "KOVETELMENYEK"]);
    assert!(
        out.contains("ignored by .gitignore: .measure/KOVETELMENYEK.md"),
        "{out}"
    );
    // egy indexelt fájl nevére nincs ilyen sor
    let out = project.run(&["locate", "a"]);
    assert!(!out.contains("ignored by .gitignore"), "{out}");
}

#[test]
fn the_layout_view_lists_folders_to_a_depth_with_counts() {
    let project = Project::files(&[
        ("docs/a.rs", "pub fn a() {}\n"),
        ("docs/sub/b.rs", "pub fn b() {}\n"),
        ("docs/sub/deep/c.rs", "pub fn c() {}\n"),
        ("docs/sub/deep/d.rs", "pub fn d() {}\n"),
    ]);
    let out = project.run(&["show", "docs", "--format", "layout", "--depth", "1"]);
    // a saját és az összes szám külön: `1 files (+3 in sub/)`
    assert!(out.contains("docs/  1 file (+3 in sub/) — a.rs"), "{out}");
    assert!(
        out.contains("docs/sub/  1 file (+2 in deep/) — b.rs"),
        "{out}"
    );
    // a mélyebb fájlok nevei nem szerepelnek
    assert!(!out.contains("c.rs"), "{out}");
    // a mélység alapból 1: a mutatott mappa és egy szint alatta
    let default = project.run(&["show", "docs", "--format", "layout"]);
    assert_eq!(default, out);
    let out = project.run(&["show", "docs", "--format", "layout", "--depth", "2"]);
    assert!(out.contains("docs/sub/deep/  2 files — "), "{out}");
}

/// Egy kis Laravel-projekt: interfész, két megvalósítás, a `bind` a szolgáltatóban (12. sor), és a controller, amely az
/// interfészen át hív. Az `extra` további fájlokat ad a projekthez.
fn gateway_project(extra: &[(&str, &str)]) -> Project {
    let gateway = |name: &str| {
        format!(
            "<?php\nnamespace App\\Gateways;\n\nuse App\\Contracts\\PaymentGateway;\n\nclass {name} implements PaymentGateway\n{{\n    public function charge(int $amount): bool\n    {{\n        return $amount > 0;\n    }}\n}}\n"
        )
    };
    let stripe = gateway("StripeGateway");
    let paypal = gateway("PaypalGateway");
    let mut files: Vec<(&str, &str)> = vec![
        (
            "app/Contracts/PaymentGateway.php",
            "<?php\nnamespace App\\Contracts;\n\ninterface PaymentGateway\n{\n    public function charge(int $amount): bool;\n}\n",
        ),
        ("app/Gateways/StripeGateway.php", &stripe),
        ("app/Gateways/PaypalGateway.php", &paypal),
        (
            "app/Providers/AppServiceProvider.php",
            "<?php\nnamespace App\\Providers;\n\nuse App\\Contracts\\PaymentGateway;\nuse App\\Gateways\\StripeGateway;\nuse Illuminate\\Support\\ServiceProvider;\n\nclass AppServiceProvider extends ServiceProvider\n{\n    public function register(): void\n    {\n        $this->app->bind(PaymentGateway::class, StripeGateway::class);\n    }\n}\n",
        ),
        (
            "app/Http/Controllers/PayController.php",
            "<?php\nnamespace App\\Http\\Controllers;\n\nuse App\\Contracts\\PaymentGateway;\n\nclass PayController\n{\n    public function __construct(private PaymentGateway $gateway) {}\n\n    public function pay(int $amount): bool\n    {\n        return $this->gateway->charge($amount);\n    }\n}\n",
        ),
    ];
    files.extend_from_slice(extra);
    Project::files(&files)
}

#[test]
fn a_container_binding_narrows_the_interface_call_to_the_bound_implementation() {
    let project = gateway_project(&[]);
    // a bekötött megvalósítás hívója biztos, a bekötés helyével
    let out = project.run(&["callers", "app/Gateways/StripeGateway.php::charge"]);
    assert!(
        out.contains("PayController::pay()") && out.contains("L12 "),
        "{out}"
    );
    assert!(out.contains("binding AppServiceProvider L12"), "{out}");
    // a másik megvalósításnál a hívó csak találgatás: nincs bekötés-jelölés
    let out = project.run(&["callers", "app/Gateways/PaypalGateway.php::charge"]);
    assert!(
        out.contains("PayController::pay()") && out.contains("L12 "),
        "{out}"
    );
    assert!(!out.contains("binding"), "{out}");
    // az út a controllertől a bekötött megvalósításig: a szűkített ugrás jelölve
    let out = project.run(&[
        "trace",
        "PayController::pay",
        "--to",
        "StripeGateway::charge",
    ]);
    assert!(out.contains("via binding AppServiceProvider L12"), "{out}");
}

#[test]
fn an_unbound_or_dynamically_bound_interface_keeps_every_implementation_certain() {
    // nincs szolgáltató: minden megvalósítás `via`, bekötés-jelölés nélkül
    let project = Project::files(&[
        (
            "app/Contracts/PaymentGateway.php",
            "<?php\nnamespace App\\Contracts;\n\ninterface PaymentGateway\n{\n    public function charge(int $amount): bool;\n}\n",
        ),
        (
            "app/Gateways/StripeGateway.php",
            "<?php\nnamespace App\\Gateways;\n\nuse App\\Contracts\\PaymentGateway;\n\nclass StripeGateway implements PaymentGateway\n{\n    public function charge(int $amount): bool\n    {\n        return true;\n    }\n}\n",
        ),
        (
            "app/Http/Controllers/PayController.php",
            "<?php\nnamespace App\\Http\\Controllers;\n\nuse App\\Contracts\\PaymentGateway;\n\nclass PayController\n{\n    public function __construct(private PaymentGateway $gateway) {}\n\n    public function pay(int $amount): bool\n    {\n        return $this->gateway->charge($amount);\n    }\n}\n",
        ),
    ]);
    let out = project.run(&["callers", "app/Gateways/StripeGateway.php::charge"]);
    assert!(
        out.contains("PayController::pay()") && out.contains("L12 "),
        "{out}"
    );
    assert!(!out.contains("binding"), "{out}");
    // a closure-es (`->driver()`) bekötés dinamikus: nincs szűkítés (a hívó megmarad), de futásidejű választás, ezért
    // `?` és a bekötés helye (a teszt-javítókör 2. pontja)
    let project = gateway_project(&[(
        "app/Providers/DriverServiceProvider.php",
        "<?php\nnamespace App\\Providers;\n\nuse App\\Contracts\\PaymentGateway;\nuse App\\Gateways\\PaymentManager;\nuse Illuminate\\Support\\ServiceProvider;\n\nclass DriverServiceProvider extends ServiceProvider\n{\n    public function register(): void\n    {\n        $this->app->bind(PaymentGateway::class, fn ($app) => $app->make(PaymentManager::class)->driver('card'));\n    }\n}\n",
    )]);
    let out = project.run(&["callers", "app/Gateways/PaypalGateway.php::charge"]);
    assert!(
        out.contains("PayController::pay()") && out.contains("L12 "),
        "{out}"
    );
    assert!(
        out.contains("binding: closure DriverServiceProvider L12 (chosen at runtime)"),
        "{out}"
    );
}

#[test]
fn the_di_and_providers_views_print_the_abstract_and_the_concrete_of_a_binding() {
    let project = Project::files(&[
        (
            "composer.json",
            r#"{"require": {"php": "^8.2", "laravel/framework": "^11.0"}}"#,
        ),
        (
            "app/Providers/AppServiceProvider.php",
            "<?php\nnamespace App\\Providers;\n\nuse App\\Contracts\\PaymentGateway;\nuse App\\Contracts\\Refunder;\nuse App\\Gateways\\StripeGateway;\nuse App\\Gateways\\PaypalGateway;\nuse Illuminate\\Support\\ServiceProvider;\n\nclass AppServiceProvider extends ServiceProvider\n{\n    public function register(): void\n    {\n        $this->app->bind(PaymentGateway::class, StripeGateway::class);\n        $this->app->bind(Refunder::class, static function () {\n            return rand() ? app(StripeGateway::class) : app(PaypalGateway::class);\n        });\n    }\n}\n",
        ),
    ]);
    for view in ["di", "providers"] {
        let out = project.run(&["show", "app/Providers", "--format", view]);
        assert!(
            out.contains("bind PaymentGateway → StripeGateway  @  App/Providers/AppServiceProvider::register  L14"),
            "{view}: {out}"
        );
        assert!(
            out.contains("bind Refunder → closure (PaypalGateway | StripeGateway)"),
            "{view}: {out}"
        );
    }
}

#[test]
fn a_runtime_bound_interface_makes_both_implementations_uncertain_even_with_the_same_short_name() {
    // `Contracts\Cache` és `Cache` rövid neve azonos; a closure `NoCache`-t vagy `Cache`-t ad: mindkét megvalósítás
    // hívója `?` a bekötés jegyzetével és a jelöltek nevével
    let project = Project::files(&[
        (
            "composer.json",
            r#"{"require": {"php": "^8.2", "laravel/framework": "^11.0"}}"#,
        ),
        (
            "app/Contracts/Cache.php",
            "<?php\nnamespace App\\Contracts;\n\ninterface Cache\n{\n    public function remember(string $key): string;\n}\n",
        ),
        (
            "app/Cache.php",
            "<?php\nnamespace App;\n\nuse App\\Contracts\\Cache as CacheContract;\n\nclass Cache implements CacheContract\n{\n    public function remember(string $key): string\n    {\n        return $key;\n    }\n}\n",
        ),
        (
            "app/NoCache.php",
            "<?php\nnamespace App;\n\nuse App\\Contracts\\Cache as CacheContract;\n\nclass NoCache implements CacheContract\n{\n    public function remember(string $key): string\n    {\n        return $key;\n    }\n}\n",
        ),
        (
            "app/Providers/CacheProvider.php",
            "<?php\nnamespace App\\Providers;\n\nuse App\\Cache;\nuse App\\Contracts\\Cache as CacheContract;\nuse App\\NoCache;\nuse Illuminate\\Support\\ServiceProvider;\n\nclass CacheProvider extends ServiceProvider\n{\n    public function register(): void\n    {\n        $this->app->bind(CacheContract::class, static function () {\n            return app()->runningUnitTests() ? app(NoCache::class) : app(Cache::class);\n        });\n    }\n}\n",
        ),
        (
            "app/Service.php",
            "<?php\nnamespace App;\n\nuse App\\Contracts\\Cache;\n\nclass Service\n{\n    public function __construct(private Cache $cache) {}\n\n    public function go(): string\n    {\n        return $this->cache->remember('a');\n    }\n}\n",
        ),
    ]);
    for file in ["app/Cache.php", "app/NoCache.php"] {
        let out = project.run(&["callers", &format!("{file}::remember")]);
        assert!(out.contains("(no certain caller)"), "{file}: {out}");
        assert!(out.contains("Service::go()"), "{file}: {out}");
        assert!(
            out.contains("binding: closure CacheProvider L13 (chosen at runtime: Cache | NoCache)")
                || out.contains(
                    "binding: closure CacheProvider L13 (chosen at runtime: NoCache | Cache)"
                ),
            "{file}: {out}"
        );
    }
}

#[test]
fn the_unbound_implementation_is_not_reported_dead_only_because_of_the_binding() {
    let project = gateway_project(&[]);
    // a `PaypalGateway::charge` hívója a controller (`?`-es él): nem halott
    let out = project.run(&["show", "app", "--format", "unused", "--full"]);
    assert!(
        !out.contains("PaypalGateway::charge  app/Gateways/PaypalGateway.php:"),
        "{out}"
    );
}

/// Egy kis Laravel-projekt: controller → szolgáltatás → modell-mentés + esemény, az esemény figyelője az `app/Listeners`-ben.
fn order_project() -> Project {
    Project::files(&[
        (
            "composer.json",
            r#"{"require": {"php": "^8.2", "laravel/framework": "^11.0"}}"#,
        ),
        (
            "app/Http/Controllers/OrderController.php",
            r#"<?php
namespace App\Http\Controllers;

use App\Models\Order;
use App\Services\OrderService;

class OrderController
{
    public function __construct(private OrderService $orders) {}

    public function store(Order $order): void
    {
        $this->orders->place($order);
    }
}
"#,
        ),
        (
            "app/Services/OrderService.php",
            r#"<?php
namespace App\Services;

use App\Events\OrderPlaced;
use App\Models\Order;

class OrderService
{
    public function place(Order $order): void
    {
        $order->save();
        event(new OrderPlaced($order));
    }
}
"#,
        ),
        (
            "app/Models/Order.php",
            "<?php\nnamespace App\\Models;\n\nclass Order\n{\n    public function save(): bool\n    {\n        return true;\n    }\n}\n",
        ),
        (
            "app/Events/OrderPlaced.php",
            "<?php\nnamespace App\\Events;\n\nuse App\\Models\\Order;\n\nclass OrderPlaced\n{\n    public function __construct(public Order $order) {}\n}\n",
        ),
        (
            "app/Listeners/SendMail.php",
            "<?php\nnamespace App\\Listeners;\n\nuse App\\Events\\OrderPlaced;\n\nclass SendMail\n{\n    public function handle(OrderPlaced $event): void\n    {\n        $event->order;\n    }\n}\n",
        ),
    ])
}

#[test]
fn several_to_targets_give_one_tree_through_the_service_and_the_event() {
    let project = order_project();
    let out = project.run(&[
        "trace",
        "OrderController::store",
        "--to",
        "Order::save",
        "--to",
        "SendMail::handle",
    ]);
    assert!(out.starts_with("connect 3 symbols · "), "{out}");
    assert_eq!(out.matches("connect ").count(), 1, "{out}");
    for needle in [
        "OrderController::store",
        "OrderService::place",
        "Order::save",
        "SendMail::handle",
        "event OrderPlaced →",
    ] {
        assert!(out.contains(needle), "{needle}\n{out}");
    }
    assert!(!out.contains("missing"), "{out}");
    // a kért szimbólumok `*`-gal jelöltek, a köztes `OrderService::place` nem
    let marked: Vec<&str> = out.lines().filter(|l| l.ends_with(" *")).collect();
    assert_eq!(marked.len(), 3, "{out}");
    // az ismeretlen cél egy sor, a többi összekötve marad
    let out = project.run(&[
        "trace",
        "OrderController::store",
        "--to",
        "Order::save",
        "--to",
        "Nope::nothing",
    ]);
    assert!(out.starts_with("connect 2 symbols · "), "{out}");
    assert!(
        out.contains("? unknown target 'Nope::nothing' (skipped)"),
        "{out}"
    );
}

#[test]
fn a_single_to_target_keeps_the_directed_path_format() {
    let project = order_project();
    let out = project.run(&["trace", "OrderController::store", "--to", "Order::save"]);
    assert!(
        out.starts_with(
            "path OrderController::store → Order::save  (2 hops)\n1. OrderController::store"
        ),
        "{out}"
    );
    assert!(out.contains("\n3. Order::save "), "{out}");
    assert!(!out.contains("connect "), "{out}");
}

#[test]
fn an_inherited_typed_property_and_a_container_made_local_are_not_name_only_callers() {
    // `$this->handler` a szülő promotált konstruktor-property-je (`Handler`), a `$kernel` az `$app->make(Kernel::class)`
    let project = Project::files(&[
        (
            "app/Jobs/Job.php",
            "<?php\nnamespace App\\Jobs;\n\nclass Job\n{\n    public function handle(): void\n    {\n    }\n}\n",
        ),
        (
            "app/Handlers/Handler.php",
            "<?php\nnamespace App\\Handlers;\n\nclass Handler\n{\n    public function handle(): void\n    {\n    }\n}\n",
        ),
        (
            "app/Scanners/Scanner.php",
            "<?php\nnamespace App\\Scanners;\n\nuse App\\Handlers\\Handler;\n\nclass Scanner\n{\n    public function __construct(protected readonly Handler $handler)\n    {\n    }\n}\n",
        ),
        (
            "app/Scanners/WatchScanner.php",
            "<?php\nnamespace App\\Scanners;\n\nclass WatchScanner extends Scanner\n{\n    public function scan(): void\n    {\n        $this->handler->handle();\n    }\n}\n",
        ),
        (
            "public/index.php",
            "<?php\nuse Illuminate\\Contracts\\Http\\Kernel;\n\n$app = require __DIR__.'/../bootstrap/app.php';\n\n$kernel = $app->make(Kernel::class);\n$response = $kernel->handle(1);\n",
        ),
    ]);
    let out = project.run(&["callers", "app/Jobs/Job.php::handle"]);
    assert!(!out.contains("WatchScanner"), "{out}");
    assert!(!out.contains("index.php"), "{out}");
}

#[test]
fn config_and_env_keys_work_without_a_config_file_and_locate_names_the_closest_non_code_file() {
    let project = Project::files(&[
        (
            "app/Boot.php",
            "<?php\nnamespace App;\n\nclass Boot\n{\n    public function key(): string\n    {\n        return env('APP_KEY');\n    }\n}\n",
        ),
        ("phpunit.xml.dist", "<phpunit/>\n"),
    ]);
    for key in ["config.app.name", "config:app.name"] {
        let out = project.run(&["show", ".", "--uses", key]);
        assert!(
            out.contains("no hits for config key app.name (searched config('app.name'), Config::get, config()->get)"),
            "{key}: {out}"
        );
    }
    let out = project.run(&["show", ".", "--uses", "env.APP_KEY"]);
    assert!(
        out.contains("app/Boot.php:8 │ return env('APP_KEY');"),
        "{out}"
    );
    let out = project.run(&["locate", "phpunit.xml"]);
    assert!(
        out.contains("not indexed (non-code file): ./phpunit.xml.dist (closest name)"),
        "{out}"
    );
}

/// A `.env` értékei titkok: sem a `uses env.X`, sem a `--lines` / `--strings`, sem a `modify` kimenetébe nem kerülnek.
#[test]
fn env_file_values_are_never_printed() {
    let project = Project::files(&[
        (
            "app/Boot.php",
            "<?php\nnamespace App;\n\nclass Boot\n{\n    public function key(): string\n    {\n        return env('APP_KEY');\n    }\n}\n",
        ),
        (".env", "APP_KEY=base64:SECRETVALUE\nEMPTY=\n"),
        (".env.example", "APP_KEY=SECRETVALUE\n"),
    ]);
    for args in [
        &["show", ".", "--uses", "env.APP_KEY"][..],
        &["show", ".", "--uses", "env.APP_KEY", "--format", "json"][..],
        &["uses", "env.APP_KEY"][..],
    ] {
        let out = project.run(args);
        assert!(!out.contains("SECRETVALUE"), "{args:?}: {out}");
        assert!(out.contains(".env:1 APP_KEY (set)"), "{args:?}: {out}");
        assert!(
            out.contains(".env.example:1 APP_KEY (set)"),
            "{args:?}: {out}"
        );
    }
    let out = project.run(&["show", ".", "--uses", "env.EMPTY"]);
    assert!(out.contains(".env:2 EMPTY (empty)"), "{out}");

    let out = project.run(&["show", ".env", "--lines", "1-20"]);
    assert!(
        out.contains("APP_KEY=•••") && !out.contains("SECRETVALUE"),
        "{out}"
    );
    // a keresés a maszkolt szövegben keres: az értékre nincs találat (nem jósda)
    let out = project.run(&["show", ".env", "--strings", "SECRETVALUE"]);
    assert!(out.contains("no matches"), "{out}");
    let out = project.run(&["show", ".env", "--grep", "APP_KEY"]);
    assert!(
        out.contains("APP_KEY=•••") && !out.contains("SECRETVALUE"),
        "{out}"
    );

    for edits in ["@@ 2 = EMPTY=x", "@@ 1 s/absent/x/"] {
        let out = project.run(&["modify", ".env", edits, "--diff"]);
        assert!(!out.contains("SECRETVALUE"), "{edits}: {out}");
    }
    let out = project.run(&["modify", ".env", "@@ 1 s/base64:/b64:/", "--diff"]);
    assert!(
        out.contains("APP_KEY=•••") && !out.contains("SECRETVALUE"),
        "{out}"
    );
}
#[test]
fn a_project_facade_resolves_through_its_accessor_and_the_container_binding() {
    let project = Project::files(&[
        (
            "composer.json",
            r#"{"require": {"php": "^8.2", "laravel/framework": "^11.0"}}"#,
        ),
        (
            "app/Contracts/LicenseContract.php",
            "<?php\nnamespace App\\Contracts;\n\ninterface LicenseContract\n{\n    public function isPlus(): bool;\n}\n",
        ),
        (
            "app/Services/LicenseService.php",
            "<?php\nnamespace App\\Services;\n\nuse App\\Contracts\\LicenseContract;\n\nclass LicenseService implements LicenseContract\n{\n    public function isPlus(): bool\n    {\n        return true;\n    }\n}\n",
        ),
        (
            "app/Services/BillingService.php",
            "<?php\nnamespace App\\Services;\n\nclass BillingService\n{\n    public function charge(): void\n    {\n    }\n}\n",
        ),
        (
            "app/Facades/License.php",
            "<?php\nnamespace App\\Facades;\n\nuse Illuminate\\Support\\Facades\\Facade;\n\nclass License extends Facade\n{\n    protected static function getFacadeAccessor(): string\n    {\n        return 'License';\n    }\n}\n",
        ),
        (
            "app/Facades/Billing.php",
            "<?php\nnamespace App\\Facades;\n\nuse App\\Services\\BillingService;\nuse Illuminate\\Support\\Facades\\Facade;\n\nclass Billing extends Facade\n{\n    protected static function getFacadeAccessor(): string\n    {\n        return BillingService::class;\n    }\n}\n",
        ),
        (
            "app/Providers/LicenseServiceProvider.php",
            "<?php\nnamespace App\\Providers;\n\nuse App\\Contracts\\LicenseContract;\nuse App\\Services\\LicenseService;\nuse Illuminate\\Support\\ServiceProvider;\n\nclass LicenseServiceProvider extends ServiceProvider\n{\n    public function register(): void\n    {\n        $this->app->bind(LicenseContract::class, LicenseService::class);\n        app()->scoped('License', static fn (): LicenseContract => app(LicenseContract::class));\n    }\n}\n",
        ),
        (
            "app/Console/Check.php",
            "<?php\nnamespace App\\Console;\n\nuse App\\Facades\\Billing;\nuse App\\Facades\\License;\n\nclass Check\n{\n    public function handle(): void\n    {\n        License::isPlus();\n        Billing::charge();\n    }\n}\n",
        ),
    ]);
    // a sztring-kulcsú akcesszor: az interfész és (a bekötésen át) a megvalósítás hívója, bizonytalanként
    for def in [
        "app/Contracts/LicenseContract.php::isPlus",
        "app/Services/LicenseService.php::isPlus",
    ] {
        let out = project.run(&["callers", def]);
        assert!(out.contains("Check::handle()"), "{def}\n{out}");
    }
    // az osztály-konstans akcesszor biztos hívót ad
    let out = project.run(&["callers", "app/Services/BillingService.php::charge"]);
    assert!(out.contains("Check::handle()"), "{out}");
    assert!(!out.contains("== uncertain"), "{out}");
}

#[test]
fn uses_skips_test_files_with_a_count_line_unless_asked() {
    let project = Project::files(&[
        (
            "src/api.js",
            "export function fetchThing() {\n  return 1\n}\n",
        ),
        (
            "src/page.js",
            "import { fetchThing } from './api'\n\nexport function show() {\n  return fetchThing()\n}\n",
        ),
        (
            "tests/page.test.js",
            "import { fetchThing } from '../src/api'\n\nit('works', () => {\n  fetchThing()\n})\n",
        ),
    ]);
    let out = project.run(&["show", "--uses", "fetchThing"]);
    assert!(out.contains("src/page.js"), "{out}");
    assert!(!out.contains("tests/page.test.js"), "{out}");
    assert!(
        out.contains("in 1 file — add --tests)") && out.contains("(tests: "),
        "{out}"
    );
    let out = project.run(&["show", "--uses", "fetchThing", "--tests"]);
    assert!(out.contains("tests/page.test.js"), "{out}");
    assert!(!out.contains("(tests:"), "{out}");
}
