//! A `--grep` / `--depth` / `callers` kimenete: a gyökér egyszer, utána relatív utak; a hívás forrássora a hívó
//! mellett; és az interfészen át hívott metódus (`via <Interfész>`).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct Project(PathBuf);

impl Project {
    /// Egy kis PHP-projekt: interfész, implementáció, és egy controller, amely egyszer az interfészen,
    /// egyszer a konkrét osztályon át hívja a `getPlayables`-t.
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("callgraph-grep-{id}-{}-{}", std::process::id(), {
                static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            }));
        let files = [
            (
                "src/Resolver.php",
                "<?php\nnamespace App\\Contracts;\n\ninterface Resolver\n{\n    public function getPlayables(int $id): array;\n}\n",
            ),
            (
                "src/Repo.php",
                "<?php\nnamespace App\\Services;\n\nclass Repo\n{\n    public function find(int $id): array\n    {\n        return [];\n    }\n}\n",
            ),
            (
                "src/PlaylistResolver.php",
                "<?php\nnamespace App\\Services;\n\nuse App\\Contracts\\Resolver;\n\nclass PlaylistResolver implements Resolver\n{\n    private Repo $repo;\n\n    public function getPlayables(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n",
            ),
            (
                "src/Controller.php",
                "<?php\nnamespace App\\Http;\n\nuse App\\Contracts\\Resolver;\nuse App\\Services\\PlaylistResolver;\n\nclass Controller\n{\n    private Resolver $resolver;\n    private PlaylistResolver $playlists;\n\n    public function index(int $id): array\n    {\n        return $this->resolver->getPlayables($id);\n    }\n\n    public function direct(int $id): array\n    {\n        $items   =   $this->playlists->getPlayables(   $id   );\n        return $items;\n    }\n}\n",
            ),
        ];
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        Self(root.canonicalize().unwrap())
    }

    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_callgraph"))
            .args(args)
            .arg("--project")
            .arg(&self.0)
            .env("CALLGRAPH_LANG", "en")
            .output()
            .expect("callgraph runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// A kiírt gyökér: Windowson a `\\?\` előtag nélkül (ahogy a callgraph is kiírja).
    fn root(&self) -> String {
        let root = self.0.to_string_lossy().into_owned();
        match root.strip_prefix(r"\\?\") {
            Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_owned(),
            _ => root,
        }
    }
}

