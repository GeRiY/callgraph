use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use callgraph::cli::{CliArgs, build_command};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        // a macOS órája csak µs-os: párhuzamos tesztek ugyanazt a nevet kapnák (és egymás alól törölnék) — ezért számláló is
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("callgraph-index-{}-{n}-{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(project: &TempDir, depth: usize) -> Vec<serde_json::Value> {
    let args = CliArgs::parse([
        "callers".into(),
        "Order::saveTranslations".into(),
        "--format".into(),
        "json".into(),
        "--depth".into(),
        depth.to_string(),
        "--project".into(),
        project.0.to_string_lossy().into_owned(),
    ])
    .unwrap();
    let command = build_command(args).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn creates_project_index_and_updates_changed_file() {
    let project = TempDir::new();
    let source = project.0.join("graph.php");
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function first() { Order::saveTranslations(); } }",
    )
    .unwrap();
    let first = run(&project, 1);
    assert_eq!(first.len(), 1);
    assert!(project.0.join(".callgraph/index.bin").exists());
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function second() { Order::saveTranslations(); } }",
    )
    .unwrap();
    let second = run(&project, 1);
    assert_eq!(second[0]["caller"], "second");
}

/// Durva mtime-felbontású fájlrendszeren (pl. Docker bind mount) két gyors írás azonos mtime-ot kaphat:
/// a méret-eltérésből akkor is észre kell venni a változást.
#[test]
fn reindexes_changed_file_with_identical_mtime() {
    let project = TempDir::new();
    let source = project.0.join("graph.php");
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function a() { Order::saveTranslations(); } }",
    )
    .unwrap();
    let mtime = fs::metadata(&source).unwrap().modified().unwrap();
    assert_eq!(run(&project, 1)[0]["caller"], "a");
    fs::write(
        &source,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function longer() { Order::saveTranslations(); } }",
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    assert_eq!(fs::metadata(&source).unwrap().modified().unwrap(), mtime);
    assert_eq!(run(&project, 1)[0]["caller"], "longer");
}

#[test]
fn depth_follows_callers_inside_the_project() {
    let project = TempDir::new();
    fs::write(
        project.0.join("graph.php"),
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function inner() { Order::saveTranslations(); } function outer() { $this->inner(); } }",
    )
    .unwrap();
    let rows = run(&project, 2);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["level"], 1);
    assert_eq!(rows[0]["caller"], "inner");
    assert_eq!(rows[1]["level"], 2);
    assert_eq!(rows[1]["caller"], "outer");
}

const HELP_RS: &str = "pub struct Help;\n\nimpl Help {\n    pub fn text() -> String {\n        String::new()\n    }\n\n    pub fn only(&self) -> String {\n        String::new()\n    }\n}\n";
const PAGE_RS: &str = "use crate::help::Help;\n\npub fn label(label: &Unknown) -> String {\n    label.inner.text()\n}\n\npub fn show() -> String {\n    Help::text()\n}\n\npub fn maybe(x: &Unknown) -> String {\n    x.inner.only()\n}\n\npub fn ufcs(h: &Help) -> String {\n    Help::only(h)\n}\n\npub fn outer(h: &Help) -> String {\n    ufcs(h)\n}\n";

/// `callers <fájl>::<metódus> --depth <n>` szöveges kimenete a projektben.
fn callers_of(project: &TempDir, method: &str, depth: usize) -> String {
    let target = format!(
        "{}::{method}",
        project.0.join("src").join("help.rs").display()
    );
    let args = CliArgs::parse([
        "callers".into(),
        target,
        "--depth".into(),
        depth.to_string(),
        "--project".into(),
        project.0.to_string_lossy().into_owned(),
    ])
    .unwrap();
    assert!(matches!(args, CliArgs::CallersOf { .. }), "{args:?}");
    let command = build_command(args).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
    String::from_utf8(out).unwrap()
}

