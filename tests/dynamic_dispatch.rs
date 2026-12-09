//! Dinamikus hívás követése találgatott élekkel: a konfig-vezérelt `app($class)->{$method}()` a metódus által
//! olvasott konfig-kulcs `'Osztály@metódus'` / `X::class` értékeire, a `$this->{'on' . ucfirst($e)}()` a saját
//! `on…` metódusokra fut ki. A mögöttük lévő hatások `?`-esek, a lábléc „követve” írja a helyet; ami csak a másik
//! dinamikus híváson át érhető el, az nem keveredik be. Kitalált mintaprojekt (a tesztben írva).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A dinamikus hívás a 14. sorban (`run`), a név-előtagos a 19.-ben (`notify`), a követhetetlen a 29.-ben (`plain`).
const DISPATCHER: &str = "<?php

namespace App\\Workflow;

use App\\Models\\Order;
use Illuminate\\Support\\Facades\\Log;

class Dispatcher
{
    public function run(string $action, Order $order)
    {
        $spec = config('workflow.actions.' . $action);
        [$class, $method] = explode('@', $spec) + [1 => 'handle'];
        return app($class)->{$method}($order);
    }

    public function notify(string $event, Order $order)
    {
        return $this->{'on' . ucfirst($event)}($order);
    }

    protected function onCancelled(Order $order): void
    {
        Log::info('workflow cancelled');
    }

    public function plain(string $class)
    {
        return app($class)->handle();
    }
}
";

const CONFIG: &str = "<?php

return [
    'actions' => [
        'cancel' => 'App\\Services\\OrderService@cancel',
        'archive' => \\App\\Workflow\\ArchiveAction::class,
    ],
    'reports' => [
        'daily' => \\App\\Workflow\\DailyReport::class,
    ],
];
";

const ORDER_SERVICE: &str = "<?php

namespace App\\Services;

use App\\Models\\Order;
use Illuminate\\Support\\Facades\\Cache;

class OrderService
{
    public function cancel(Order $order): void
    {
        Cache::forget('orders.latest');
    }

    public function refund(Order $order): void
    {
        Cache::put('orders.refunded', 1);
    }
}
";

const ARCHIVE_ACTION: &str = "<?php

namespace App\\Workflow;

use App\\Models\\Order;

class ArchiveAction
{
    public function handle(Order $order): void
    {
        $order->status = 'archived';
        $order->save();
    }
}
";

const DAILY_REPORT: &str = "<?php

namespace App\\Workflow;

use Illuminate\\Support\\Facades\\Http;

class DailyReport
{
    public function handle(): void
    {
        Http::post('https://example.test/report');
    }
}
";

const ORDER: &str = "<?php

namespace App\\Models;

use Illuminate\\Database\\Eloquent\\Model;

class Order extends Model
{
}
";

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-dyndispatch-{id}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let files = [
            ("app/Workflow/Dispatcher.php", DISPATCHER),
            ("config/workflow.php", CONFIG),
            ("app/Services/OrderService.php", ORDER_SERVICE),
            ("app/Workflow/ArchiveAction.php", ARCHIVE_ACTION),
            ("app/Workflow/DailyReport.php", DAILY_REPORT),
            ("app/Models/Order.php", ORDER),
        ];
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    /// A kimenet `/`-es utakkal (Windowson a gráf útjai `\`-esek).
    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .current_dir(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_UPDATE_CHECK", "0")
            .env("CALLGRAPH_STATS", "0")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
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
fn effects_follow_the_config_map_of_a_dynamic_call_as_uncertain() {
    let project = Project::new();
    let out = project.run(&["trace", "Dispatcher::run", "--effects"]);
    // a `cancel` → `OrderService::cancel`, az `archive` → `ArchiveAction::handle` mögötti hatások, `?`-lel
    let cache = out
        .lines()
        .find(|line| line.starts_with("cache"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(cache.contains("Cache::forget"), "{out}");
    assert!(cache.contains("OrderService.php:12 ?"), "{out}");
    let write = out
        .lines()
        .find(|line| line.starts_with("db write"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(write.contains("Order::save"), "{out}");
    assert!(write.contains("ArchiveAction.php:12 ?"), "{out}");
    // a lábléc megnevezi a dinamikus hívás helyét, és hogy követve van
    assert!(
        out.contains("? 1 dynamic call followed by config / name (app/Workflow/Dispatcher.php:14)"),
        "{out}"
    );
    assert!(!out.contains("dynamic call not followed"), "{out}");
    // csak az olvasott kulcs (`workflow.actions`) értékei: a nem megnevezett metódus, a másik kulcs osztálya és
    // a `notify`-on át elérhető `onCancelled` nem keveredik be
    assert!(!out.contains("Cache::put"), "{out}");
    assert!(!out.contains("Http::post"), "{out}");
    assert!(!out.contains("Log::info"), "{out}");
}

#[test]
fn effects_follow_a_method_name_prefix_to_the_own_methods() {
    let project = Project::new();
    let out = project.run(&["trace", "Dispatcher::notify", "--effects"]);
    let log = out
        .lines()
        .find(|line| line.starts_with("log"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(log.contains("Log::info"), "{out}");
    assert!(log.contains("Dispatcher.php:24 ?"), "{out}");
    assert!(
        out.contains("? 1 dynamic call followed by config / name (app/Workflow/Dispatcher.php:19)"),
        "{out}"
    );
    assert!(!out.contains("Cache::forget"), "{out}");
}

#[test]
fn a_dynamic_call_without_a_config_map_or_prefix_stays_not_followed() {
    let project = Project::new();
    let out = project.run(&["trace", "Dispatcher::plain", "--effects"]);
    assert!(
        out.contains("? 1 dynamic call not followed (app/Workflow/Dispatcher.php:29)"),
        "{out}"
    );
    assert!(!out.contains("followed by config"), "{out}");
    assert!(!out.contains("Cache::forget"), "{out}");
}

#[test]
fn the_path_to_a_configured_action_goes_through_the_dynamic_call() {
    let project = Project::new();
    let out = project.run(&["trace", "Dispatcher::run", "--to", "OrderService::cancel"]);
    assert!(
        out.contains("path Dispatcher::run → OrderService::cancel"),
        "{out}"
    );
    assert!(out.contains("? = name-only guess"), "{out}");
    assert!(out.contains(":14"), "{out}");
}
