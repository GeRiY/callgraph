//! N+1 téves riasztások (terepi jelentés): a memóriabeli kollekción hívott `first` / `get` / `count` nem lekérdezés —
//! se a `flow` ciklus-soraiban, se a `trace --effects` `×loop` jelében. Lekérdezés csak az építőn zárt hívás
//! (`Order::where(..)->first()`, `DB::table(..)->count()`, építőt tartó változó, reláció-metódus). Az ismeretlen
//! metódus soronkénti closure-je (`->column(fn ($row) => …)`) bizonytalan ciklus. Kitalált Laravel-szerű
//! mintaprojekt (a tesztben írva).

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

/// A sorok: `cached` ciklusa 19–24 (statikus / példány-property és cache-érték: memóriában), `preloaded` 32–35 (a
/// lekérdezés a 30. sorban, a ciklus előtt fut), `sorted` 43–46 (kollekció-elemek), `builders` 54–58 (építők: 55–57)
/// és 59–61 (reláció-metódus: 60), `eager` 68–70 (előre betöltve), `table` 76 (soronkénti closure) és 77 (nem az).
const LOOKUP_REPORT: &str = "<?php

namespace App\\Reporting;

use App\\Models\\Customer;
use App\\Models\\Order;
use Illuminate\\Support\\Facades\\Cache;
use Illuminate\\Support\\Facades\\DB;

class LookupReport
{
    private static $cache;
    private $items;

    public function cached(array $ids): array
    {
        $kept = Cache::remember('orders', 60, fn () => Order::all());
        $out = [];
        foreach ($ids as $id) {
            $out[] = static::$cache->first(fn ($o) => $o->id === $id);
            $out[] = self::$cache->first(fn ($o) => $o->id === $id);
            $out[] = $this->items->first(fn ($o) => $o->id === $id);
            $out[] = $kept->first(fn ($o) => $o->id === $id);
        }
        return $out;
    }

    public function preloaded(array $keys): array
    {
        $rows = Order::where('paid', true)->get();
        $out = [];
        foreach ($keys as $key) {
            $out[] = $rows->get($key);
            $out[] = $rows->count();
        }
        return $out;
    }

    public function sorted(array $keys): array
    {
        $groups = Order::all()->groupBy('status');
        $out = [];
        foreach ($groups as $group) {
            $out[] = $group->sortBy('total')->first();
            $out[] = $group->where('paid', true)->count();
        }
        return $out;
    }

    public function builders(array $ids): array
    {
        $open = Order::where('paid', false);
        $out = [];
        foreach ($ids as $id) {
            $out[] = Order::where('id', $id)->first();
            $out[] = DB::table('orders')->where('id', $id)->count();
            $out[] = $open->count();
        }
        foreach (Customer::all() as $customer) {
            $out[] = $customer->orders()->count();
        }
        return $out;
    }

    public function eager(): array
    {
        $out = [];
        foreach (Order::with('customer')->get() as $order) {
            $out[] = $order->customer->name;
        }
        return $out;
    }

    public function table($table): void
    {
        $table->column(fn ($row) => Order::where('id', $row->id)->first());
        $table->footer(fn () => Order::where('paid', true)->count());
    }

    public function callbacks(array $ids): array
    {
        collect($ids)->each(function ($id) {
            Order::where('id', $id)->first();
        });
        return array_map(fn ($id) => Customer::where('id', $id)->first(), $ids);
    }