/// A definícióhoz horgonyzott keresés: előbb a biztos hívók szintenként, utána külön a bizonytalanok (`?`);
/// a tag-hívás (`x.m()`) nem hívója a `self` nélküli társított függvénynek.
#[test]
fn callers_of_a_definition_lists_certain_then_uncertain() {
    let project = TempDir::new();
    fs::create_dir_all(project.0.join("src")).unwrap();
    fs::write(project.0.join("src").join("help.rs"), HELP_RS).unwrap();
    fs::write(project.0.join("src").join("page.rs"), PAGE_RS).unwrap();
    // példány-metódus: az UFCS-hívás biztos, a feloldatlan fogadójú tag-hívás bizonytalan
    let only = callers_of(&project, "only", 2);
    assert!(
        only.replace('\\', "/")
            .starts_with("src/help.rs  Help::only()  L8-10\n"),
        "{only}"
    );
    let (certain, uncertain) = only.split_once("(?)").expect("an uncertain section");
    assert!(certain.contains("page::ufcs()  L15-17\n"), "{only}");
    assert!(certain.contains("L16 │ Help::only(h)"), "{only}");
    assert!(certain.contains("page::outer()  L19-21  ← "), "{only}");
    assert!(!certain.contains("page::maybe()"), "{only}");
    assert!(uncertain.contains("page::maybe()  L11-13\n"), "{only}");
    assert!(uncertain.contains("L12 │ x.inner.only()"), "{only}");
    // `self` nélküli társított függvény: a `label.inner.text()` tag-hívás sehol sem szerepel
    let text = callers_of(&project, "Help::text", 1);
    assert!(text.contains("Help::text()  L4-6"), "{text}");
    assert!(text.contains("page::show()  L7-9\n"), "{text}");
    assert!(!text.contains("page::label()"), "{text}");
    assert!(!text.contains("(?)"), "{text}");
}

/// `callers <fájl>::<metódus>` szöveges kimenete a projekt egy fájljára; az utak `/`-rel (Windowson is).
fn callers_at(project: &TempDir, file: &str, method: &str) -> String {
    let target = format!("{}::{method}", project.0.join(file).display());
    let args = CliArgs::parse([
        "callers".into(),
        target,
        "--project".into(),
        project.0.to_string_lossy().into_owned(),
    ])
    .unwrap();
    assert!(matches!(args, CliArgs::CallersOf { .. }), "{args:?}");
    let command = build_command(args).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
    String::from_utf8(out).unwrap().replace('\\', "/")
}

/// A biztos hívók szakasza (a `(?)` bizonytalan szakasz előtt).
fn certain_part(out: &str) -> &str {
    out.split_once("(?)").map_or(out, |(certain, _)| certain)
}

const MOD_RS: &str = "pub fn top() -> u8 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    fn helper() -> u8 {\n        1\n    }\n\n    #[test]\n    fn check() {\n        let value = helper();\n        assert_eq!(value, 1);\n    }\n}\n";

/// Rust: az azonos nevű modul (`mod tests`) azonos nevű függvénye minden fájlban más definíció — a másik fájl
/// `tests::helper` hívása nem ennek a fájlnak a hívója.
#[test]
fn callers_of_a_module_function_stay_in_its_own_file() {
    let project = TempDir::new();
    fs::create_dir_all(project.0.join("src")).unwrap();
    fs::write(project.0.join("src").join("a.rs"), MOD_RS).unwrap();
    fs::write(project.0.join("src").join("b.rs"), MOD_RS).unwrap();
    let out = callers_at(&project, "src/a.rs", "helper");
    assert!(out.starts_with("src/a.rs  tests::helper()  L7-9"), "{out}");
    assert!(out.contains("  src/a.rs  tests::check()  L"), "{out}");
    assert!(!out.contains("src/b.rs"), "{out}");
}

const TWO_PHP: &str = "<?php\nclass A { public function save() { return 1; } }\nclass B { public function save() { return 2; } public function run() { return $this->save(); } }\nfunction free($x) { $x->save(); }\n";
const TWO_PY: &str = "class A:\n    def save(self):\n        return 1\n\nclass B:\n    def save(self):\n        return 2\n    def run(self):\n        return self.save()\n\ndef free(x):\n    return x.save()\n";

