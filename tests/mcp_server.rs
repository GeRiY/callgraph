//! `callgraph mcp`: valódi JSON-RPC munkamenet a bináris stdin/stdout-ján (initialize → tools/list → tools/call).
//! Hálózat nincs; a gyökér a repó (a gyerekfolyamat munkakönyvtára), a cél a `golden/samples` egy fájlja.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Session {
    fn start() -> Self {
        Self::start_in(std::path::Path::new(env!("CARGO_MANIFEST_DIR")))
    }

    /// A szerver a megadott munkakönyvtárral (ez a projekt-gyökér alias nélkül).
    fn start_in(dir: &std::path::Path) -> Self {
        Self::start_with(dir, &[])
    }

    /// Mint a `start_in`, további környezeti változókkal (pl. `CALLGRAPH_STATS_DIR`).
    fn start_with(dir: &std::path::Path, env: &[(&str, &std::ffi::OsStr)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("mcp")
            .current_dir(dir)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("callgraph mcp starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
    }

    /// A következő válasz az adott `id`-re (az esetleges értesítéseket átugorja).
    fn response(&mut self, id: u64) -> Value {
        loop {
            let mut line = String::new();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "server closed"
            );
            let value: Value = serde_json::from_str(&line).unwrap();
            if value["id"] == json!(id) {
                return value;
            }
        }
    }

    fn call(&mut self, id: u64, name: &str, arguments: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}}));
        self.response(id)["result"].clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap_or_default()
}

#[test]
fn initialize_list_and_call_outline() {
    let mut s = Session::start();
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    let init = s.response(1);
    assert_eq!(init["result"]["serverInfo"]["name"], "callgraph");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    // a használati útmutató a SKILL-forrásból, MCP-nevekkel (a CLI-kapcsolók nélkül)
    let instructions = init["result"]["instructions"].as_str().unwrap_or_default();
    for item in [
        "find_callers",
        "(^|::|\\.|->)",
        "`root:`",
        "`via ",
        "`guide`",
        // a ritkább módok egy sorban (a sémák késleltetett betöltésénél csak ez a szöveg van a modell előtt)
        "`effects`",
        "`budget`",
        "`format` (flow, arch, hotspots, unused)",
    ] {
        assert!(instructions.contains(item), "{item}: {instructions}");
    }
    assert!(!instructions.contains("`--"), "{instructions}");
    // a munkakönyvtár (a repó) tömör projekt-profilja az útmutató végén
    assert!(instructions.contains("`project_profile`"), "{instructions}");
    assert!(instructions.contains("\nprofile: "), "{instructions}");
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    s.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let list = s.response(2);
    let mut names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "field",
            "find_callers",
            "framework_view",
            "guide",
            "impact",
            "locate",
            "method_body",
            "outline",
            "package_usage",
            "project_profile",
            "search",
            "trace"
        ],
        "no notes and no alias in a project directory: `notes` and `projects` are not listed"
    );
    // minden eszköz csak olvas: a három annotáció explicit (katalógusok, pl. az OpenAI-é, enélkül elutasítják); az
    // `idempotentHint` csak író eszközön mond valamit (a specifikáció szerint), itt indulási bájt lenne
    for tool in list["result"]["tools"].as_array().unwrap() {
        let a = &tool["annotations"];
        assert_eq!(
            (
                &a["readOnlyHint"],
                &a["destructiveHint"],
                &a["openWorldHint"]
            ),
            (&json!(true), &json!(false), &json!(false)),
            "{tool}"
        );
        assert!(a.get("idempotentHint").is_none(), "{tool}");
    }

    // `guide`: az alap SKILL.md a beállított nyelven, frontmatter és jelölők nélkül
    let guide = s.call(30, "guide", json!({}));
    assert_ne!(guide["isError"], json!(true), "{guide}");
    let manual = text(&guide);
    assert!(
        manual.starts_with("# callgraph — code map without Read\n"),
        "{manual}"
    );
    assert!(manual.contains("## Read next"), "{manual}");
    assert!(manual.len() < 3_600, "{manual}");
    // a témák MCP-s elérése a kézikönyv végén (a SKILL.md-ben nincs: ott a fájlok olvashatók)
    assert!(manual.contains("guide {topic:"), "{manual}");
    let formats = s.call(33, "guide", json!({"topic": "formats"}));
    assert_ne!(formats["isError"], json!(true), "{formats}");
    assert!(
        text(&formats).starts_with("# callgraph — formats and views"),
        "{formats}"
    );
    assert!(text(&formats).len() < 4_000, "{formats}");
    assert!(!manual.contains("<!--"), "{manual}");

    // `guide` `topic`-kal: pontosan a referencia-fájl; ismeretlen témára hibaüzenet
    let web = s.call(31, "guide", json!({"topic": "php"}));
    assert_ne!(web["isError"], json!(true), "{web}");
    assert!(
        text(&web).starts_with("# callgraph — PHP / Laravel / Inertia"),
        "{web}"
    );
    let unknown = s.call(32, "guide", json!({"topic": "cobol"}));
    assert_eq!(unknown["isError"], json!(true), "{unknown}");
    assert!(
        text(&unknown).contains("unknown topic `cobol`"),
        "{unknown}"
    );

    let outline = s.call(
        3,
        "outline",
        json!({"path": "golden/samples/swift/TodoStore.swift"}),
    );
    assert_ne!(outline["isError"], json!(true), "{outline}");
    let body = text(&outline);
    assert!(body.contains("TodoStore"), "{body}");
    assert!(body.contains("L"), "line ranges expected: {body}");

    // ugyanaz a szöveg, mint a CLI `show` kimenete
    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["show", "--project", env!("CARGO_MANIFEST_DIR"), "--label"])
        .arg(env!("CARGO_MANIFEST_DIR"))
        .arg("golden/samples/swift/TodoStore.swift")
        .env("CALLGRAPH_LANG", "en")
        .output()
        .unwrap();
    let cli_text = String::from_utf8_lossy(&cli.stdout);
    let cli_text = cli_text.to_string();
    let canonical = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap();
    // Windowson a kiírt gyökér a `\\?\` előtag nélküli alak (lásd QueryEngine::relativize)
    let canonical = canonical.display().to_string();
    let plain = canonical
        .strip_prefix(r"\\?\")
        .unwrap_or(&canonical)
        .to_owned();
    assert_eq!(
        body.replace(&canonical, "<root>").replace(&plain, "<root>"),
        cli_text.replace(env!("CARGO_MANIFEST_DIR"), "<root>")
    );

    // a `method` sima stringként is jó (az LLM-kliensek gyakran így küldik); alapból tömör, `doc: true`-val docblockkal
    let single = s.call(
        4,
        "method_body",
        json!({"path": "golden/samples/swift/Todo.swift", "method": "toggled"}),
    );
    assert_ne!(single["isError"], json!(true), "{single}");
    let source = text(&single);
    assert!(source.contains("flipped.done.toggle()"), "{source}");
    assert!(!source.contains("A copy with"), "{source}");
    let documented = s.call(
        5,
        "method_body",
        json!({"path": "golden/samples/swift/Todo.swift", "method": ["toggled"], "doc": true}),
    );
    assert!(
        text(&documented).contains("    25      /// A copy with the done flag flipped."),
        "{documented}"
    );
}

