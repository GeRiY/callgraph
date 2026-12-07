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
        out.starts_with("uses Order.status · def 1 · write 4 · read 1 · key 1 · tpl 1\n"),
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
    assert!(
        out.contains("key   app/Models/Order.php:6 protected $fillable = ['status', 'total'];\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "tpl   resources/views/orders/show.blade.php:1 <span>{{ $order->status }}</span>\n"
        ),
        "{out}"
    );
    // a másik osztály saját mezője, a controller kulcsai és a konfig nem a modell családjáé
    assert!(!out.contains("Ticket.php"), "{out}");
    assert!(!out.contains("OrderController"), "{out}");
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
    assert!(
        out.contains("OrderController.php:9 $d = ['status' => 1];"),
        "{out}"
    );
    // a konfig-kulcs deklaráció
    assert!(
        out.contains("def   config/orders.php:2 return ['status' => 'x'];\n"),
        "{out}"
    );
    // négy hely után a többi összesítve; a mező-hozzáférés nem kulcs
    assert!(out.contains("      +1 in 1 file\n"), "{out}");
    assert!(!out.contains("Order.php:6"), "{out}");
    assert!(!out.contains("\nwrite"), "{out}");

    let full = project.run(&["--uses", "'status'", "--full"]);
    assert!(full.contains("key   app/Models/Order.php:6 "), "{full}");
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
    assert!(out.contains("      +2 in 2 files\n"), "{out}");
    assert!(out.contains("read  app/W3.php:5 W3::get\n"), "{out}");
    assert!(!out.contains("read  app/W4.php"), "{out}");
    assert!(out.contains("      +4 in 4 files\n"), "{out}");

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
    assert_eq!(none, "nothing_like_this: no touchpoint found\n");
}