/// PHP / Python: a saját példányon át hívott `$this->save()` / `self.save()` a hívó osztályának metódusát hívja —
/// más osztály azonos nevű metódusánál a bizonytalanok között sincs; és más nyelv azonos nevű osztálya nem hívó.
#[test]
fn an_own_instance_call_is_not_a_caller_of_another_class() {
    let project = TempDir::new();
    fs::write(project.0.join("a.php"), TWO_PHP).unwrap();
    fs::write(project.0.join("a.py"), TWO_PY).unwrap();
    for file in ["a.php", "a.py"] {
        let other = callers_at(&project, file, "A::save");
        assert!(other.contains("A::save()  L2-"), "{file}: {other}");
        assert!(!other.contains("B::run()"), "{file}: {other}");
        // a változó-fogadójú hívás (`$x->save()`, `x.save()`) név szerint illik
        assert!(other.contains("(?)"), "{file}: {other}");
        let own = callers_at(&project, file, "B::save");
        let certain = certain_part(&own);
        assert!(
            certain.contains(&format!("  {file}  B::run()  L")),
            "{file}: {own}"
        );
        // a másik nyelv `B::run` hívója nem ennek a definíciónak a hívója
        let foreign = if file == "a.php" { "a.py" } else { "a.php" };
        assert!(!own.contains(&format!("  {foreign}  ")), "{file}: {own}");
    }
}

const TWO_TS: &str = "export class A {\n  save() { return 1 }\n}\nexport class B {\n  save() { return 2 }\n  run() { return this.save() }\n}\nexport function free(x) { return x.save() }\nexport function save() { return 0 }\nexport function g() { return save() }\n";

/// JS / TS: a fájl további azonos nevű definíciói `név@L<sor>` néven állnak a gráfban — a konténerrel
/// (`B::save`, `B.save`) vagy a sorral (`save@L5`) megszólíthatók, a puszta név a jelölteket listázza.
#[test]
fn a_line_marked_js_definition_is_addressed_by_container_or_line() {
    let project = TempDir::new();
    fs::write(project.0.join("a.ts"), TWO_TS).unwrap();
    // puszta név, három konténerben: a jelöltek listája, nem az első definíció
    let listing = callers_at(&project, "a.ts", "save");
    assert!(listing.contains("\n  A::save  L2-2  ["), "{listing}");
    assert!(listing.contains("\n  B::save  L5-5  ["), "{listing}");
    assert!(listing.contains("\n  a::save  L9-9  ["), "{listing}");
    assert!(!listing.contains("== "), "{listing}");
    // a `B::save` biztos hívója a `this.save()`; a modul `save()` hívása nem
    let by_container = callers_at(&project, "a.ts", "B::save");
    assert!(
        by_container.starts_with("a.ts  B::save()  L5-5\n"),
        "{by_container}"
    );
    let certain = certain_part(&by_container);
    assert!(
        certain.contains("  a.ts  B::run()  L6-6\n"),
        "{by_container}"
    );
    assert!(!by_container.contains("::g()"), "{by_container}");
    assert_eq!(callers_at(&project, "a.ts", "B.save"), by_container);
    assert_eq!(callers_at(&project, "a.ts", "save@L5"), by_container);
    // a modul függvénye: a puszta `save()` hívás a biztos hívója, a `this.save()` nem
    let module = callers_at(&project, "a.ts", "a::save");
    assert!(module.starts_with("a.ts  a::save()  L9-9\n"), "{module}");
    let certain = certain_part(&module);
    assert!(certain.contains("  a.ts  a::g()  L10-10\n"), "{module}");
    assert!(!certain.contains("B::run()"), "{module}");
}