/// `src/a/B.php` a platform elválasztójával (Windowson `src\a\B.php`).
fn sep(path: &str) -> String {
    path.replace('/', std::path::MAIN_SEPARATOR_STR)
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn grep_prints_root_once_and_relative_paths() {
    let project = Project::new();
    let out = project.run(&["show", "src", "--grep", "getPlayables|Repo::find"]);
    let root = project.root();
    assert_eq!(
        out.lines().next(),
        Some(format!("root: {root}").as_str()),
        "{out}"
    );
    assert_eq!(out.matches(root.as_str()).count(), 1, "{out}");
    // mappára kérve találatonként egy sor: út, hívó, sor, a cél rövid néven (a fájl importálja / saját névtere)
    assert!(
        out.contains(&format!(
            "{}: Controller::index()  L14  ← Resolver::getPlayables │ ",
            sep("src/Controller.php")
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "{}: PlaylistResolver::getPlayables()  L12  ← Repo::find │ ",
            sep("src/PlaylistResolver.php")
        )),
        "{out}"
    );
    assert!(!out.contains("FILE  "), "{out}");
    // `--full`: a régi outline-alak
    let full = project.run(&["show", "src", "--grep", "getPlayables|Repo::find", "--full"]);
    assert!(
        full.contains(&format!(
            "FILE  {}  NS:App\\Http",
            sep("src/Controller.php")
        )),
        "{full}"
    );
    assert!(
        full.contains(&format!("FILE  {}", sep("src/PlaylistResolver.php"))),
        "{full}"
    );
    assert!(!full.contains("\ndef "), "{full}");
}

#[test]
fn directory_grep_lists_the_definition_of_each_resolved_target() {
    let project = Project::new();
    let out = project.run(&["show", "src", "--grep", "getPlayables|Repo::find"]);
    // a hívott definíciók a találatok előtt: `def fájl:sor Osztály::metódus(paraméterek): típus`
    for def in [
        format!("def {}:6 Repo::find(int $id): array\n", sep("src/Repo.php")),
        format!(
            "def {}:6 Resolver::getPlayables(int $id): array\n",
            sep("src/Resolver.php")
        ),
        format!(
            "def {}:10 PlaylistResolver::getPlayables(int $id): array\n",
            sep("src/PlaylistResolver.php")
        ),
    ] {
        assert!(out.contains(&def), "{def}\n{out}");
    }
    let first_hit = out
        .find(": Controller::")
        .unwrap_or_else(|| panic!("{out}"));
    let last_def = out.rfind("\ndef ").unwrap_or_else(|| panic!("{out}"));
    assert!(last_def < first_hit, "{out}");
    // egy fájlra kérve marad az outline, `def` sorok nélkül
    let file = project.run(&["show", "src/Controller.php", "--grep", "getPlayables"]);
    assert!(file.starts_with("FILE  "), "{file}");
    assert!(!file.contains("def "), "{file}");
}

#[test]
fn single_path_output_is_relative_without_root_line() {
    let project = Project::new();
    let out = project.run(&["show", "src/Controller.php"]);
    let root = project.root();
    assert!(!out.starts_with("root: "), "{out}");
    assert!(
        out.starts_with(&format!("FILE  {}", sep("src/Controller.php"))),
        "{out}"
    );
    assert!(!out.contains(root.as_str()), "{out}");
}

#[test]
fn grep_shows_the_trimmed_call_line_next_to_each_caller() {
    let project = Project::new();
    let out = project.run(&["show", "src", "--grep", "getPlayables"]);
    assert!(
        out.contains(
            "  L19  ← PlaylistResolver::getPlayables │ $items = $this->playlists->getPlayables( $id );\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "  L14  ← Resolver::getPlayables │ return $this->resolver->getPlayables($id);\n"
        ),
        "{out}"
    );
    // `--full`: az outline-alak, a hívás sora a hívó metódus alatt
    let full = project.run(&["show", "src", "--grep", "getPlayables", "--full"]);
    assert!(
        full.contains("    L19 │ $items = $this->playlists->getPlayables( $id );\n"),
        "{full}"
    );
    assert!(
        full.contains("    L14 │ return $this->resolver->getPlayables($id);\n"),
        "{full}"
    );
}

#[test]
fn concrete_method_search_finds_calls_through_the_interface() {
    let project = Project::new();
    let out = project.run(&[
        "show",
        "src",
        "--grep",
        "PlaylistResolver::getPlayables",
        "--full",
    ]);
    assert!(
        out.contains("  index()  L12-15\n"),
        "the interface-typed caller is missing:\n{out}"
    );
    assert!(
        out.contains("    L14 via Resolver │ return $this->resolver->getPlayables($id);\n"),
        "{out}"
    );
    assert!(out.contains("    L19 │ $items"), "{out}");
}

#[test]
fn depth_lists_call_lines_and_follows_the_interface_upwards() {
    let project = Project::new();
    let out = project.run(&["show", "src", "--grep", "Repo::find", "--depth", "2"]);
    let root = project.root();
    assert!(out.starts_with(&format!("root: {root}\n")), "{out}");
    assert!(
        out.contains(&format!("  {}  PlaylistResolver::getPlayables()  L10-13\n    L12 │ return $this->repo->find($id);\n", sep("src/PlaylistResolver.php"))),
        "{out}"
    );
    // 2. szint: a controller a Resolver interfészen át hívja a PlaylistResolver::getPlayables-t
    assert!(
        out.contains(&format!("  {}  Controller::index()  L12-15  ← App\\Contracts\\Resolver::getPlayables\n    L14 via Resolver │ return $this->resolver->getPlayables($id);\n", sep("src/Controller.php"))),
        "{out}"
    );
    assert!(
        out.contains(&format!("  {}  Controller::direct()  L17-21  ← App\\Services\\PlaylistResolver::getPlayables\n    L19 │ $items", sep("src/Controller.php"))),
        "{out}"
    );
}

#[test]
fn callers_jsonl_marks_interface_matches() {
    let project = Project::new();
    let out = project.run(&[
        "callers",
        "PlaylistResolver::getPlayables",
        "--format",
        "json",
    ]);
    let rows: Vec<serde_json::Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let index = rows
        .iter()
        .find(|row| row["caller"] == "index")
        .unwrap_or_else(|| panic!("{out}"));
    assert_eq!(index["via"], "Resolver");
    let direct = rows.iter().find(|row| row["caller"] == "direct").unwrap();
    assert!(direct.get("via").is_none(), "{out}");
}

#[test]
fn depth_searches_the_whole_project_from_level_two() {
    let project = Project::new();
    // csak a src/Services/ a lekérdezés; a 2. szintű hívó a projekt egy másik mappájában (src/Http/) van
    let files = [
        (
            "src/Services/Lookup.php",
            "<?php\nnamespace App\\Services;\n\nclass Lookup\n{\n    private Repo $repo;\n\n    public function run(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n",
        ),
        (
            "src/Http/Admin.php",
            "<?php\nnamespace App\\Http;\n\nuse App\\Services\\Lookup;\n\nclass Admin\n{\n    private Lookup $lookup;\n\n    public function show(int $id): array\n    {\n        return $this->lookup->run($id);\n    }\n}\n",
        ),
    ];
    for (path, text) in files {
        let path = project.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let out = project.run(&[
        "show",
        "src/Services",
        "--grep",
        "Repo::find",
        "--depth",
        "2",
    ]);
    assert!(
        out.contains(&format!(
            "  {}  Lookup::run()  L8-11\n",
            sep("src/Services/Lookup.php")
        )),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "  {}  Admin::show()  L10-13  ← App\\Services\\Lookup::run\n",
            sep("src/Http/Admin.php")
        )),
        "{out}"
    );
}

