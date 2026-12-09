//! N+1 a kimeneteken át: `show <fájl> --format flow` ciklus-sorai (a lekérdezést futtató ciklus; a projekt-metódust hívó vagy előtöltött ciklus egy rövid sor), a
//! `trace --effects` `×loop` jele (közvetlenül, segédmetóduson át, reláción át), és ami nem riaszt: az előre
//! betöltött reláció és a tiszta segéd. Kitalált Laravel-szerű mintaprojekt (a tesztben írva).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const CUSTOMER: &str = "<?php

namespace App\\Models;

use Illuminate\\Database\\Eloquent\\Model;

class Customer extends Model
{
    public function orders()
    {
        return $this->hasMany(Order::class);
    }
}
";

const ORDER: &str = "<?php

namespace App\\Models;

use Illuminate\\Database\\Eloquent\\Model;

class Order extends Model
{
    public function customer()
    {
        return $this->belongsTo(Customer::class);
    }
}
";

/// A sorok: `lifetime` ciklusa 13–15 (lekérdezés a 14.-ben), `withNames` 22–24 (lusta reláció a 23.-ban), `eager`
/// 31–33 (előre betöltve: nem riaszt).
const CUSTOMER_REPORT: &str = "<?php

namespace App\\Reporting;

use App\\Models\\Customer;
use App\\Models\\Order;

class CustomerReport
{
    public function lifetime(): array
    {
        $out = [];
        foreach (Customer::all() as $customer) {
            $out[$customer->id] = $customer->orders()->count();
        }
        return $out;
    }

    public function withNames(): array
    {
        $rows = [];
        foreach (Order::latest()->get() as $order) {
            $rows[] = $order->customer->name;
        }
        return $rows;
    }

    public function eager(): array
    {
        $rows = [];
        foreach (Customer::with('orders')->get() as $customer) {
            $rows[] = $customer->orders->count();
        }
        return $rows;
    }
}
";

/// A sorok: `totals` ciklusa 13–15 (a 14. sor segédje a 30. sorban kérdez le), `labels` 22–24 (tiszta segéd).
const REGION_REPORT: &str = "<?php

namespace App\\Reporting;

use App\\Models\\Customer;
use App\\Models\\Order;

class RegionReport
{
    public function totals(): array
    {
        $out = [];
        foreach (Customer::all() as $customer) {
            $out[$customer->id] = $this->spent($customer);
        }
        return $out;
    }

    public function labels(): array
    {
        $out = [];
        foreach (Customer::all() as $customer) {
            $out[] = $this->label($customer);
        }
        return $out;
    }

    private function spent(Customer $customer): float
    {
        return (float) Order::where('customer_id', $customer->id)->sum('total');
    }

    private function label(Customer $customer): string
    {
        return strtoupper($customer->name);
    }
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
            "callgraph-nplus1-{id}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let files = [
            ("app/Models/Customer.php", CUSTOMER),
            ("app/Models/Order.php", ORDER),
            ("app/Reporting/CustomerReport.php", CUSTOMER_REPORT),
            ("app/Reporting/RegionReport.php", REGION_REPORT),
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
fn flow_lists_the_loops_that_run_a_query_and_marks_the_eager_one() {
    let project = Project::new();
    let out = project.run(&[
        "show",
        "app/Reporting/CustomerReport.php",
        "--format",
        "flow",
    ]);
    assert!(
        out.contains(
            "loop L13-15 foreach Customer::all() → query? L14 $customer->orders()->count()"
        ),
        "{out}"
    );
    assert!(
        out.contains("loop L22-24 foreach Order::latest()->get() → query? L23 $order->customer"),
        "{out}"
    );
    // az előre betöltött ciklus (31–33) nem riaszt: egy rövid sor mondja, hogy előtöltött
    assert!(
        out.contains(
            "loop L31-33 foreach Customer::with('orders')->get() → eager with('orders'), no N+1\n"
        ),
        "{out}"
    );
    assert_eq!(out.matches("loop L").count(), 3, "{out}");
    assert!(!out.contains("L32"), "{out}");
}

#[test]
fn flow_follows_a_helper_in_the_same_file_and_names_the_pure_one() {
    let project = Project::new();
    let out = project.run(&["show", "app/Reporting/RegionReport.php", "--format", "flow"]);
    assert!(
        out.contains(
            "loop L13-15 foreach Customer::all() → query? L30 Order::where() via L14 $this->spent()"
        ),
        "{out}"
    );
    // a tiszta segédet hívó ciklus (22–24) egy rövid sor: nincs lekérdezés, a hívott segéd nevével
    assert!(
        out.contains("loop L22-24 foreach Customer::all() → no query (label())\n"),
        "{out}"
    );
    assert_eq!(out.matches("loop L").count(), 2, "{out}");
    assert!(!out.contains("L23"), "{out}");
}

#[test]
fn effects_mark_a_relation_query_in_a_loop() {
    let project = Project::new();
    let out = project.run(&["trace", "CustomerReport::lifetime", "--effects"]);
    let read = out
        .lines()
        .find(|line| line.starts_with("db read"))
        .unwrap_or_else(|| panic!("{out}"));
    // a forrás (`Customer::all()`, 13. sor) egyszer fut; a reláció-lekérdezés (14. sor) iterációnként
    assert!(
        read.contains("Customer::all  app/Reporting/CustomerReport.php:13"),
        "{out}"
    );
    assert!(read.contains("Customer::orders  :14 ×loop"), "{out}");
    assert_eq!(out.matches("×loop").count(), 1, "{out}");
}

#[test]
fn effects_flag_a_lazy_relation_read_as_uncertain_and_leave_the_eager_loop_clean() {
    let project = Project::new();
    let lazy = project.run(&["trace", "CustomerReport::withNames", "--effects"]);
    assert!(lazy.contains("Order::customer  :23 ? ×loop"), "{lazy}");
    let eager = project.run(&["trace", "CustomerReport::eager", "--effects"]);
    assert!(eager.contains("db read"), "{eager}");
    assert!(!eager.contains("×loop"), "{eager}");
    assert!(!eager.contains("Customer::orders"), "{eager}");
}

#[test]
fn effects_flag_the_query_of_a_helper_called_from_a_loop_with_the_hop() {
    let project = Project::new();
    let totals = project.run(&["trace", "RegionReport::totals", "--effects"]);
    assert!(
        totals.contains("Order::where  :30 ×loop? ← RegionReport.php:14"),
        "{totals}"
    );
    // a tiszta segéd nem riaszt
    let labels = project.run(&["trace", "RegionReport::labels", "--effects"]);
    assert!(labels.contains("Customer::all"), "{labels}");
    assert!(!labels.contains("×loop"), "{labels}");
}

#[test]
fn json_marks_the_calls_in_a_loop_body_only() {
    let project = Project::new();
    let text = project.run(&["show", "app/Reporting/RegionReport.php", "--format", "json"]);
    let value: serde_json::Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    let graph = value.get(0).unwrap_or(&value);
    let calls = graph["calls"].as_array().expect("calls");
    let looped: Vec<&str> = calls
        .iter()
        .filter(|call| call.get("inLoop").and_then(|v| v.as_bool()) == Some(true))
        .filter_map(|call| call["target"].as_str())
        .collect();
    assert_eq!(looped.len(), 2, "{looped:?}");
    assert!(
        looped.contains(&"spent") && looped.contains(&"label"),
        "{looped:?}"
    );
    // a ciklus-tények nem kerülnek a JSON-ba
    assert!(graph.get("loops").is_none(), "{text}");
}