    public function bindings($resources): void
    {
        $resources->factory(\\Vendor\\Thing::class, fn () => new Order());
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
            "callgraph-nplus1-collections-{id}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let files = [
            ("app/Models/Customer.php", CUSTOMER),
            ("app/Models/Order.php", ORDER),
            ("app/Reporting/LookupReport.php", LOOKUP_REPORT),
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

    fn flow(&self) -> String {
        self.run(&["show", "app/Reporting/LookupReport.php", "--format", "flow"])
    }

    fn effects(&self, method: &str) -> String {
        self.run(&["trace", &format!("LookupReport::{method}"), "--effects"])
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A ciklus-sor, amelyik az `L<from>` sorban kezdődik (ha van).
fn loop_line(out: &str, from: u32) -> Option<&str> {
    let single = format!("loop L{from} ");
    let range = format!("loop L{from}-");
    out.lines()
        .find(|line| line.starts_with(&single) || line.starts_with(&range))
}

#[test]
fn flow_skips_in_memory_collection_calls_on_cached_values() {
    // a) statikus / példány-property és `Cache::remember(..)` értéke: `->first(fn …)` memóriában keres
    let project = Project::new();
    let out = project.flow();
    assert_eq!(loop_line(&out, 19), None, "{out}");
}

#[test]
fn flow_skips_calls_on_the_result_of_a_query_that_ran_before_the_loop() {
    // b) `$rows = Order::where(..)->get();` a ciklus előtt: a `$rows->get($key)` / `->count()` nem lekérdezés
    let project = Project::new();
    let out = project.flow();
    assert_eq!(loop_line(&out, 32), None, "{out}");
    assert!(!out.contains("$rows->"), "{out}");
}

#[test]
fn flow_skips_collection_chains_on_the_loop_variable() {
    // c) `$group->sortBy(..)->first()`, `$group->where(..)->count()`: kollekció-elemen, nem reláció
    let project = Project::new();
    let out = project.flow();
    assert_eq!(loop_line(&out, 43), None, "{out}");
    assert!(!out.contains("sortBy"), "{out}");
}

#[test]
fn flow_lists_the_builder_queries_and_the_relation_query() {
    let project = Project::new();
    let out = project.flow();
    let direct = loop_line(&out, 54).unwrap_or_else(|| panic!("{out}"));
    assert!(
        direct.starts_with("loop L54-58 foreach $ids → "),
        "{direct}"
    );
    // statikus hívásból induló építő, `DB::table`, és építőt tartó helyi változó: mind biztos lekérdezés
    assert!(direct.contains("query L55 Order::where()"), "{direct}");
    assert!(direct.contains("query L56 DB::table()"), "{direct}");
    assert!(direct.contains("query L57 $open->count()"), "{direct}");
    let relation = loop_line(&out, 59).unwrap_or_else(|| panic!("{out}"));
    assert!(
        relation.contains("foreach Customer::all() → query? L60 $customer->orders()->count()"),
        "{relation}"
    );
    // az előre betöltött ciklus (68–70) nem riaszt (a tárolt ciklus-tények közt nincs, így sor sem jár neki)
    assert_eq!(loop_line(&out, 68), None, "{out}");
}

#[test]
fn flow_marks_the_row_closure_of_an_unknown_method_as_an_unsure_loop() {
    // [16] `->column(fn ($row) => …)`: talán soronként fut — a ciklus fajtája és a lekérdezés is `?`-es
    let project = Project::new();
    let out = project.flow();
    let row = loop_line(&out, 76).unwrap_or_else(|| panic!("{out}"));
    assert!(
        row.starts_with("loop L76 column? $table → query? L76 Order::where()"),
        "{row}"
    );
    // a sor-paraméter nélküli closure (77. sor) nem ciklus
    assert_eq!(loop_line(&out, 77), None, "{out}");
    assert!(!out.contains("L77"), "{out}");
    // összesen: a két építő-ciklus, a bizonytalan, és a `callbacks` két closure-ciklusa (`each`, `array_map`)
    assert_eq!(out.matches("loop L").count(), 5, "{out}");
}

#[test]
fn effects_do_not_mark_in_memory_collection_calls() {
    let project = Project::new();
    // a) a cache-érték nem a `Cache` homlokzat példánya, a property-k kollekciók
    let cached = project.effects("cached");
    assert!(!cached.contains("×loop"), "{cached}");
    assert!(!cached.contains("Cache::first"), "{cached}");
    // b) a lekérdezés (30. sor) egyszer fut; a kollekció `get` / `count` hívása nem `db read`
    let preloaded = project.effects("preloaded");
    assert!(preloaded.contains("Order::where"), "{preloaded}");
    assert!(!preloaded.contains("×loop"), "{preloaded}");
    assert!(!preloaded.contains("Order::get"), "{preloaded}");
    assert!(!preloaded.contains("Order::count"), "{preloaded}");
    // c) kollekció-lánc a ciklusváltozón
    let sorted = project.effects("sorted");
    assert!(sorted.contains("Order::all"), "{sorted}");
    assert!(!sorted.contains("×loop"), "{sorted}");
    // az előre betöltött reláció
    let eager = project.effects("eager");
    assert!(eager.contains("db read"), "{eager}");
    assert!(!eager.contains("×loop"), "{eager}");
}

#[test]
fn effects_mark_the_builder_queries_in_a_loop() {
    let project = Project::new();
    let out = project.effects("builders");
    let read = out
        .lines()
        .find(|line| line.starts_with("db read"))
        .unwrap_or_else(|| panic!("{out}"));
    // `Order::where(..)->first()`, `DB::table(..)->count()`, `$open->count()` és a reláció-lekérdezés
    assert!(read.contains("×loop"), "{out}");
    assert!(out.matches("×loop").count() >= 3, "{out}");
}

#[test]
fn effects_mark_the_query_of_a_row_closure_as_looped() {
    let project = Project::new();
    let out = project.effects("table");
    let read = out
        .lines()
        .find(|line| line.starts_with("db read"))
        .unwrap_or_else(|| panic!("{out}"));
    // a 76. sor closure-je talán soronként fut (a 77. soré nem: azt a `flow` teszt és az egységtesztek fedik)
    assert!(read.contains("×loop"), "{out}");
}

/// A bizonytalan ciklus jele a hatásokban `×loop?` (az `Edge::loop_guess` alapján, `LoopMark::Maybe`).
#[test]
fn effects_mark_the_query_of_a_row_closure_as_an_uncertain_loop() {
    let project = Project::new();
    let out = project.effects("table");
    assert!(out.contains("×loop?"), "{out}");
    // a bizonytalan ciklusnak nincs belépő helye (az a segédmetóduson át elért hatásé): nincs `←`
    assert!(!out.contains("←"), "{out}");
}

/// A `each(function …)` / `array_map(fn …)` closure saját csomópont, de a lekérdezése a befoglaló metódus ciklusában marad.
#[test]
fn effects_keep_the_loop_mark_of_queries_in_each_and_array_map_closures() {
    let project = Project::new();
    let out = project.effects("callbacks");
    let loops = out
        .lines()
        .filter(|line| line.starts_with("db read") && line.contains("×loop"))
        .count();
    assert!(loops >= 1, "{out}");
    assert!(out.contains("Order::where"), "{out}");
    assert!(out.contains("Customer::where"), "{out}");
    assert!(out.matches("×loop").count() >= 2, "{out}");
}

/// Az `X::class` osztály-hivatkozás nem hívás: a szöveges outline külön `class_ref` sora, `(ref)` jel nélkül.
#[test]
fn the_outline_lists_class_constants_on_a_class_ref_line() {
    let project = Project::new();
    let out = project.run(&["show", "app/Reporting/LookupReport.php"]);
    let line = out
        .lines()
        .find(|line| line.trim_start().starts_with("class_ref"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("Thing") && !line.contains("(ref)"), "{out}");
    assert!(
        !out.lines()
            .any(|l| l.trim_start().starts_with("external_call") && l.contains("Thing (ref)")),
        "{out}"
    );
}