/// Egy hívó metódus: két azonos sorú hívás (összevonandó) és még négy különböző — a 3 soros korláthoz.
fn write_many(project: &Project) {
    fs::write(
        project.0.join("src/Many.php"),
        "<?php\nnamespace App\\Services;\n\nclass Many\n{\n    private Repo $repo;\n\n    public function run(int $id): array\n    {\n        $this->repo->find($id);\n        $this->repo->find(1);\n        $this->repo->find($id);\n        $this->repo->find(2);\n        $this->repo->find(3);\n        $this->repo->find(4);\n        return [];\n    }\n}\n",
    )
    .unwrap();
}

#[test]
fn grep_merges_identical_call_lines_and_caps_them_per_caller() {
    let project = Project::new();
    write_many(&project);
    let out = project.run(&["show", "src/Many.php", "--grep", "Repo::find"]);
    assert!(out.contains("  run()  L8-17\n"), "{out}");
    assert!(
        out.contains(concat!(
            "    L10, L12 │ $this->repo->find($id);\n",
            "    L11 │ $this->repo->find(1);\n",
            "    L13 │ $this->repo->find(2);\n",
            "    … +2 more: L14, L15\n",
        )),
        "{out}"
    );
    assert!(!out.contains("L14 │"), "{out}");
}

#[test]
fn grep_fallback_merges_and_caps_call_lines_too() {
    let project = Project::new();
    write_many(&project);
    let out = project.run(&[
        "show",
        "src/Many.php",
        "--grep",
        "Repo::find",
        "CALLGRAPH_OUT_LIMIT=6",
    ]);
    let file = sep("src/Many.php");
    let expected = format!(
        "← App\\Services\\Repo::find\n\
         {file}\n\
         \x20 Many::run  L10, L12 │ $this->repo->find($id);\n\
         \x20 Many::run  L11 │ $this->repo->find(1);\n\
         \x20 Many::run  L13 │ $this->repo->find(2);\n\
         \x20 Many::run  … +2 more: L14, L15\n"
    );
    assert!(out.contains("1 line per call instead"), "{out}");
    assert!(out.contains(&expected), "{out}");
}

#[test]
fn depth_level_one_merges_identical_call_lines() {
    let project = Project::new();
    write_many(&project);
    let out = project.run(&["show", "src", "--grep", "Repo::find", "--depth", "2"]);
    assert!(
        out.contains(&format!(
            "  {}  Many::run()  L8-17\n    L10, L12 │ $this->repo->find($id);\n    L11 │ $this->repo->find(1);\n    L13 │ $this->repo->find(2);\n    … +2 more: L14, L15\n",
            sep("src/Many.php")
        )),
        "{out}"
    );
}

