//! A `coverage` nézet gráf-alapú része: a lekérdezett fájlok metódusai, amelyeket egy teszt sem ér el a
//! hívásgráfban (sem közvetlenül, sem tranzitívan) — fájlonként egy sor, a fontosság (a nem tesztelt metódusok
//! hívóinak száma) szerint rendezve: `app/Services/OrderService.php  untested 3/14: cancelAll L55, warm L80, legacyTotal L97?`.
//! A `?`: csak név szerinti találgatás élén át érhető el egy tesztből (nem biztosan tesztelt).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use crate::algo::project::Project;
use crate::algo::{FLAG_SYNTHETIC, FLAG_TEST, Node, NodeId};
use crate::i18n::Lang;
use crate::impact::test_reach::{Reach, is_test_node, reached_from_tests};
use crate::locate::rank::is_test_path;

/// Legfeljebb ennyi fájl-sor.
const MAX_FILES: usize = 30;
/// Egy fájl-sorban legfeljebb ennyi név, utána `+N`.
const MAX_NAMES: usize = 8;

/// A konstruktort a DI / `new` hívja, a gráfban ritkán van éle: a lefedettséget csak zajosítaná.
fn is_constructor(name: &str) -> bool {
    matches!(
        name,
        "__construct" | "__init__" | "constructor" | "init" | "new"
    )
}

/// Absztrakt / interfész-metódus-e (a `FLAG_ABSTRACT` = 1 jelző a `src/algo/graph.rs`-ben; nincs újra-exportálva):
/// törzse nincs, a lefedettsége a megvalósításé.
fn graph_abstract(info: &Node) -> bool {
    info.flags & 1 != 0
}

/// Egy fájl nem tesztelt metódusai.
struct FileGap {
    rel: String,
    total: usize,
    /// (név, hívók száma, csak találgatással elért, sor)
    untested: Vec<(String, usize, bool, u32)>,
    /// A nem tesztelt metódusok hívóinak összege (a fájl fontossága).
    weight: usize,
}

/// A szakasz a sorok fájljaihoz; `None`, ha a fájlok nem a lemezen vannak, vagy a projekt gráfja nem olvasható.
pub(super) fn section(files: &[&str], lang: Lang) -> Option<String> {
    let existing: Vec<&str> = files
        .iter()
        .copied()
        .filter(|file| Path::new(file).is_absolute() && Path::new(file).is_file())
        .collect();
    let first = existing.first()?;
    let root = crate::project::ProjectLocator::default()
        .locate(Path::new(first))
        .root()
        .to_path_buf();
    section_at(&root, &existing, lang)
}

/// Mint a [`section`], de a projekt gyökere adott (a `show` motorjáé); a relatív út a gyökérhez viszonyított.
/// `None`, ha egyik fájl sincs a lemezen, vagy a projekt gráfja nem olvasható.
pub(super) fn section_at(root: &Path, files: &[&str], lang: Lang) -> Option<String> {
    let existing: Vec<String> = files
        .iter()
        .map(|file| {
            let path = Path::new(file);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                root.join(path)
            }
        })
        .filter(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    if existing.is_empty() {
        return None;
    }
    crate::algo::project::open(root, &|project| {
        let rels: Vec<String> = existing.iter().map(|file| project.rel(file)).collect();
        untested(project, &rels, lang)
    })
}

