//! A locate bemenete: a projekt minden feldolgozott fájljának szűkített gráfja. Alapból a projekt-gráfból
//! (`facts.bin`; előtte a változott / új / törölt fájlok frissítve, mint a `callers`-nél — forrásfájl elemzése csak a
//! változottaknál), gráf nélkül (`CALLGRAPH_NO_GRAPH=1`, írásvédett projekt) minden fájl elemzésével. A bejárás a
//! `FileWalker::for_registry` szabályai szerint (`.callgraphignore`, generált fájlok); bináris fájl kimarad.

use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::algo::CallGraph;
use crate::analysis::Analyzer;
use crate::error::Result;
use crate::io::FileWalker;
use crate::lang::LanguageRole;
use crate::model::FileGraph;

/// Egy fájl a kereséshez: az abszolút út, a gráfja, és hogy kódfájl-e (nem dokumentum / adat).
pub(crate) struct SourceFile<'g> {
    pub path: &'g Path,
    pub graph: &'g FileGraph,
    pub code: bool,
}

/// A projekt fájljainak forrása (a gyökér és az elemző befecskendezve).
pub(crate) struct ProjectSource<'a> {
    root: &'a Path,
    analyzer: &'a Analyzer,
    /// A projekt-gráfból olvasson-e (`CALLGRAPH_NO_GRAPH=1` kikapcsolja).
    graph: bool,
}

impl<'a> ProjectSource<'a> {
    pub(crate) fn new(root: &'a Path, analyzer: &'a Analyzer) -> Self {
        Self {
            root,
            analyzer,
            graph: std::env::var_os("CALLGRAPH_NO_GRAPH").is_none(),
        }
    }

    /// A `visit` a projekt fájljaival (a bejárás sorrendjében); a gráfok kölcsönzöttek, a hívás idejére.
    pub(crate) fn with_files<R>(&self, visit: impl FnOnce(&[SourceFile<'_>]) -> R) -> Result<R> {
        self.with_files_and_calls(false, |files, _| visit(files))
    }

    /// Mint a `with_files`, és `calls`-ra a tárolt projekt hívásgráfja is (`ProjectGraph::call_graph`: az
    /// oldalfájlból, vagy építve és kiírva); tároló nélkül, vagy ha a gráf nem áll elő, `None` (a gráfot itt nem
    /// építjük meg a fájlokból).
    pub(crate) fn with_files_and_calls<R>(
        &self,
        calls: bool,
        visit: impl FnOnce(&[SourceFile<'_>], Option<&CallGraph>) -> R,
    ) -> Result<R> {
        let shared = if self.graph {
            crate::graph::shared(self.root)
        } else {
            None
        };
        if let Some(shared) = shared {
            let mut graph = crate::graph::lock(&shared);
            if calls {
                // a tárolt hívásgráf olvasása a háttérben, a tények betöltésével párhuzamosan
                graph.prefetch_call_graph();
            }
            // meleg MCP-ben a változatlan projekten bejárás és bélyeg-ellenőrzés nélkül
            let files = crate::graph::project_files(&mut graph, self.root, self.analyzer)?;
            graph.load_facts(&files, self.analyzer)?;
            let built = calls && graph.call_graph(self.analyzer).is_ok();
            // a mentés hibája (pl. közben írásvédetté vált tároló) nem akasztja meg a választ
            let _ = graph.save();
            let call_graph = if built {
                graph.built_call_graph()
            } else {
                None
            };
            let rows: Vec<SourceFile<'_>> = files
                .iter()
                .filter_map(|path| {
                    let stored = graph.slim_graph(&path.to_string_lossy())?;
                    Some(self.entry(path, stored))
                })
                .filter(|file| !file.graph.binary)
                .collect();
            return Ok(visit(&rows, call_graph));
        }
        let registry = self.analyzer.registry();
        let files = crate::graph::legacy_order(
            registry,
            FileWalker::for_registry(registry).collect(&[self.root.to_path_buf()], &mut |_| {}),
        );
        let graphs: Vec<(&PathBuf, FileGraph)> = files
            .par_iter()
            .filter_map(|path| Some((path, self.analyzer.analyze_path(path).ok()?.graph)))
            .collect();
        let rows: Vec<SourceFile<'_>> = graphs
            .iter()
            .filter(|(_, graph)| !graph.binary)
            .map(|(path, graph)| self.entry(path, graph))
            .collect();
        // gráf nélkül is ugyanaz a rangsor: a hívásgráf a bejárt fájlok gráfjaiból épül (nem tárolódik)
        let built = calls.then(|| {
            let paths: Vec<String> = graphs
                .iter()
                .map(|(path, _)| path.to_string_lossy().into_owned())
                .collect();
            crate::algo::CallGraph::build(
                paths
                    .iter()
                    .map(String::as_str)
                    .zip(graphs.iter().map(|(_, graph)| graph)),
            )
        });
        Ok(visit(&rows, built.as_ref()))
    }

    fn entry<'g>(&self, path: &'g Path, graph: &'g FileGraph) -> SourceFile<'g> {
        let code = self
            .analyzer
            .registry()
            .for_path(path)
            .is_some_and(|language| language.role() != LanguageRole::Document);
        SourceFile { path, graph, code }
    }
}
