//! A hívásgráf oldalfájlja (`calls.bin`): a tárolt gráf pontosan az, amit a tényekből építenénk; változatlan
//! projekten egy új példány (új folyamat) nem épít; szerkesztett / törölt fájl és sérült oldalfájl után csendben
//! újraépül.

use std::fs;
use std::path::PathBuf;

use super::ProjectGraph;
use crate::algo::CallGraph;
use crate::analysis::Analyzer;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("callgraph-calls-{}-{n}-{id}", std::process::id()));
        fs::create_dir_all(path.join(".callgraph")).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn store(&self) -> PathBuf {
        self.0.join(".callgraph")
    }

    fn side(&self) -> PathBuf {
        self.store().join("calls.bin")
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const REPO: &str = "<?php\nnamespace App;\n\nclass Repo\n{\n    public function find(int $id): array\n    {\n        return [];\n    }\n}\n";
const LOOKUP: &str = "<?php\nnamespace App;\n\nclass Lookup\n{\n    private Repo $repo;\n\n    public function run(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n}\n";
const LOOKUP_EDITED: &str = "<?php\nnamespace App;\n\nclass Lookup\n{\n    private Repo $repo;\n\n    public function run(int $id): array\n    {\n        return $this->repo->find($id);\n    }\n\n    public function again(int $id): array\n    {\n        return $this->run($id);\n    }\n}\n";

/// A gráf összevethető alakja: csomópontonként a definíció adatai, a hívottak és a hívók.
fn shape(graph: &CallGraph) -> Vec<String> {
    graph
        .ids()
        .map(|id| {
            let node = graph.node(id);
            let callees: Vec<String> = graph
                .callees(id)
                .iter()
                .map(|edge| {
                    format!(
                        "{}@{:?}/{:?}/{}",
                        graph.node(edge.to).name,
                        edge.call_site,
                        edge.certainty,
                        edge.category
                    )
                })
                .collect();
            let callers: Vec<String> = graph
                .callers(id)
                .map(|(from, edge)| format!("{}@{:?}", graph.node(from).name, edge.call_site))
                .collect();
            format!(
                "{:?} {} {:?} {} L{}-{} flags {} cat {} -> [{}] <- [{}]",
                node.kind,
                graph.node_file(id),
                node.container,
                node.name,
                node.line,
                node.end_line,
                node.flags,
                node.category,
                callees.join(", "),
                callers.join(", ")
            )
        })
        .collect()
}

/// Új példány (mint egy új folyamat): teljes frissítés, a hívásgráf alakja és az építések száma.
fn graph_of(dir: &TempDir, files: &[PathBuf]) -> (Vec<String>, usize) {
    let analyzer = Analyzer::with_defaults();
    let mut graph = ProjectGraph::open(dir.store());
    graph.refresh(files, true, &analyzer).unwrap();
    let found = shape(graph.call_graph(&analyzer).unwrap());
    graph.save().unwrap();
    (found, graph.stats().graph_builds)
}

#[test]
fn the_stored_call_graph_equals_the_rebuilt_one_and_is_not_built_twice() {
    let dir = TempDir::new();
    let files = vec![dir.write("Repo.php", REPO), dir.write("Lookup.php", LOOKUP)];
    let analyzer = Analyzer::with_defaults();
    let mut first = ProjectGraph::open(dir.store());
    first.refresh(&files, true, &analyzer).unwrap();
    let built = shape(first.call_graph(&analyzer).unwrap());
    assert_eq!(first.stats().graph_builds, 1);
    assert!(
        built
            .iter()
            .any(|line| line.contains(" run ") && line.contains("-> [find@")),
        "{built:#?}"
    );
    // ugyanabban a folyamatban, változatlan tényeknél: a kész gráf marad
    first.call_graph(&analyzer).unwrap();
    assert_eq!(first.stats().graph_builds, 1);
    first.save().unwrap();
    assert!(dir.side().exists());
    // új példány: az oldalfájlból, építés nélkül — és pontosan ugyanaz a gráf
    let (loaded, builds) = graph_of(&dir, &files);
    assert_eq!(builds, 0);
    assert_eq!(loaded, built);
    // az oldalfájl nélkül újraépítve is ugyanaz
    fs::remove_file(dir.side()).unwrap();
    let (rebuilt, builds) = graph_of(&dir, &files);
    assert_eq!(builds, 1);
    assert_eq!(rebuilt, built);
}

#[test]
fn an_edit_or_a_removed_file_makes_the_stored_call_graph_stale() {
    let dir = TempDir::new();
    let mut files = vec![dir.write("Repo.php", REPO), dir.write("Lookup.php", LOOKUP)];
    let (before, builds) = graph_of(&dir, &files);
    assert_eq!(builds, 1);
    // szerkesztés (más méret → más bélyeg): a régi oldalfájl generációja nem egyezik
    dir.write("Lookup.php", LOOKUP_EDITED);
    let (edited, builds) = graph_of(&dir, &files);
    assert_eq!(builds, 1);
    assert_ne!(edited, before);
    assert!(
        edited.iter().any(|line| line.contains(" again ")),
        "{edited:#?}"
    );
    // és az új állapot már tárolt
    assert_eq!(graph_of(&dir, &files), (edited.clone(), 0));
    // törölt fájl: más fájlkészlet → újraépül
    fs::remove_file(files.pop().unwrap()).unwrap();
    let (removed, builds) = graph_of(&dir, &files);
    assert_eq!(builds, 1);
    assert!(
        !removed.iter().any(|line| line.contains(" again ")),
        "{removed:#?}"
    );
}

#[test]
fn a_change_within_the_process_replaces_the_graph() {
    let dir = TempDir::new();
    let files = vec![dir.write("Repo.php", REPO), dir.write("Lookup.php", LOOKUP)];
    let analyzer = Analyzer::with_defaults();
    let mut graph = ProjectGraph::open(dir.store());
    graph.refresh(&files, true, &analyzer).unwrap();
    let before = shape(graph.call_graph(&analyzer).unwrap());
    // a hosszan futó folyamatban (MCP) egy szerkesztés: a következő frissítés után új gráf
    dir.write("Lookup.php", LOOKUP_EDITED);
    graph.refresh(&files, true, &analyzer).unwrap();
    let after = shape(graph.call_graph(&analyzer).unwrap());
    assert_ne!(after, before);
    assert_eq!(graph.stats().graph_builds, 2);
    // a hívó-index a hívásgráftól függetlenül, igény szerint épül
    graph.ensure_callers(&analyzer).unwrap();
    let callers = graph.caller_index().callers("Repo::find", 1).unwrap();
    assert_eq!(callers.len(), 1, "{callers:?}");
}

#[test]
fn a_prefetched_side_file_is_used_only_for_its_generation() {
    let dir = TempDir::new();
    let files = vec![dir.write("Repo.php", REPO), dir.write("Lookup.php", LOOKUP)];
    let (expected, _) = graph_of(&dir, &files);
    let analyzer = Analyzer::with_defaults();
    // az előre-olvasás a frissítés előtt indul (a generáció akkor még nem ismert); egyezésnél nincs építés
    let mut warm = ProjectGraph::open(dir.store());
    warm.prefetch_call_graph();
    warm.refresh(&files, true, &analyzer).unwrap();
    assert_eq!(shape(warm.call_graph(&analyzer).unwrap()), expected);
    assert_eq!(warm.stats().graph_builds, 0);
    // szerkesztés után az előre-olvasott (régi generációjú) gráf nem használható: újraépül
    dir.write("Lookup.php", LOOKUP_EDITED);
    let mut stale = ProjectGraph::open(dir.store());
    stale.prefetch_call_graph();
    stale.refresh(&files, true, &analyzer).unwrap();
    let rebuilt = shape(stale.call_graph(&analyzer).unwrap());
    assert_eq!(stale.stats().graph_builds, 1);
    assert!(
        rebuilt.iter().any(|line| line.contains(" again ")),
        "{rebuilt:#?}"
    );
    // oldalfájl nélkül az előre-olvasás üres: építés
    fs::remove_file(dir.side()).unwrap();
    let mut cold = ProjectGraph::open(dir.store());
    cold.prefetch_call_graph();
    cold.refresh(&files, true, &analyzer).unwrap();
    assert_eq!(shape(cold.call_graph(&analyzer).unwrap()), rebuilt);
    assert_eq!(cold.stats().graph_builds, 1);
}

#[test]
fn a_corrupt_or_foreign_side_file_is_rebuilt_silently() {
    let dir = TempDir::new();
    let files = vec![dir.write("Repo.php", REPO), dir.write("Lookup.php", LOOKUP)];
    let (expected, _) = graph_of(&dir, &files);
    let good = fs::read(dir.side()).unwrap();
    assert!(good.starts_with(b"CGS1"));
    let mut flipped = good.clone();
    let last = flipped.len() - 1;
    flipped[last] ^= 0x5a;
    let broken: [&[u8]; 4] = [
        b"garbage",
        b"CGB1\x05\x00\x00\x00garbage",
        &good[..good.len() / 2],
        &flipped,
    ];
    for bytes in broken {
        fs::write(dir.side(), bytes).unwrap();
        let (found, builds) = graph_of(&dir, &files);
        assert_eq!(builds, 1);
        assert_eq!(found, expected);
        // az újraépítés a fájlt is helyreállította: a következő példány már nem épít
        assert!(fs::read(dir.side()).unwrap().starts_with(b"CGS1"));
        assert_eq!(graph_of(&dir, &files).1, 0);
    }
}