/// A nem tesztelt metódusok fájlonként (`rels`: a projekt-relatív, `/`-es utak).
pub(crate) fn untested(project: &Project<'_>, rels: &[String], lang: Lang) -> String {
    let graph = project.graph;
    if !graph.ids().any(|node| is_test_node(graph, node)) {
        return crate::tfl!(
            lang,
            "untested: no tests in the project's call graph\n",
            "teszteletlen: a projekt hívásgráfjában nincs teszt\n"
        );
    }
    let reach = reached_from_tests(graph);
    let mut gaps: HashMap<u32, FileGap> = HashMap::new();
    for node in graph.ids() {
        let info = graph.node(node);
        if info.is_leaf()
            || info.flags & (FLAG_SYNTHETIC | FLAG_TEST) != 0
            || graph_abstract(info)
            || is_constructor(&info.name)
        {
            continue;
        }
        let rel = project.file_rel(info.file);
        if is_test_path(rel) || !rels.iter().any(|wanted| wanted == rel) {
            continue;
        }
        let gap = gaps.entry(info.file).or_insert_with(|| FileGap {
            rel: rel.to_owned(),
            total: 0,
            untested: Vec::new(),
            weight: 0,
        });
        gap.total += 1;
        let state = reach[node.0 as usize];
        if state != Reach::Sure {
            let callers = callers_of(project, node);
            gap.weight += callers;
            gap.untested.push((
                info.name.to_string(),
                callers,
                state == Reach::Guess,
                info.line,
            ));
        }
    }
    let total: usize = gaps.values().map(|gap| gap.total).sum();
    let mut lines: Vec<FileGap> = gaps
        .into_values()
        .filter(|gap| !gap.untested.is_empty())
        .collect();
    let untested: usize = lines.iter().map(|gap| gap.untested.len()).sum();
    if total == 0 {
        return String::new();
    }
    let mut out = crate::tfl!(
        lang,
        "untested (no test reaches them in the call graph): {untested}/{total} methods",
        "teszteletlen (egy teszt sem éri el a hívásgráfban): {untested}/{total} metódus"
    );
    out.push('\n');
    lines.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.rel.cmp(&b.rel)));
    for gap in lines.iter_mut().take(MAX_FILES) {
        gap.untested
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.3.cmp(&b.3)));
        let mut names: Vec<String> = gap
            .untested
            .iter()
            .take(MAX_NAMES)
            .map(|(name, _, guess, line)| {
                format!("{name} L{line}{}", if *guess { "?" } else { "" })
            })
            .collect();
        if gap.untested.len() > MAX_NAMES {
            names.push(format!("+{}", gap.untested.len() - MAX_NAMES));
        }
        let word = lang.pick("untested", "teszteletlen");
        let _ = writeln!(
            out,
            "{}  {word} {}/{}: {}",
            gap.rel,
            gap.untested.len(),
            gap.total,
            names.join(", ")
        );
    }
    if lines.len() > MAX_FILES {
        let rest = lines.len() - MAX_FILES;
        out.push_str(&crate::tfl!(
            lang,
            "+{rest} more files\n",
            "+{rest} további fájl\n"
        ));
    }
    out
}

/// A csomópont hívóinak száma (a tesztek nélkül).
fn callers_of(project: &Project<'_>, node: NodeId) -> usize {
    project
        .graph
        .callers(node)
        .filter(|(caller, _)| !is_test_node(project.graph, *caller))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::algo::CallGraph;
    use crate::core::SourceFile;
    use crate::lang::LanguageRegistry;
    use crate::model::FileGraph;

    const SERVICE: &str = "<?php\nnamespace App\\Services;\n\nclass OrderService\n{\n    public function __construct()\n    {\n    }\n\n    public function place(): void\n    {\n        $this->settle();\n    }\n\n    public function settle(): void\n    {\n    }\n\n    public function warm(): void\n    {\n    }\n\n    public function legacyTotal(): void\n    {\n        $this->warm();\n    }\n}\n";

    const TEST: &str = "<?php\nnamespace Tests\\Feature;\n\nuse App\\Services\\OrderService;\n\nclass OrderTest\n{\n    private OrderService $service;\n\n    public function test_place(): void\n    {\n        $this->service->place();\n    }\n}\n";

    fn parse(path: &str, text: &str) -> FileGraph {
        let registry = LanguageRegistry::with_defaults();
        let php = registry.for_path(Path::new(path)).unwrap();
        php.analyze(&SourceFile::new(path, text.as_bytes().to_vec(), None))
            .unwrap()
            .graph
    }

    #[test]
    fn methods_no_test_reaches_are_listed_by_callers() {
        let service = parse("/p/app/Services/OrderService.php", SERVICE);
        let test = parse("/p/tests/Feature/OrderTest.php", TEST);
        let records = [
            ("/p/app/Services/OrderService.php", &service),
            ("/p/tests/Feature/OrderTest.php", &test),
        ];
        let graph = CallGraph::build(records.iter().copied());
        let project = Project::new(&graph, &records, Path::new("/p"));
        let wanted = ["app/Services/OrderService.php".to_owned()];
        let out = untested(&project, &wanted, Lang::En);
        // a `place` a tesztből, a `settle` a `place`-en át elért; a konstruktor nem számít
        assert!(
            out.starts_with("untested (no test reaches them in the call graph): 2/4 methods\n"),
            "{out}"
        );
        assert!(
            out.contains(
                "app/Services/OrderService.php  untested 2/4: warm L19, legacyTotal L23\n"
            ),
            "{out}"
        );
        let hu = untested(&project, &wanted, Lang::Hu);
        assert_eq!(hu.lines().count(), out.lines().count(), "{hu}");
    }

    #[test]
    fn without_tests_one_line_says_so() {
        let service = parse("/p/app/Services/OrderService.php", SERVICE);
        let records = [("/p/app/Services/OrderService.php", &service)];
        let graph = CallGraph::build(records.iter().copied());
        let project = Project::new(&graph, &records, Path::new("/p"));
        let out = untested(
            &project,
            &["app/Services/OrderService.php".to_owned()],
            Lang::En,
        );
        assert_eq!(out, "untested: no tests in the project's call graph\n");
    }
}