#[test]
fn errors_are_tool_errors_and_the_server_keeps_running() {
    let mut s = Session::start();
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let escape = s.call(2, "outline", json!({"path": "../../etc/passwd"}));
    assert_eq!(escape["isError"], json!(true));
    assert!(text(&escape).contains("outside the project root"));

    let missing = s.call(
        3,
        "method_body",
        json!({"path": "golden/samples/swift/Todo.swift", "method": ["nope"]}),
    );
    assert_eq!(missing["isError"], json!(true));
    assert!(text(&missing).contains("No such method"), "{missing}");

    let depth = s.call(4, "find_callers", json!({"pattern": "x", "depth": 9}));
    assert_eq!(depth["isError"], json!(true));

    let alias = s.call(5, "outline", json!({"path": "src", "project": "nope"}));
    assert_eq!(alias["isError"], json!(true));
    assert!(text(&alias).contains("Unknown project alias"));
    // alias nélkül a `projects` eszköz nincs a listán: a hiba nem arra mutat
    assert!(!text(&alias).contains("'projects' tool"), "{alias}");
    assert!(text(&alias).contains("no alias is registered"), "{alias}");

    let callers = s.call(
        6,
        "find_callers",
        json!({"pattern": "TodoStore", "path": "golden/samples/swift"}),
    );
    assert_ne!(callers["isError"], json!(true), "{callers}");
}

/// Az MCP-szerver a projekt-gráfot kérésről kérésre a memóriában tartja: egy közben szerkesztett fájl a következő
/// kérésben látszik, és a válasz azonos a CLI-ével.
#[test]
fn the_server_keeps_the_project_graph_and_sees_edits() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-graph-{}-{id}", std::process::id()));
    let files = [
        (
            "src/Repo.php",
            "<?php\nnamespace App;\n\nclass Repo\n{\n    public function find(int $id): array\n    {\n        return [];\n    }\n}\n",
        ),
        (
            "src/Lookup.php",
            "<?php\nnamespace App;\n\nclass Lookup\n{\n    private Repo $repo;\n\n    public function run(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n",
        ),
    ];
    for (path, body) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let args = json!({"pattern": "Repo::find", "depth": 2});
    let first = s.call(2, "find_callers", args.clone());
    assert!(text(&first).contains("Lookup::run()"), "{first}");
    assert!(!text(&first).contains("Admin::show()"), "{first}");
    std::fs::write(
        dir.join("src/Admin.php"),
        "<?php\nnamespace App;\n\nclass Admin\n{\n    private Lookup $lookup;\n\n    public function show(int $id): array\n    {\n        return $this->lookup->run($id);\n    }\n}\n",
    )
    .unwrap();
    let second = s.call(3, "find_callers", args);
    let body = text(&second).to_owned();
    assert!(
        body.contains("Admin::show()  L8-11  ← App\\Lookup::run"),
        "{second}"
    );
    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["show", "--project"])
        .arg(&dir)
        .arg("--label")
        .arg(dir.display().to_string())
        .args(["--grep", "Repo::find", "--depth", "2", "."])
        .env("CALLGRAPH_LANG", "en")
        .output()
        .unwrap();
    assert_eq!(body, String::from_utf8_lossy(&cli.stdout));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `locate`: a feladat nevei egy hívásban → rangsorolt fájlok indoklással, a CLI-vel azonos szöveggel; üres
/// kifejezés-lista eszköz-hiba.
#[test]
fn locate_ranks_the_starting_files_like_the_cli() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("callgraph-mcp-locate-{}-{id}", std::process::id()));
    let files = [
        (
            "src/RefundService.php",
            "<?php\nnamespace App;\n\nclass RefundService\n{\n    public function processRefund(int $id): void\n    {\n    }\n}\n",
        ),
        (
            "src/Order.php",
            "<?php\nnamespace App;\n\nclass Order\n{\n    public function paid(): string\n    {\n        return 'payment_status';\n    }\n}\n",
        ),
    ];
    for (path, body) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let args = json!({"terms": ["processRefund", "payment_status", "nothingLikeThis"]});
    let found = s.call(2, "locate", args.clone());
    assert_ne!(found["isError"], json!(true), "{found}");
    // Windowson az út-elválasztó `\`
    let body = text(&found).replace('\\', "/");
    assert!(body.contains("locate: 3 terms · "), "{body}");
    assert!(body.contains("1. src/RefundService.php"), "{body}");
    assert!(body.contains("(exact method)"), "{body}");
    assert!(body.contains("'payment_status'"), "{body}");
    assert!(body.contains("no match: nothingLikeThis"), "{body}");
    // egyetlen string is elég
    let single = s.call(3, "locate", json!({"terms": "Order"}));
    // egyetlen találatnál is a `root:` sor és relatív út
    let one = text(&single).replace('\\', "/");
    assert!(one.starts_with("root: "), "{one}");
    assert!(one.contains("1. src/Order.php"), "{one}");
    let empty = s.call(4, "locate", json!({"terms": []}));
    assert_eq!(empty["isError"], json!(true), "{empty}");
    // a CLI-vel azonos (egy későbbi hívás: az esetleges frissítés-értesítés csak az első eredmény végén áll)
    let again = s.call(5, "locate", args);
    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args([
            "locate",
            "processRefund",
            "payment_status",
            "nothingLikeThis",
        ])
        .arg("--project")
        .arg(&dir)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    assert_eq!(text(&again), String::from_utf8_lossy(&cli.stdout));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `project_profile` eszköz: a CLI `profile` kimenete; a `layer` paraméter a `find_callers`-ben szűr.