/// A skill-indító a `callers` alparancsot a binárisnak adja át (nem a `wrap`-nak, ami a `::` szelektort elutasítja).
#[test]
fn skill_wrapper_forwards_callers_to_the_binary() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/skill/callgraph.sh");
    let script = std::fs::read_to_string(path).unwrap();
    assert!(script.contains(r#""${1:-}" == callers"#), "{script}");
    assert!(script.contains(r#"run_callgraph callers --project "$2""#));
}

/// `callers Típus::metódus` (fájl nélkül) ugyanazt a szakaszolt szöveget adja, mint a `<fájl>::<metódus>`;
/// JSON-sor csak az explicit `--format json`-nal.
#[test]
fn callers_of_type_method_prints_sectioned_text_not_json() {
    let project = TempDir::new();
    let file = project.0.join("graph.php");
    fs::write(
        &file,
        "<?php\nnamespace App;\nclass Order { function saveTranslations() {} }\nclass Caller { function first() { Order::saveTranslations(); } }",
    )
    .unwrap();
    let root = project.0.to_string_lossy().into_owned();
    let text = |target: String, extra: &[&str]| {
        let mut argv: Vec<String> = vec!["callers".into(), target];
        argv.extend(extra.iter().map(|a| a.to_string()));
        argv.push("--project".into());
        argv.push(root.clone());
        let command = build_command(CliArgs::parse(argv).unwrap()).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
        String::from_utf8(out).unwrap()
    };
    let plain = text("Order::saveTranslations".into(), &[]);
    assert!(!plain.trim_start().starts_with('{'), "{plain}");
    assert!(plain.contains("first"), "{plain}");
    let anchored = text(format!("{}::Order::saveTranslations", file.display()), &[]);
    assert_eq!(plain, anchored);
    let json = text("Order::saveTranslations".into(), &["--format", "json"]);
    assert!(json.trim_start().starts_with('{'), "{json}");
}

/// Keretrendszer-homlokzatból induló lánc (`DB::table(…)->where(…)->update()`) nem név szerinti (`?`) hívója egy
/// projekt-metódusnak; az ismeretlen típusú változón át hívott `->update()` jelölt marad.
#[test]
fn a_facade_chain_is_not_a_name_only_caller() {
    let project = TempDir::new();
    let app = project.0.join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(
        app.join("OrderController.php"),
        "<?php\nnamespace App;\nclass OrderController\n{\n    public function update($id) { return $id; }\n}\n",
    )
    .unwrap();
    fs::write(
        app.join("RefundJob.php"),
        "<?php\nnamespace App;\nuse Illuminate\\Support\\Facades\\DB;\nclass RefundJob\n{\n    public function handle()\n    {\n        DB::table('refunds')->where('id', 1)->update(['status' => 'approved']);\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        app.join("Sloppy.php"),
        "<?php\nnamespace App;\nclass Sloppy\n{\n    public function run($thing)\n    {\n        $thing->update(1);\n    }\n}\n",
    )
    .unwrap();
    let out = callers_at(&project, "app/OrderController.php", "update");
    assert!(!out.contains("RefundJob"), "{out}");
    assert!(out.contains("Sloppy"), "{out}");
}

/// `callers <fájl>::<metódus> --depth <n>` a projekt egy fájljára; az utak `/`-rel (Windowson is).
fn callers_deep(project: &TempDir, file: &str, method: &str, depth: usize) -> String {
    let target = format!("{}::{method}", project.0.join(file).display());
    let args = CliArgs::parse([
        "callers".into(),
        target,
        "--depth".into(),
        depth.to_string(),
        "--project".into(),
        project.0.to_string_lossy().into_owned(),
    ])
    .unwrap();
    let command = build_command(args).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(command.run(&mut out, &mut err).unwrap(), 0, "{err:?}");
    String::from_utf8(out).unwrap().replace('\\', "/")
}

/// PHP trait metódusa: az öröklő osztály interfészén át érkező hívás (`$this->manager->driver()->describe()`, a
/// `driver()` visszatérési típusa az interfész) is hívó, `via <Interfész>` jelöléssel, és a hívói a következő szinten.
/// A feloldás sorrendje osztály > trait > szülő: a metódust felülíró osztályon, és a saját trait-jéből más törzset
/// kapó leszármazotton át érkező hívás nem ennek a törzsnek a hívója.
#[test]
fn a_trait_method_is_called_through_the_interface_of_its_users() {
    let project = TempDir::new();
    let app = project.0.join("app");
    fs::create_dir_all(&app).unwrap();
    let files = [
        (
            "Gateway.php",
            "<?php\nnamespace App;\ninterface Gateway\n{\n    public function describe(): string;\n}\n",
        ),
        (
            "Audited.php",
            "<?php\nnamespace App;\ntrait Audited\n{\n    public function describe(): string\n    {\n        return 'audited';\n    }\n}\n",
        ),
        (
            "Louder.php",
            "<?php\nnamespace App;\ntrait Louder\n{\n    public function describe(): string\n    {\n        return 'LOUD';\n    }\n}\n",
        ),
        (
            "AbstractGateway.php",
            "<?php\nnamespace App;\nabstract class AbstractGateway implements Gateway\n{\n    use Audited;\n}\n",
        ),
        (
            "PaypalGateway.php",
            "<?php\nnamespace App;\nclass PaypalGateway extends AbstractGateway\n{\n}\n",
        ),
        (
            "CardGateway.php",
            "<?php\nnamespace App;\nclass CardGateway extends AbstractGateway\n{\n    public function describe(): string\n    {\n        return 'card';\n    }\n}\n",
        ),
        (
            "SpecialGateway.php",
            "<?php\nnamespace App;\nclass SpecialGateway extends AbstractGateway\n{\n    use Louder;\n}\n",
        ),
        (
            "Manager.php",
            "<?php\nnamespace App;\nclass Manager\n{\n    public function driver(): Gateway\n    {\n        return new PaypalGateway();\n    }\n}\n",
        ),
        (
            "Checkout.php",
            "<?php\nnamespace App;\nclass Checkout\n{\n    public function __construct(private Manager $manager, private Gateway $default)\n    {\n    }\n\n    public function label(): string\n    {\n        return $this->manager->driver()->describe();\n    }\n\n    public function plain(): string\n    {\n        return $this->default->describe();\n    }\n\n    public function card(CardGateway $card): string\n    {\n        return $card->describe();\n    }\n\n    public function special(SpecialGateway $special): string\n    {\n        return $special->describe();\n    }\n\n    public function paypal(PaypalGateway $paypal): string\n    {\n        return $paypal->describe();\n    }\n}\n",
        ),
        (
            "Screen.php",
            "<?php\nnamespace App;\nclass Screen\n{\n    public function show(Checkout $checkout): string\n    {\n        return $checkout->label();\n    }\n}\n",
        ),
    ];
    for (name, text) in files {
        fs::write(app.join(name), text).unwrap();
    }
    let out = callers_deep(&project, "app/Audited.php", "describe", 2);
    // a szakaszok a nyelvtől független `== ` fejsorok mentén: fejsor, 1. szint, 2. szint
    let mut sections = out.split("\n== ").skip(1);
    let level1 = sections.next().expect(&out);
    let level2 = sections.next().expect(&out);
    // az interfész-típusú fogadók: a lánc végén és a promotált property-n át
    assert!(
        level1.contains(
            "Checkout::label()  L9-12\n    L11 via Gateway │ return $this->manager->driver()->describe();"
        ),
        "{out}"
    );
    assert!(
        level1.contains(
            "Checkout::plain()  L14-17\n    L16 via Gateway │ return $this->default->describe();"
        ),
        "{out}"
    );
    // az öröklő (felül nem definiáló) leszármazott, mint eddig
    assert!(level1.contains("L31 via PaypalGateway │"), "{out}");
    // a felülíró osztály és a saját trait-jéből más törzset kapó leszármazott nem hívó (osztály > trait > szülő)
    assert!(!out.contains("Checkout::card()"), "{out}");
    assert!(!out.contains("Checkout::special()"), "{out}");
    assert!(!out.contains("(?)"), "{out}");
    // a következő szint az interfészen át talált hívó hívója
    assert!(level2.contains("Screen::show()  L5-8  ← "), "{out}");
    // a másik trait törzsét a saját használója futtatja; az interfészen át az is elérhető, a testvér osztályon át nem
    let louder = callers_deep(&project, "app/Louder.php", "describe", 1);
    assert!(louder.contains("L26 via SpecialGateway │"), "{louder}");
    assert!(louder.contains("L16 via Gateway │"), "{louder}");
    assert!(!louder.contains("Checkout::paypal()"), "{louder}");
    assert!(!louder.contains("Checkout::card()"), "{louder}");
}

/// `show app --grep <minta> --depth 3` a valódi binárissal, angol kimenettel; az utak `/`-rel (Windowson is).
fn grep_depth(project: &TempDir, pattern: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args([
            "show",
            "app",
            "--grep",
            pattern,
            "--depth",
            "3",
            "--project",
        ])
        .arg(&project.0)
        .current_dir(&project.0)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_UPDATE_CHECK", "0")
        .env("CALLGRAPH_STATS", "0")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .env_remove("CALLGRAPH_NO_GRAPH")
        .output()
        .expect("callgraph runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().replace('\\', "/")
}

/// A `level`. szint szakasza a `--depth` kimenetben (a fejsorától a következő `== ` fejsorig).
fn level_part(out: &str, level: usize) -> &str {
    let Some(start) = out.find(&format!("== level {level} ")) else {
        return "";
    };
    let rest = &out[start..];
    rest[3..].find("\n== ").map_or(rest, |end| &rest[..end + 3])
}

/// A `part` szakasz hívó-sora a fájl és a hívó neve szerint.
fn caller_line(part: &str, file: &str, caller: &str) -> Option<String> {
    let name = format!("{caller}()");
    part.lines()
        .find(|line| line.contains(file) && line.contains(&name))
        .map(str::to_owned)
}

/// A kliens → route HTTP-link bizonytalan egyezése (sablon-literál URI) is hívó-él: a kérés függvénye a controller-
/// metódus hívója a route mellett, `?` jelöléssel, és a saját hívói a következő szinten jönnek. A biztos egyezés
/// (ige + teljes URI) jelöletlen marad.
#[test]
fn an_unsure_http_link_is_a_marked_caller_of_the_route_action() {
    let project = TempDir::new();
    let files = [
        (
            "app/Services/OrderService.php",
            "<?php\nnamespace App\\Services;\nclass OrderService\n{\n    public function cancel(int $id): void\n    {\n    }\n\n    public function place(array $data): void\n    {\n    }\n}\n",
        ),
        (
            "app/Http/Controllers/OrderController.php",
            "<?php\nnamespace App\\Http\\Controllers;\nuse App\\Services\\OrderService;\nclass OrderController\n{\n    public function __construct(private OrderService $service)\n    {\n    }\n\n    public function cancel(int $order)\n    {\n        $this->service->cancel($order);\n    }\n\n    public function store()\n    {\n        $this->service->place([]);\n    }\n}\n",
        ),
        (
            "routes/web.php",
            "<?php\nuse App\\Http\\Controllers\\OrderController;\nuse Illuminate\\Support\\Facades\\Route;\n\nRoute::post('/orders/{order}/cancel', [OrderController::class, 'cancel']);\nRoute::post('/orders', [OrderController::class, 'store']);\n",
        ),
        (
            "resources/js/api/orders.ts",
            "import axios from 'axios';\n\nexport async function cancelOrder(id: number) {\n  await axios.post(`/orders/${id}/cancel`);\n}\n\nexport async function placeOrder() {\n  await axios.post('/orders', {});\n}\n",
        ),
        (
            "resources/js/pages/show.ts",
            "import { cancelOrder } from '../api/orders';\n\nexport async function onCancel(id: number) {\n  await cancelOrder(id);\n}\n",
        ),
    ];
    for (name, text) in files {
        let path = project.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    let out = grep_depth(&project, "OrderService::cancel");
    assert!(
        caller_line(level_part(&out, 1), "OrderController.php", "cancel").is_some(),
        "{out}"
    );
    // 2. szint: a route mellett a sablon-literálos kérés függvénye, `?`-lel
    let second = level_part(&out, 2);
    assert!(second.contains("routes/web.php"), "{out}");
    let client = caller_line(second, "resources/js/api/orders.ts", "cancelOrder")
        .unwrap_or_else(|| panic!("{out}"));
    assert!(client.ends_with("  ?"), "{out}");
    assert!(
        caller_line(second, "orders.ts", "placeOrder").is_none(),
        "{out}"
    );
    // 3. szint: a kliens-függvény hívója (az már biztos hívás: nincs `?`)
    let page = caller_line(
        level_part(&out, 3),
        "resources/js/pages/show.ts",
        "onCancel",
    )
    .unwrap_or_else(|| panic!("{out}"));
    assert!(!page.ends_with('?'), "{out}");

    // a biztos egyezés (ige + teljes URI) jelöletlen
    let out = grep_depth(&project, "OrderService::place");
    let sure = caller_line(
        level_part(&out, 2),
        "resources/js/api/orders.ts",
        "placeOrder",
    )
    .unwrap_or_else(|| panic!("{out}"));
    assert!(!sure.ends_with('?'), "{out}");
}
