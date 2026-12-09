//! Meleg MCP-index: a hosszan futó szerverben az ismételt, projekt-szintű lekérdezés változatlan projekten nem járja
//! be a fájlfát (`CALLGRAPH_TIMING=1`: `timing warm hit` a stderr-en), a változást pedig a fájlfigyelő hozza be.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr: Arc<Mutex<String>>,
}

impl Session {
    fn start(dir: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .arg("mcp")
            .current_dir(dir)
            .env("CALLGRAPH_LANG", "en")
            .env("CALLGRAPH_REGISTRY", "/nonexistent/projects.json")
            .env("CALLGRAPH_TIMING", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("callgraph mcp starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        // a stderr külön szálon gyűlik, hogy a cső sosem telik meg
        let stderr = Arc::new(Mutex::new(String::new()));
        let mut pipe = child.stderr.take().unwrap();
        let sink = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock()
                    .unwrap()
                    .push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        });
        Self {
            child,
            stdin,
            stdout,
            stderr,
        }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{message}").unwrap();
        self.stdin.flush().unwrap();
    }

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

    fn call(&mut self, id: u64, name: &str, arguments: Value) -> String {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}}));
        let result = self.response(id)["result"].clone();
        assert_ne!(result["isError"], json!(true), "{result}");
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    fn stderr(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    /// Megvárja, hogy a stderr tartalmazza a szöveget (legfeljebb 10 s).
    fn wait_for_stderr(&self, needle: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.stderr().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const LOOKUP: &str = "<?php\nnamespace App;\n\nclass Lookup\n{\n    private Repo $repo;\n\n    public function run(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n";
const LOOKUP_EDITED: &str = "<?php\nnamespace App;\n\nclass Lookup\n{\n    private Repo $repo;\n\n    public function run(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n\n    public function again(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n";
const EXTRA: &str = "<?php\nnamespace App;\n\nclass Extra\n{\n    private Repo $repo;\n\n    public function go(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n";
const REPO: &str = "<?php\nnamespace App;\n\nclass Repo\n{\n    public function find(int $id): array\n    {\n        return [];\n    }\n}\n";

#[test]
fn a_repeated_project_wide_query_is_a_warm_hit_and_edits_arrive_through_the_watcher() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-warm-{}-{id}", std::process::id()));
    for (path, body) in [("src/Repo.php", REPO), ("src/Lookup.php", LOOKUP)] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let args = json!({"pattern": "Repo::find", "depth": 2});
    let first = s.call(2, "find_callers", args.clone());
    assert!(first.contains("Lookup::run()"), "{first}");
    assert!(!first.contains("Lookup::again()"), "{first}");
    // a figyelő a háttérben indul: a második hívás már építi a bejárás-gyorsítótárat, a harmadik találat
    std::thread::sleep(Duration::from_millis(800));
    let second = s.call(3, "find_callers", args.clone());
    assert_eq!(first, second);
    let third = s.call(4, "find_callers", args.clone());
    assert_eq!(first, third);
    assert!(
        s.wait_for_stderr("timing warm hit"),
        "no warm hit: {}",
        s.stderr()
    );

    // szerkesztés, azonnali lekérdezés (várakozás nélkül): az ismert fájlok bélyege ellenőrzött, a változás
    // a figyelő késésétől függetlenül látszik
    std::fs::write(dir.join("src/Lookup.php"), LOOKUP_EDITED).unwrap();
    let edited = s.call(5, "find_callers", args.clone());
    assert!(edited.contains("Lookup::again()"), "{edited}");

    // új fájl, azonnali lekérdezés (várakozás nélkül): a bejárt mappa mtime-ja elárulja, a figyelőtől függetlenül
    std::fs::write(dir.join("src/Extra.php"), EXTRA).unwrap();
    let created = s.call(6, "find_callers", args.clone());
    assert!(created.contains("Extra::go()"), "{created}");

    // és egy törölt fájl is azonnal eltűnik
    std::fs::remove_file(dir.join("src/Extra.php")).unwrap();
    let removed = s.call(7, "find_callers", args.clone());
    assert!(!removed.contains("Extra::go()"), "{removed}");

    // a mappa-mtime megbízhatóvá válása után újra találat (a változatlan projekten)
    std::thread::sleep(Duration::from_millis(400));
    s.call(8, "find_callers", args.clone());
    let before = s.stderr().matches("timing warm hit stat").count();
    let again = s.call(9, "find_callers", args);
    assert_eq!(removed, again);
    assert!(s.stderr().matches("timing warm hit stat").count() > before);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

impl Session {
    /// Megvárja, hogy a stderr-en `calls` darab befejezett hívás (`timing mcp_call`) sora legyen: addigra a hívások
    /// minden korábbi mérő-sora is megérkezett. A stderr akkori tartalma.
    fn stderr_after(&self, calls: usize) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let seen = self.stderr();
            if seen.matches("timing mcp_call ").count() >= calls || Instant::now() >= deadline {
                return seen;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Hányszor épült / töltődött a hívásgráf, számolódott az `arch` jelentés és a PageRank (a mérő-sorokból).
fn computed(stderr: &str) -> (usize, usize, usize) {
    (
        stderr.matches("timing call_graph ").count(),
        stderr.matches("timing arch ").count(),
        stderr.matches("timing pagerank ").count(),
    )
}

#[test]
fn a_repeated_graph_view_does_not_recompute_until_a_file_changes() {
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "callgraph-mcp-graphview-{}-{id}",
        std::process::id()
    ));
    for (path, body) in [("src/Repo.php", REPO), ("src/Lookup.php", LOOKUP)] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let mut s = Session::start(&dir);
    s.send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": {"name": "test", "version": "0"}}}),
    );
    s.response(1);
    s.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let arch = json!({"path": ".", "format": "arch"});
    let hotspots = json!({"path": ".", "format": "hotspots"});
    // első hívások: a hívásgráf egyszer jön létre (a két nézet közös), az `arch` és a PageRank egyszer számolódik
    let first_arch = s.call(2, "outline", arch.clone());
    assert!(first_arch.contains("cycles"), "{first_arch}");
    let first_hot = s.call(3, "outline", hotspots.clone());
    assert!(first_hot.contains("Repo::find"), "{first_hot}");
    assert!(!first_hot.contains("Lookup::again"), "{first_hot}");
    assert_eq!(computed(&s.stderr_after(2)), (1, 1, 1));
    // ismétlés változatlan projekten: ugyanaz a válasz, semmi sem számolódik újra
    assert_eq!(s.call(4, "outline", arch.clone()), first_arch);
    assert_eq!(s.call(5, "outline", hotspots.clone()), first_hot);
    assert_eq!(s.call(6, "outline", arch.clone()), first_arch);
    assert_eq!(computed(&s.stderr_after(5)), (1, 1, 1));
    // szerkesztés: a következő hívás új gráfot kap, és újraszámol (a régi megjegyzett eredmény nem marad)
    std::fs::write(dir.join("src/Lookup.php"), LOOKUP_EDITED).unwrap();
    let edited_hot = s.call(7, "outline", hotspots);
    assert!(edited_hot.contains("Lookup::again"), "{edited_hot}");
    s.call(8, "outline", arch);
    assert_eq!(computed(&s.stderr_after(7)), (2, 2, 2));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