#[test]
fn project_profile_and_the_layer_parameter() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("callgraph-mcp-profile-{}-{id}", std::process::id()));
    let files = [
        (
            "composer.json",
            "{\"require\": {\"laravel/framework\": \"^11\"}}\n",
        ),
        (
            "app/Repositories/UserRepository.php",
            "<?php\nnamespace App\\Repositories;\n\nclass UserRepository\n{\n    public function find(int $id): array\n    {\n        return [];\n    }\n}\n",
        ),
        (
            "app/Services/UserService.php",
            "<?php\nnamespace App\\Services;\n\nuse App\\Repositories\\UserRepository;\n\nclass UserService\n{\n    private UserRepository $repo;\n\n    public function show(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n",
        ),
        (
            "app/Http/Controllers/UserController.php",
            "<?php\nnamespace App\\Http\\Controllers;\n\nuse App\\Repositories\\UserRepository;\n\nclass UserController\n{\n    private UserRepository $repo;\n\n    public function show(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n",
        ),
    ];
    for (path, body) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    let init = s.response(1);
    let instructions = init["result"]["instructions"].as_str().unwrap_or_default();
    assert!(
        instructions.contains("profile: laravel (layered MVC)"),
        "{instructions}"
    );
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let profile = s.call(2, "project_profile", json!({}));
    assert_ne!(profile["isError"], json!(true), "{profile}");
    let body = text(&profile).to_owned();
    assert!(body.starts_with("profile: laravel (layered MVC)"), "{body}");
    assert!(body.contains("repository"), "{body}");
    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["profile", "--project"])
        .arg(&dir)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    // a záró `💡` tipp MCP-n az MCP-paraméterneveket mondja; minden más sor azonos a CLI-vel
    let without_tip = |text: &str| -> String {
        text.lines()
            .filter(|line| !line.starts_with('💡'))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        without_tip(&body),
        without_tip(&String::from_utf8_lossy(&cli.stdout))
    );
    assert!(body.contains("`layer`"), "{body}");
    let full = s.call(3, "project_profile", json!({"full": true}));
    assert!(text(&full).contains("    app/Services  1"), "{full}");

    let all = s.call(
        4,
        "find_callers",
        json!({"pattern": "UserRepository::find"}),
    );
    assert!(text(&all).contains("UserController"), "{all}");
    assert!(text(&all).contains("UserService"), "{all}");
    let services = s.call(
        5,
        "find_callers",
        json!({"pattern": "UserRepository::find", "layer": "service"}),
    );
    assert!(text(&services).contains("UserService"), "{services}");
    assert!(!text(&services).contains("UserController"), "{services}");
    let wrong = s.call(6, "outline", json!({"path": "app", "layer": "nope"}));
    assert_eq!(wrong["isError"], json!(true));
    assert!(text(&wrong).contains("Unknown layer: nope"), "{wrong}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `package_usage` eszköz: a CLI `uses` kimenete (összesítés, `calls: true`), az ismeretlen név egy sor, nem hiba.
#[test]
fn package_usage_matches_the_cli_uses() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-uses-{}-{id}", std::process::id()));
    let files = [
        (
            "composer.json",
            r#"{"require": {"guzzlehttp/guzzle": "^7.9"}, "autoload": {"psr-4": {"App\\": "app/"}}}"#,
        ),
        (
            "composer.lock",
            r#"{"packages": [{"name": "guzzlehttp/guzzle", "version": "7.9.2", "autoload": {"psr-4": {"GuzzleHttp\\": "src/"}}}]}"#,
        ),
        (
            "app/Services/Shipping.php",
            "<?php\nnamespace App\\Services;\n\nuse GuzzleHttp\\Client;\n\nclass Shipping\n{\n    public function client(): Client\n    {\n        return new Client();\n    }\n}\n",
        ),
    ];
    for (path, body) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let summary = s.call(2, "package_usage", json!({"package": "guzzle"}));
    assert_ne!(summary["isError"], json!(true), "{summary}");
    assert_eq!(
        text(&summary),
        "guzzlehttp/guzzle 7.9.2 · 1 call · 1 file\n  new Client  1  app/Services/Shipping.php\n"
    );
    let calls = s.call(
        3,
        "package_usage",
        json!({"package": "guzzle", "calls": true}),
    );
    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["uses", "guzzle", "--calls", "--project"])
        .arg(&dir)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    assert_eq!(text(&calls), String::from_utf8_lossy(&cli.stdout));
    assert!(text(&calls).contains("\n  L10 new Client\n"), "{calls}");
    let unknown = s.call(4, "package_usage", json!({"package": "stripe"}));
    assert_ne!(unknown["isError"], json!(true), "{unknown}");
    assert!(
        text(&unknown).starts_with("unknown package: stripe"),
        "{unknown}"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `project_profile` `deps: true`: a profil helyett a CLI `deps` kimenete (soronként egy találat).
#[test]
fn project_profile_deps_matches_the_cli_deps() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-deps-{}-{id}", std::process::id()));
    let files = [
        (
            "composer.json",
            r#"{"require": {"guzzlehttp/guzzle": "^7.9", "stripe/stripe-php": "^15.0"}, "autoload": {"psr-4": {"App\\": "app/"}}}"#,
        ),
        (
            "composer.lock",
            r#"{"packages": [
                {"name": "guzzlehttp/guzzle", "version": "7.9.2", "autoload": {"psr-4": {"GuzzleHttp\\": "src/"}}},
                {"name": "stripe/stripe-php", "version": "15.1.0", "autoload": {"psr-4": {"Stripe\\": "lib/"}}}
            ]}"#,
        ),
        (
            "app/Services/Shipping.php",
            "<?php\nnamespace App\\Services;\n\nuse GuzzleHttp\\Client;\n\nclass Shipping\n{\n    public function client(): Client\n    {\n        return new Client();\n    }\n}\n",
        ),
    ];
    for (path, body) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let deps = s.call(2, "project_profile", json!({"deps": true}));
    assert_ne!(deps["isError"], json!(true), "{deps}");
    assert_eq!(
        text(&deps),
        "unused?   stripe/stripe-php  no reference in code\n"
    );
    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["deps", "--project"])
        .arg(&dir)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    assert_eq!(text(&deps), String::from_utf8_lossy(&cli.stdout));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A helyi statisztika `locate`-találata: `locate`, utána `outline` a lista első fájljára → a `callgraph stats`
