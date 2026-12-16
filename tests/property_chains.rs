//! PHP: másik objektum típusos property-jén át hívott metódus (`$this->effects->mailer->send()`): a fogadó típusa a
//! property deklarált típusából (natív, promotált konstruktor-paraméter, `@var`, örökölt), másik fájlból is — a
//! `callers`, a `trace --to` és a `--grep Típus::metódus` biztos hívóként mutatja. A típus nélküli property és az
//! újra értékadott változó nem lesz biztos hívó, és egy másik `send()` metódus nem kap hamis hívót.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Ideiglenes projekt: csak a megadott fájlok.
struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "callgraph-property-chains-{id}-{}-{n}",
            std::process::id()
        ));
        for (path, text) in files {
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
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const MAILER: &str = "<?php
namespace App\\Infra;

final class Mailer
{
    public function send(string $to): void {}
}
";

/// Egy másik `send()` metódus: a property-n át hívott `send()` nem az övé.
const NOTIFIER: &str = "<?php
namespace App\\Infra;

final class Notifier
{
    public function send(string $to): void {}
}
";

/// Promotált konstruktor-paraméter, natív típussal (más névtérből importálva).
const EFFECTS: &str = "<?php
namespace App;

use App\\Infra\\Mailer;

final readonly class Effects
{
    public function __construct(
        public Mailer $mailer,
    ) {}
}
";

/// Sima (nem promotált) natív típusú property, és egy típus nélküli (docblock nélkül).
const DEPS: &str = "<?php
namespace App;

use App\\Infra\\Mailer;

class Deps
{
    public ?Mailer $mailer = null;
    public $loose;
}
";

/// Natív típus nélkül, `@var`-ral.
const LEGACY: &str = "<?php
namespace App;

use App\\Infra\\Mailer;

class Legacy
{
    /** @var Mailer */
    public $mailer;
}
";

/// Az ősosztály deklarálja, a leszármazott örökli.
const BASE: &str = "<?php
namespace App;

use App\\Infra\\Mailer;

abstract class BaseHolder
{
    public Mailer $mailer;
}
";

const CHILD: &str = "<?php
namespace App;

final class ChildHolder extends BaseHolder
{
}
";

const SERVICE: &str = "<?php
namespace App;

use App\\Infra\\Mailer;

final class OrderService
{
    public function __construct(
        private Mailer $direct,
        private Effects $effects,
        private Deps $deps,
        private Legacy $legacy,
        private ChildHolder $child,
    ) {}

    public function oneLevel(): void
    {
        $this->direct->send('a');
    }

    public function twoLevels(): void
    {
        $this->effects->mailer->send('b');
    }

    public function viaParameter(Effects $effects): void
    {
        $effects->mailer->send('c');
    }

    public function viaLocal(): void
    {
        $m = $this->effects->mailer;
        $m->send('d');
    }

    public function plainProperty(): void
    {
        $this->deps->mailer->send('e');
    }

    public function docVar(): void
    {
        $this->legacy->mailer->send('f');
    }

    public function inherited(): void
    {
        $this->child->mailer->send('g');
    }

    public function untyped(): void
    {
        $this->deps->loose->send('h');
    }

    public function reassigned($other): void
    {
        $m = $this->effects->mailer;
        $m = $other;
        $m->send('i');
    }
}
";

fn project() -> Project {
    Project::new(&[
        ("src/Infra/Mailer.php", MAILER),
        ("src/Infra/Notifier.php", NOTIFIER),
        ("src/Effects.php", EFFECTS),
        ("src/Deps.php", DEPS),
        ("src/Legacy.php", LEGACY),
        ("src/BaseHolder.php", BASE),
        ("src/ChildHolder.php", CHILD),
        ("src/OrderService.php", SERVICE),
    ])
}

/// A biztos hívók szakasza (a `(?)` bizonytalan szakasz előtt).
fn certain_part(out: &str) -> &str {
    out.split_once("(?)").map_or(out, |(certain, _)| certain)
}

/// Az összes biztos hívó a property-láncokon át.
const CERTAIN: [&str; 7] = [
    "OrderService::oneLevel()",
    "OrderService::twoLevels()",
    "OrderService::viaParameter()",
    "OrderService::viaLocal()",
    "OrderService::plainProperty()",
    "OrderService::docVar()",
    "OrderService::inherited()",
];

#[test]
fn calls_through_typed_properties_are_certain_callers() {
    let project = project();
    let out = project.run("callers", &["src/Infra/Mailer.php::send"]);
    let certain = certain_part(&out);
    for caller in CERTAIN {
        assert!(certain.contains(caller), "{caller} missing:\n{out}");
    }
    // típus nélküli property, újra értékadott változó: nem biztos hívó
    assert!(!certain.contains("OrderService::untyped()"), "{out}");
    assert!(!certain.contains("OrderService::reassigned()"), "{out}");
}

#[test]
fn another_send_method_gets_no_property_chain_callers() {
    let project = project();
    let out = project.run("callers", &["src/Infra/Notifier.php::send"]);
    let certain = certain_part(&out);
    for caller in CERTAIN {
        assert!(!certain.contains(caller), "{caller} wrongly listed:\n{out}");
    }
    // a feloldott láncok név szerinti jelöltként sem jelennek meg a másik osztálynál
    for caller in &CERTAIN[1..] {
        assert!(!out.contains(caller), "{caller} as a guess:\n{out}");
    }
}

#[test]
fn trace_finds_a_one_hop_path_through_each_property_form() {
    let project = project();
    for from in [
        "twoLevels",
        "viaParameter",
        "viaLocal",
        "plainProperty",
        "docVar",
        "inherited",
    ] {
        let out = project.run(
            "trace",
            &[&format!("OrderService::{from}"), "--to", "Mailer::send"],
        );
        assert!(
            out.starts_with(&format!(
                "path OrderService::{from} → Mailer::send  (1 hop)"
            )),
            "{from}:\n{out}"
        );
        assert!(!out.contains(" ?"), "{from}: guessed hop\n{out}");
    }
}

#[test]
fn grep_lists_the_property_chain_callers_as_resolved_across_files() {
    let project = project();
    let out = project.run("show", &["src", "--grep", "Mailer::send", "--full"]);
    for line in [
        "$this->effects->mailer->send('b');",
        "$effects->mailer->send('c');",
        "$m->send('d');",
        "$this->deps->mailer->send('e');",
        "$this->legacy->mailer->send('f');",
        "$this->child->mailer->send('g');",
    ] {
        assert!(out.contains(line), "{line} missing:\n{out}");
    }
    assert!(!out.contains("$this->deps->loose->send('h');"), "{out}");
}