#[test]
fn compact_without_depth_prints_one_line_per_hit() {
    let project = Project::new();
    write_many(&project);
    // egyetlen cél: a `← cél` egyszer, utána találatonként egy sor az úttal; az azonos sorok összevonva, levágás nélkül
    let plain = project.run(&["show", "src/Many.php", "--grep", "Repo::find"]);
    let out = project.run(&["show", "src/Many.php", "--grep", "Repo::find", "--compact"]);
    let file = sep("src/Many.php");
    let expected = format!(
        "← App\\Services\\Repo::find\n\
         {file}: Many::run()  L10, L12 │ $this->repo->find($id);\n\
         \x20 L11 │ $this->repo->find(1);\n\
         \x20 L13 │ $this->repo->find(2);\n\
         \x20 L14 │ $this->repo->find(3);\n\
         \x20 L15 │ $this->repo->find(4);\n"
    );
    assert!(out.contains(&expected), "{out}");
    assert!(!out.contains("FILE  "), "{out}");
    // a kapcsoló nélküli kimenet változatlan (outline)
    assert!(
        plain.contains("FILE  ") && plain.contains("  run()  L8-17\n"),
        "{plain}"
    );
    assert!(out.len() < plain.len(), "{out}\n---\n{plain}");
}

#[test]
fn compact_without_depth_keeps_the_target_and_the_via_mark() {
    let project = Project::new();
    let out = project.run(&[
        "show",
        "src",
        "--grep",
        "PlaylistResolver::getPlayables",
        "--compact",
    ]);
    let file = sep("src/Controller.php");
    // találatonként egy sor a hívóval és a hívás sorával; a cél (`← cél`) és az interfészen át a `via` megmarad
    assert!(out.contains("← "), "{out}");
    let index = out
        .lines()
        .find(|line| line.starts_with(&format!("{file}: Controller::index()  L14")))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        index.ends_with(" via Resolver │ return $this->resolver->getPlayables($id);"),
        "{out}"
    );
    let direct = out
        .lines()
        .find(|line| line.starts_with(&format!("{file}: Controller::direct()  L19")))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        direct.ends_with(" │ $items = $this->playlists->getPlayables( $id );"),
        "{out}"
    );
    assert!(!out.contains("FILE  "), "{out}");
}

#[test]
fn directory_grep_lists_the_trait_and_the_private_definition() {
    let project = Project::new();
    let files = [
        (
            "src/Totals/HasTotals.php",
            "<?php\nnamespace App\\Totals;\n\ntrait HasTotals\n{\n    public function recalc(int $x): int\n    {\n        return $x;\n    }\n}\n",
        ),
        (
            "src/Totals/Order.php",
            "<?php\nnamespace App\\Totals;\n\nclass Order\n{\n    use HasTotals;\n\n    public function save(): void\n    {\n        $this->recalc(1);\n    }\n}\n",
        ),
        (
            "src/Totals/Invoice.php",
            "<?php\nnamespace App\\Totals;\n\nclass Invoice\n{\n    public function run(Order $o): void\n    {\n        $this->recalc(2);\n        $o->recalc(3);\n    }\n\n    private function recalc(int $y): int\n    {\n        return $y;\n    }\n}\n",
        ),
    ];
    for (path, text) in files {
        let path = project.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let out = project.run(&["show", "src/Totals", "--grep", "recalc"]);
    // a trait definíciója (`$this->recalc()` a trait-et használó osztályban, és a feloldott `Order::recalc`) egyszer
    let in_trait = format!(
        "def {}:6 HasTotals::recalc(int $x): int\n",
        sep("src/Totals/HasTotals.php")
    );
    assert_eq!(out.matches(&in_trait).count(), 1, "{out}");
    // a privát metódus a saját osztályából hívva
    let private = format!(
        "def {}:12 Invoice::recalc(int $y): int\n",
        sep("src/Totals/Invoice.php")
    );
    assert_eq!(out.matches(&private).count(), 1, "{out}");
    assert_eq!(out.matches("\ndef ").count(), 2, "{out}");
}