/// (ugyanazzal a `CALLGRAPH_STATS_DIR`-rel) „1 of 1” első-találatot mutat. Út a napi fájlba nem kerül.
#[test]
fn locate_hit_rank_is_recorded_in_the_local_stats() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base =
        std::env::temp_dir().join(format!("callgraph-mcp-stats-{}-{id}", std::process::id()));
    let dir = base.join("project");
    let stats = base.join("stats");
    let files = [
        (
            "src/RefundService.php",
            "<?php\nnamespace App;\n\nclass RefundService\n{\n    public function processRefund(int $id): void\n    {\n    }\n}\n",
        ),
        (
            "src/Order.php",
            "<?php\nnamespace App;\n\nclass Order\n{\n    public function paid(): string\n    {\n        return 'refund';\n    }\n}\n",
        ),
    ];
    for (path, body) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    std::fs::create_dir_all(&stats).unwrap();
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start_with(&dir, &[("CALLGRAPH_STATS_DIR", stats.as_os_str())]);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let found = s.call(2, "locate", json!({"terms": ["processRefund"]}));
    // egyetlen találatnál az út abszolút (mint a többi lekérdezésnél); a találat-követés mindkét alakot kezeli
    let body = text(&found).replace('\\', "/");
    assert!(
        body.lines()
            .any(|line| line.starts_with("1. ") && line.contains("src/RefundService.php")),
        "{body}"
    );
    let outline = s.call(3, "outline", json!({"path": "src/RefundService.php"}));
    assert_ne!(outline["isError"], json!(true), "{outline}");
    drop(s);

    let report = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .arg("stats")
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_STATS_DIR", &stats)
        .env_remove("CALLGRAPH_STATS")
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&report.stdout);
    assert!(report.contains(" · 2 calls: mcp 2\n"), "{report}");
    assert!(
        report.contains("first result was the one opened: 1 of 1, top 5: 1 of 1"),
        "{report}"
    );
    // a havi fájl, a munkamenet-állapot és az eseménynapló (`events/`) sem tartalmaz utat vagy nevet
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    for entry in std::fs::read_dir(&stats).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            paths.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else {
            paths.push(path);
        }
    }
    for path in paths {
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            !text.contains('/') && !text.contains("RefundService"),
            "{text}"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// Az indulási token-keret (`tools/list` + `initialize.instructions`): a keret emelése a tulajdonosok jóváhagyását
/// és CHANGELOG-bejegyzést kér (startup token budget). A mért méreteket kiírja (CI-napló), utána ellenőrzi.
#[test]
fn startup_token_budget_does_not_grow() {
    // raising these needs the owners' sign-off and a CHANGELOG note (startup token budget)
    // ~10 422 (2026-12-09, 12 eszköz: bemenet-diéta, `notes` / `projects` nélkül; előtte 13 123, 14 eszköz) + ~3%
    const TOOLS_LIST_MAX_CHARS: usize = 10_750;
    // a kliensek ~2 kB-nál levágják (a profil a végén áll): a repón ~1 670, a keret maga a vágási határ
    const INSTRUCTIONS_MAX_CHARS: usize = 2_000;
    let mut s = Session::start();
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    let init = s.response(1);
    let instructions = init["result"]["instructions"].as_str().unwrap_or_default();
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    s.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let list = s.response(2);
    let tools = serde_json::to_string(&list["result"]["tools"]).unwrap();
    let (tools_len, instructions_len) = (tools.chars().count(), instructions.chars().count());
    eprintln!(
        "startup budget: tools/list {tools_len} chars, instructions {instructions_len} chars"
    );
    assert!(
        tools_len <= TOOLS_LIST_MAX_CHARS,
        "tools/list is {tools_len} chars (max {TOOLS_LIST_MAX_CHARS})"
    );
    assert!(
        instructions_len <= INSTRUCTIONS_MAX_CHARS,
        "instructions are {instructions_len} chars (max {INSTRUCTIONS_MAX_CHARS})"
    );
}

/// A `tools/list` sémái a diéta után: nincs `$schema`, `default: null | false`, `format`, `null`-ág; a leírások és a
/// valódi határok megmaradnak. A kliens kifejezett `null`-ja egy opcionális mezőre ugyanaz, mint a kihagyott mező.
#[test]
fn slim_schemas_and_explicit_null_for_optional_params() {
    let mut s = Session::start();
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    s.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let list = s.response(2);
    let tools = list["result"]["tools"].as_array().unwrap();
    for tool in tools {
        let schema = serde_json::to_string(&tool["inputSchema"]).unwrap();
        for noise in [
            "$schema",
            "\"default\":null",
            "\"default\":false",
            "\"null\"",
            "uint",
            "\"maximum\":255",
        ] {
            assert!(!schema.contains(noise), "{noise}: {tool}");
        }
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        for (name, property) in tool["inputSchema"]["properties"]
            .as_object()
            .into_iter()
            .flatten()
        {
            // a `project` (alias, minden eszközben ugyanaz) csak típus: a neve elmondja
            if name == "project" {
                assert!(property.get("description").is_none(), "{tool}");
                assert_eq!(property["type"], "string", "{tool}");
                continue;
            }
            assert!(
                property["description"].is_string(),
                "{name} has no description: {tool}"
            );
        }
        // a felsorolások és a string | tömb alak helyben állnak: nincs `$defs` tábla és `$ref`, se üres alapérték
        for noise in ["$defs", "$ref", "\"default\":\"\""] {
            assert!(!schema.contains(noise), "{noise}: {tool}");
        }
    }
    let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap();
    // a valódi határ marad; a `format` nevű mező nem séma-kulcsszó
    let depth = &tool("trace")["inputSchema"]["properties"]["depth"];
    assert_eq!(
        (&depth["minimum"], &depth["maximum"]),
        (&json!(1), &json!(8))
    );
    let outline = serde_json::to_string(&tool("outline")["inputSchema"]).unwrap();
    assert!(outline.contains("\"format\":{"), "{outline}");
    assert!(outline.contains("\"unused\""), "{outline}");
    let view = &tool("framework_view")["inputSchema"]["properties"]["view"];
    assert!(
        view["enum"]
            .as_array()
            .is_some_and(|v| v.contains(&json!("events"))),
        "{view}"
    );
    let terms = &tool("locate")["inputSchema"]["properties"]["terms"];
    assert_eq!(terms["anyOf"].as_array().map(Vec::len), Some(2), "{terms}");
    // a `framework_view` a kis `formats` témára mutat, nem a teljes referenciára
    let views = tool("framework_view")["description"].as_str().unwrap();
    assert!(views.contains("{\"topic\": \"formats\"}"), "{views}");
    // a `full` ára a sémában: nem csalogat korlátlan kimenetre
    let full = &tool("outline")["inputSchema"]["properties"]["full"]["description"];
    assert!(full.as_str().is_some_and(|d| d.contains("10k+")), "{full}");
    // az útválasztó mondatok szó szerint
    let description = |name: &str| tool(name)["description"].as_str().unwrap().to_owned();
    assert!(description("locate").starts_with("START HERE: "));
    assert!(description("outline").contains("instead of Read"));
    assert!(description("method_body").contains("instead of Read"));
    // a leírások a mostani képességeket mondják
    let search = tool("search").to_string();
    assert!(search.contains("`uses`: every touch of"), "{search}");
    assert!(!search.contains("(PHP)"), "{search}");
    let trace = tool("trace")["description"].as_str().unwrap();
    assert!(trace.contains("also take `file::method`"), "{trace}");
    assert!(trace.contains("Start here for"), "{trace}");

    // kifejezett `null` minden opcionális mezőre: ugyanaz a szerkezet, mint nélkülük
    let sample = "golden/samples/swift/TodoStore.swift";
    let plain = s.call(3, "outline", json!({"path": sample}));
    assert_ne!(plain["isError"], json!(true), "{plain}");
    let nulls = s.call(
        4,
        "outline",
        json!({"path": sample, "project": null, "format": null, "method": null, "layer": null}),
    );
    assert_ne!(nulls["isError"], json!(true), "{nulls}");
    assert!(!text(&nulls).is_empty(), "{nulls}");
    assert_eq!(text(&nulls).lines().next(), text(&plain).lines().next());
    let traced = s.call(
        5,
        "trace",
        json!({"target": "route::nope", "project": null, "effects": null, "depth": null, "to": null, "budget": null}),
    );
    // eszköz-eredmény (akár „nincs ilyen route”), nem paraméter-hiba
    assert!(traced["content"].is_array(), "{traced}");
    assert!(
        !text(&traced).contains("invalid type"),
        "explicit null was rejected: {traced}"
    );
}

/// A `next` eszköz csak `CALLGRAPH_NEXT=1`-gyel (`callgraph mcp --next`) van a listán.
#[test]
fn next_tool_is_listed_only_when_enabled() {
    let names = |s: &mut Session| -> Vec<String> {
        s.send(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        );
        s.response(1);
        s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        s.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
        s.response(2)["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let mut off = Session::start();
    assert!(!names(&mut off).contains(&"next".to_owned()));
    drop(off);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut on = Session::start_with(dir, &[("CALLGRAPH_NEXT", std::ffi::OsStr::new("1"))]);
    let listed = names(&mut on);
    assert!(listed.contains(&"next".to_owned()));
    assert_eq!(listed.len(), 13);
}

/// A `generate` eszköz alapból nincs a listán (a lista változatlan, lásd fent); `CALLGRAPH_GENERATE=1`-gyel megjelenik,
/// íróként annotált, és működik: `dry` kódot ad, `write` új fájlt hoz létre és egy sort ad vissza.
#[test]
fn generate_tool_appears_only_when_enabled() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-gen-{}-{id}", std::process::id()));
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::write(
        dir.join("composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"app/"}}}"#,
    )
    .unwrap();
    let dir = dir.canonicalize().unwrap();
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}});
    let list = |s: &mut Session| -> Vec<Value> {
        s.send(initialize.clone());
        s.response(1);
        s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        s.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
        s.response(2)["result"]["tools"].as_array().unwrap().clone()
    };

    // alapból: nincs `generate` (és `next` sem): a tizenkét állandó olvasó eszköz, plusz a `projects` (a mappában még
    // nincs kódfájl, vagyis nem projekt: az alias-lista ilyenkor kell)
    let mut off = Session::start_in(&dir);
    let tools = list(&mut off);
    assert_eq!(tools.len(), 13);
    assert!(
        tools
            .iter()
            .all(|t| !["generate", "rename", "undo", "modify"]
                .contains(&t["name"].as_str().unwrap()))
    );
    drop(off);

    let mut on = Session::start_with(&dir, &[("CALLGRAPH_GENERATE", std::ffi::OsStr::new("1"))]);
    let tools = list(&mut on);
    assert_eq!(tools.len(), 17);
    let rename = tools.iter().find(|t| t["name"] == "rename").unwrap();
    assert_eq!(
        rename["annotations"]["readOnlyHint"],
        json!(false),
        "{rename}"
    );
    assert!(
        rename["description"].as_str().unwrap().chars().count() <= 200,
        "{rename}"
    );
    let undo = tools.iter().find(|t| t["name"] == "undo").unwrap();
    assert_eq!(undo["annotations"]["readOnlyHint"], json!(false), "{undo}");
    assert!(
        undo["description"].as_str().unwrap().chars().count() <= 160,
        "{undo}"
    );
    let generate = tools.iter().find(|t| t["name"] == "generate").unwrap();
    let a = &generate["annotations"];
    assert_eq!(
        (
            &a["readOnlyHint"],
            &a["destructiveHint"],
            &a["idempotentHint"],
            &a["openWorldHint"]
        ),
        (&json!(false), &json!(false), &json!(false), &json!(false)),
        "{generate}"
    );
    assert!(
        generate["description"].as_str().unwrap().chars().count() <= 250,
        "{generate}"
    );

    let dry = on.call(
        3,
        "generate",
        json!({"expr": "c:A > +x():void", "dry": true}),
    );
    assert_ne!(dry["isError"], json!(true), "{dry}");
    assert!(text(&dry).contains("class A\n{"), "{dry}");
    let written = on.call(
        4,
        "generate",
        json!({"expr": "c:Pay > +run():int", "write": "app/Pay.php"}),
    );
    assert_ne!(written["isError"], json!(true), "{written}");
    assert!(
        text(&written).starts_with("wrote app/Pay.php ("),
        "{written}"
    );
    assert!(
        std::fs::read_to_string(dir.join("app/Pay.php"))
            .unwrap()
            .contains("namespace App;")
    );
    let again = on.call(
        5,
        "generate",
        json!({"expr": "c:Pay", "write": "app/Pay.php"}),
    );
    assert_eq!(again["isError"], json!(true), "{again}");
    assert!(text(&again).contains("already exists"), "{again}");
    // az `undo` visszaállítja az utolsó módosítást (a mentésből)
    let into = on.call(
        6,
        "generate",
        json!({"expr": "+extra():void", "into": "app/Pay.php::Pay"}),
    );
    assert_ne!(into["isError"], json!(true), "{into}");
    assert!(
        std::fs::read_to_string(dir.join("app/Pay.php"))
            .unwrap()
            .contains("extra")
    );
    let undone = on.call(7, "undo", json!({}));
    assert_ne!(undone["isError"], json!(true), "{undone}");
    assert!(
        text(&undone).starts_with("restored app/Pay.php"),
        "{undone}"
    );
    assert!(
        !std::fs::read_to_string(dir.join("app/Pay.php"))
            .unwrap()
            .contains("extra")
    );

    // `modify`: kapcsos zárójel + idézőjel a tartalomban (a shellen át ez heredoc-gond), automatikus behúzás
    let modify = tools.iter().find(|t| t["name"] == "modify").unwrap();
    assert_eq!(
        modify["annotations"]["readOnlyHint"],
        json!(false),
        "{modify}"
    );
    assert!(
        modify["description"].as_str().unwrap().chars().count() <= 480,
        "{modify}"
    );
    let added = on.call(
        8,
        "modify",
        json!({"file": "app/Pay.php", "edits": "@@ Pay$ >\npublic function label(): string\n{\n    return 'pay';\n}"}),
    );
    assert_ne!(added["isError"], json!(true), "{added}");
    assert!(text(&added).starts_with("modified app/Pay.php@"), "{added}");
    assert!(text(&added).contains("syntax ok"), "{added}");
    let pay = std::fs::read_to_string(dir.join("app/Pay.php")).unwrap();
    assert!(
        pay.contains("    public function label(): string\n    {\n        return 'pay';\n    }\n}"),
        "{pay}"
    );
    // hibás cím: hiba, a fájl változatlan
    let past = on.call(
        9,
        "modify",
        json!({"file": "app/Pay.php", "edits": "@@ 999 = x();"}),
    );
    assert_eq!(past["isError"], json!(true), "{past}");
    assert_eq!(
        std::fs::read_to_string(dir.join("app/Pay.php")).unwrap(),
        pay
    );
    // üres szerkesztés: hiba (nem olvas a stdin-ről — az itt a protokoll-csatorna)
    let empty = on.call(
        10,
        "modify",
        json!({"file": "app/Pay.php", "edits": "  \n"}),
    );
    assert_eq!(empty["isError"], json!(true), "{empty}");
    // a `--`-val kezdődő tartalomsor tartalom marad, és a projekt-gyökér sem vész el
    std::fs::write(dir.join("notes.txt"), "a\nb\n").unwrap();
    let dashes = on.call(
        11,
        "modify",
        json!({"file": "notes.txt", "edits": "@@ 1 =\n--project\n-- x"}),
    );
    assert_ne!(dashes["isError"], json!(true), "{dashes}");
    assert_eq!(
        std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "--project\n-- x\nb\n"
    );
    // több fájl egy hívásban, és a próba nem ír
    let dry = on.call(
        12,
        "modify",
        json!({"edits": "@@ file notes.txt\n@@ $ > c\n@@ file app/Pay.php\n@@ label{} = return 'x';", "dry": true}),
    );
    assert_ne!(dry["isError"], json!(true), "{dry}");
    assert!(text(&dry).contains("would modify notes.txt@"), "{dry}");
    assert!(text(&dry).contains("would modify app/Pay.php@"), "{dry}");
    assert_eq!(
        std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "--project\n-- x\nb\n"
    );
    // az undo a `modify` lépéseit is visszaveszi
    let undone = on.call(13, "undo", json!({}));
    assert_ne!(undone["isError"], json!(true), "{undone}");
    assert_eq!(
        std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
        "a\nb\n"
    );
    let undone = on.call(14, "undo", json!({}));
    assert_ne!(undone["isError"], json!(true), "{undone}");
    assert!(
        !std::fs::read_to_string(dir.join("app/Pay.php"))
            .unwrap()
            .contains("label")
    );

    // a látott verzió: a szerver megjegyzi, mit mutatott; ha a fájl közben máshol megváltozott, a sorszámos
    // szerkesztés nem ír (a régi sorszám rossz helyre mutatna), a metódus-cím viszont továbbra is jó
    let body = on.call(
        15,
        "method_body",
        json!({"path": "app/Pay.php", "method": "run"}),
    );
    assert_ne!(body["isError"], json!(true), "{body}");
    let before = std::fs::read_to_string(dir.join("app/Pay.php")).unwrap();
    let shifted = before.replacen("<?php\n", "<?php\n\n// changed elsewhere\n", 1);
    std::fs::write(dir.join("app/Pay.php"), &shifted).unwrap();
    let stale = on.call(
        16,
        "modify",
        json!({"file": "app/Pay.php", "edits": "@@ 3 = // stale"}),
    );
    assert_eq!(stale["isError"], json!(true), "{stale}");
    assert!(
        text(&stale).contains("changed since you read it"),
        "{stale}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("app/Pay.php")).unwrap(),
        shifted
    );
    let by_name = on.call(
        17,
        "modify",
        json!({"file": "app/Pay.php", "edits": "@@ run{} = return 2;"}),
    );
    assert_ne!(by_name["isError"], json!(true), "{by_name}");
    assert!(
        std::fs::read_to_string(dir.join("app/Pay.php"))
            .unwrap()
            .contains("        return 2;")
    );
    // a `modify` válaszának verziója az új alap: az utána jövő sorszámos szerkesztés ír
    let follow = on.call(
        18,
        "modify",
        json!({"file": "app/Pay.php", "edits": "@@ 3 = // now fine"}),
    );
    assert_ne!(follow["isError"], json!(true), "{follow}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Procedurális PHP-nézet (nyers HTML a PHP-tagek közt): a `__top__` törzse a HTML-sorokat is hozza (CLI és MCP),
/// a `lines` paraméter sávot ad metódus nélkül, a `search` strings módja regexet is ért.
#[test]
fn top_level_body_lines_and_strings_regex_work_on_a_procedural_view() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-top-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let view = "<html>\n<body>\n<h1>Title</h1>\n<?php\n$items = load_items();\nforeach ($items as $it) {\n?>\n<li><?= $it ?></li>\n<?php }\n?>\n<p>footer</p>\n<?php\nfunction helper($a) {\n    return strtoupper($a);\n}\necho helper('x');\n?>\n";
    std::fs::write(dir.join("view.php"), view).unwrap();
    let strings = "<?php\n$a = 'foo one';\n$b = 'bar two';\n$c = 'baz three';\n$d = 'a.b dot';\n$e = '(optional) x';\n$f = 'x foo[1] y';\n";
    std::fs::write(dir.join("strings.php"), strings).unwrap();
    let dir = dir.canonicalize().unwrap();

    // CLI: `<fájl>::__top__ --body`
    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["show", "--body"])
        .arg(format!("{}::__top__", dir.join("view.php").display()))
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_STATS", "0")
        .output()
        .unwrap();
    let cli = String::from_utf8(cli.stdout).unwrap().replace('\\', "/");
    assert!(cli.contains("<file>::__top__"), "{cli}");
    assert!(cli.contains("     3  <h1>Title</h1>\n"), "{cli}");
    assert!(cli.contains("     8  <li><?= $it ?></li>\n"), "{cli}");
    assert!(cli.contains("    11  <p>footer</p>\n"), "{cli}");
    assert!(cli.contains("     5  $items = load_items();\n"), "{cli}");
    assert!(!cli.contains("No such method"), "{cli}");

    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    // MCP: method_body `__top__`
    let top = s.call(
        2,
        "method_body",
        json!({"path": "view.php", "method": "__top__"}),
    );
    assert_ne!(top["isError"], json!(true), "{top}");
    assert!(text(&top).contains("    11  <p>footer</p>"), "{top}");
    assert!(text(&top).contains("     3  <h1>Title</h1>"), "{top}");

    // MCP: `lines` metódus nélkül (sáv, egy sor, nyitott vég)
    let range = s.call(
        3,
        "method_body",
        json!({"path": "view.php", "lines": "2-3"}),
    );
    assert_ne!(range["isError"], json!(true), "{range}");
    assert!(text(&range).contains("     2  <body>"), "{range}");
    assert!(text(&range).contains("     3  <h1>Title</h1>"), "{range}");
    assert!(!text(&range).contains("<html>"), "{range}");
    let one = s.call(4, "method_body", json!({"path": "view.php", "lines": "11"}));
    assert!(text(&one).contains("    11  <p>footer</p>"), "{one}");
    assert!(!text(&one).contains("<h1>"), "{one}");
    let open = s.call(
        5,
        "method_body",
        json!({"path": "view.php", "lines": "16-"}),
    );
    assert!(text(&open).contains("    16  echo helper('x');"), "{open}");
    assert!(text(&open).contains("    17  ?>"), "{open}");
    assert!(!text(&open).contains("<p>footer</p>"), "{open}");
    // sem metódus, sem sáv: hiba
    let none = s.call(6, "method_body", json!({"path": "view.php"}));
    assert_eq!(none["isError"], json!(true), "{none}");

    // strings: a regex-jelzős minta regex (kis-/nagybetű-független), a többi marad részlet
    let search = |s: &mut Session, id: u64, pattern: &str| {
        let result = s.call(
            id,
            "search",
            json!({"kind": "strings", "pattern": pattern, "path": "strings.php"}),
        );
        text(&result).to_owned()
    };
    let both = search(&mut s, 7, "FOO|bar");
    assert!(
        both.contains("\"foo one\"") && both.contains("\"bar two\""),
        "{both}"
    );
    assert!(!both.contains("baz three"), "{both}");
    // a `.` nem jelző: részlet-keresés marad
    let dot = search(&mut s, 8, "a.b");
    assert!(dot.contains("\"a.b dot\""), "{dot}");
    // regex-jelzős minta, ami szó szerint is előfordul: a régi találat megmarad
    let literal = search(&mut s, 9, "(optional)");
    assert!(literal.contains("\"(optional) x\""), "{literal}");
    // érvénytelen regex: szó szerinti keresés + egysoros tipp, nem hiba
    let invalid = search(&mut s, 10, "foo[");
    assert!(invalid.contains("\"x foo[1] y\""), "{invalid}");
    assert!(invalid.contains("not a valid regex"), "{invalid}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `search` `kind: "uses"`: a séma ismeri, és a hívás ugyanazt a szöveget adja, mint a CLI `show --uses`.
#[test]
fn search_uses_kind_is_in_the_schema_and_matches_the_cli() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-uses-{}-{id}", std::process::id()));
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::write(
        dir.join("app/Order.php"),
        "<?php\nclass Order\n{\n    private string $status = 'new';\n    public function cancel() { $this->status = 'x'; }\n}\n",
    )
    .unwrap();
    let dir = dir.canonicalize().unwrap();

    let cli = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["show", "--uses", "Order.status", "--project"])
        .arg(&dir)
        .current_dir(&dir)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_STATS", "0")
        .output()
        .unwrap();
    let cli = String::from_utf8(cli.stdout).unwrap();
    assert!(cli.starts_with("uses Order.status"), "{cli}");

    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    s.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let list = s.response(2);
    let search = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "search")
        .unwrap();
    let schema = serde_json::to_string(&search["inputSchema"]).unwrap();
    assert!(schema.contains("\"uses\""), "{schema}");

    let result = s.call(
        3,
        "search",
        json!({"kind": "uses", "pattern": "Order.status"}),
    );
    assert_ne!(result["isError"], json!(true), "{result}");
    for line in cli.lines() {
        assert!(text(&result).contains(line), "{line}: {result}");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Terepjelentés (1922) 1, 2, 4: a `method_body` sávja metódus nélkül / `__top__`-pal / számként a fájl sorai (Vue-n
/// is); a metóduson kívüli sáv üzenete az eszköz-hívást javasolja; a `query` a `pattern` álneve.
#[test]
fn method_body_line_ranges_and_the_query_alias_work_on_the_first_call() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-lines-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Svc.php"),
        "<?php\nclass Svc\n{\n    public function run()\n    {\n        return 'hello there';\n    }\n\n    // tail one\n    // tail two\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("page.vue"),
        "<script setup>\nconst a = 1;\nconst b = 2;\n</script>\n<template>\n  <div>{{ a }}</div>\n</template>\n",
    )
    .unwrap();
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let calls = [
        json!({"path": "page.vue", "method": "__top__", "lines": "5-6"}),
        json!({"path": "page.vue", "lines": "5-6"}),
        json!({"path": "page.vue", "lines": [5, 6]}),
        json!({"path": "page.vue", "method": "L5-L6"}),
        json!({"path": "page.vue", "range": "5-6"}),
    ];
    for (at, args) in calls.into_iter().enumerate() {
        let result = s.call(2 + at as u64, "method_body", args.clone());
        assert_ne!(result["isError"], json!(true), "{args}: {result}");
        assert!(
            text(&result).contains("     5  <template>"),
            "{args}: {result}"
        );
        assert!(
            text(&result).contains("     6    <div>"),
            "{args}: {result}"
        );
        assert!(!text(&result).contains("const a"), "{args}: {result}");
    }
    let one = s.call(10, "method_body", json!({"path": "Svc.php", "lines": 9}));
    assert!(text(&one).contains("     9      // tail one"), "{one}");
    // `__top__` + sáv a PHP-n: a kért sorok, nem a fájl eleje
    let top = s.call(
        11,
        "method_body",
        json!({"path": "Svc.php", "method": "__top__", "lines": "9-10"}),
    );
    assert!(text(&top).contains("    10      // tail two"), "{top}");
    assert!(!text(&top).contains("<?php"), "{top}");
    // a metóduson kívüli sáv: egy sor, a működő hívással
    let outside = s.call(
        12,
        "method_body",
        json!({"path": "Svc.php", "method": "run", "lines": "9-10"}),
    );
    assert!(
        text(&outside).contains(
            "(lines 9-10 are outside Svc::run (L4-7); for a file range drop the method: method_body {path, lines: \"9-10\"})"
        ),
        "{outside}"
    );
    // sem metódus, sem sáv: egysoros hiba a helyes paraméterrel
    let none = s.call(13, "method_body", json!({"path": "Svc.php"}));
    assert_eq!(none["isError"], json!(true), "{none}");
    assert!(text(&none).contains("'lines'"), "{none}");
    // `query` = `pattern`
    let search = s.call(14, "search", json!({"kind": "strings", "query": "hello"}));
    assert_ne!(search["isError"], json!(true), "{search}");
    assert!(text(&search).contains("hello there"), "{search}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `find_callers` a CLI `callers` parancsával egyezően: az `Osztály.mező` minta a mező-módot adja (írók + hívóik), a
/// `path` + `method` elgépelt úttal pedig a CLI hibáját (`Not found: …`, `Did you mean: …`).
#[test]
fn find_callers_field_pattern_and_mistyped_path_match_the_cli() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-field-{}-{id}", std::process::id()));
    let files = [
        (
            "app/Order.php",
            "<?php\nnamespace App;\nclass Order\n{\n    public string $status = 'new';\n\n    public function markPaid(): void\n    {\n        $this->status = 'paid';\n    }\n}\n",
        ),
        (
            "app/OrderService.php",
            "<?php\nnamespace App;\nclass OrderService\n{\n    public function settle(Order $order): void\n    {\n        $order->markPaid();\n    }\n\n    public function place(Order $order): void\n    {\n        $order->status = 'new';\n        $this->settle($order);\n    }\n}\n",
        ),
    ];
    for (path, body) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&dir)
            .current_dir(&dir)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_STATS", "0")
            .output()
            .unwrap()
    };
    let field = cli(&["callers", "Order.status"]);
    let field = String::from_utf8(field.stdout).unwrap().replace('\\', "/");
    assert!(
        field.starts_with("Order.status  app/Order.php:5\n"),
        "{field}"
    );
    assert!(field.contains("== level 0 — writes (2)"), "{field}");

    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    // `Osztály.mező` (névtérrel is): a CLI mező-módjának sorai
    for (at, pattern) in ["Order.status", "App\\Order.status"]
        .into_iter()
        .enumerate()
    {
        let result = s.call(2 + at as u64, "find_callers", json!({"pattern": pattern}));
        assert_ne!(result["isError"], json!(true), "{result}");
        let body = text(&result).replace('\\', "/");
        for line in field.lines() {
            assert!(body.contains(line), "{pattern}: {line}: {body}");
        }
    }
    // nem mező (az osztálynak nincs ilyen mezője): a minta minta marad
    let other = s.call(4, "find_callers", json!({"pattern": "Order.nope"}));
    assert!(!text(&other).contains("level 0"), "{other}");
    assert!(text(&other).contains("no call target matches"), "{other}");

    // `path` + `method`, elgépelt út: ugyanaz a hiba, mint a CLI-ben
    let wrong = cli(&["callers", "app/OrderServce.php::settle"]);
    assert!(!wrong.status.success());
    let wrong = String::from_utf8(wrong.stderr).unwrap().replace('\\', "/");
    assert!(
        wrong.contains("Did you mean: app/OrderService.php::settle"),
        "{wrong}"
    );
    let mistyped = s.call(
        5,
        "find_callers",
        json!({"path": "app/OrderServce.php", "method": "settle"}),
    );
    assert_eq!(mistyped["isError"], json!(true), "{mistyped}");
    let message = text(&mistyped).replace('\\', "/");
    assert!(
        message.contains("Not found: app/OrderServce.php"),
        "{message}"
    );
    assert!(
        message.contains("Did you mean: app/OrderService.php::settle"),
        "{message}"
    );
    // a jó út változatlanul a definícióhoz horgonyzott keresés
    let anchored = s.call(
        6,
        "find_callers",
        json!({"path": "app/OrderService.php", "method": "settle"}),
    );
    assert_ne!(anchored["isError"], json!(true), "{anchored}");
    assert!(
        text(&anchored).contains("OrderService::place()"),
        "{anchored}"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `notes` és a `projects` csak akkor van a `tools/list`-ben, ha adhat választ: jegyzet nélkül / alias nélkül egy
/// projekt-mappában egyik sincs (indulási token), jegyzettel a `notes`, regisztrált aliasszal vagy nem projekt
/// munkakönyvtárban a `projects` megjelenik.
#[test]
fn notes_and_projects_are_listed_only_when_they_can_answer() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::env::temp_dir().join(format!("callgraph-mcp-list-{}-{id}", std::process::id()));
    let project = base.join("project");
    std::fs::create_dir_all(project.join("app")).unwrap();
    std::fs::write(project.join("composer.json"), "{}").unwrap();
    std::fs::write(
        project.join("app/Order.php"),
        "<?php\nclass Order { public function cancel() {} }\n",
    )
    .unwrap();
    let empty = base.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let names = |s: &mut Session| -> Vec<String> {
        s.send(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        );
        s.response(1);
        s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        s.send(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
        s.response(2)["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let has = |names: &[String], tool: &str| names.iter().any(|name| name == tool);

    // projekt, jegyzet és alias nélkül: egyik sem
    let plain = names(&mut Session::start_in(&project));
    assert!(
        !has(&plain, "notes") && !has(&plain, "projects"),
        "{plain:?}"
    );
    assert_eq!(plain.len(), 12, "{plain:?}");

    // nem projekt munkakönyvtár (pl. Claude Desktop): a `projects` kell az aliasokhoz
    let outside = names(&mut Session::start_in(&empty));
    assert!(
        has(&outside, "projects") && !has(&outside, "notes"),
        "{outside:?}"
    );

    // regisztrált alias: a `projects` a projekt-mappában is ott van
    let registry = base.join("projects.json");
    std::fs::write(
        &registry,
        json!({"shop": project.display().to_string()}).to_string(),
    )
    .unwrap();
    let aliased = names(&mut Session::start_with(
        &project,
        &[("CALLGRAPH_REGISTRY", registry.as_os_str())],
    ));
    assert!(
        has(&aliased, "projects") && !has(&aliased, "notes"),
        "{aliased:?}"
    );

    // jegyzet a projektben: a `notes` megjelenik, és válaszol
    std::fs::create_dir_all(project.join(".callgraph")).unwrap();
    let added = Command::new(env!("CARGO_BIN_EXE_callgraph"))
        .args(["note", "add", "app/Order.php::cancel", "refund first"])
        .current_dir(&project)
        .env("CALLGRAPH_LANG", "en")
        .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
        .output()
        .unwrap();
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let mut noted = Session::start_in(&project);
    let listed = names(&mut noted);
    assert!(
        has(&listed, "notes") && !has(&listed, "projects"),
        "{listed:?}"
    );
    let notes = noted.call(3, "notes", json!({}));
    assert_ne!(notes["isError"], json!(true), "{notes}");
    assert!(text(&notes).contains("refund first"), "{notes}");
    drop(noted);
    let _ = std::fs::remove_dir_all(&base);
}

/// Az `impact` az MCP-n: a szerver stdin-je a protokoll (az olvasó szál zárolva tartja, amíg a következő üzenetre
/// vár), ezért az eszköz nem a CLI-parancson át fut, amely a `--diff -` miatt az stdin-t zárolná — korábban a hívás
/// csak a kliens következő üzenetekor tért vissza. Nem git-mappában azonnal egysoros hibát ad.
#[test]
fn impact_answers_at_once_also_outside_a_git_repository() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("callgraph-mcp-impact-{}-{id}", std::process::id()));
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::write(dir.join("composer.json"), "{}").unwrap();
    std::fs::write(
        dir.join("app/Order.php"),
        "<?php\nclass Order { public function cancel() {} }\n",
    )
    .unwrap();
    let mut s = Session::start_in(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    // a válasznak úgy kell megjönnie, hogy a kliens közben semmit sem küld
    let started = std::time::Instant::now();
    let calls = [
        json!({}),
        json!({"staged": true}),
        json!({"diff": "HEAD~1"}),
    ];
    for (id, arguments) in (10u64..).zip(calls) {
        let result = s.call(id, "impact", arguments);
        // nincs repó (vagy nincs git): egysoros `impact: …` hiba, a „usage:” előtag nélkül
        assert_eq!(result["isError"], json!(true), "{result}");
        let message = text(&result);
        assert!(message.starts_with("impact: "), "{message}");
        assert_eq!(message.lines().count(), 1, "{message}");
    }
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "impact took {:?}",
        started.elapsed()
    );
    // a `-` forrás (stdin) MCP-n nem létezik
    let stdin = s.call(20, "impact", json!({"diff": "-"}));
    assert_eq!(stdin["isError"], json!(true), "{stdin}");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
