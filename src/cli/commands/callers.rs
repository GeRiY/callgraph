//! A projekt-indexből fordított hívókat kiíró Command.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::analysis::Analyzer;
use crate::cli::Command;
use crate::error::{CallgraphError, Result};
use crate::graph::ProjectGraph;
use crate::project::{Project, ProjectLocator, ProjectStore};

/// Szintaktikai hibás fájl: gyökérhez relatív út és az első hiba sora.
type BrokenFile = (String, u32);

/// A hívók, a hibás fájlok és (`--by-layer`) a rétegek osztályozója.
type Callers = (
    Vec<crate::index::CallerRow>,
    Vec<BrokenFile>,
    Option<crate::profile::LayerScope>,
    // a `Típus::metódus` minta definíciós fájljai (szöveges kimenethez; üres: JSON-sorok)
    Vec<PathBuf>,
    // nulla találatnál, fájlnak látszó célnál: a leghasonlóbb indexelt fájlok (gyökérhez relatív, `/`-jellel)
    Vec<String>,
);

/// A projekten belüli, minta szerinti hívókat JSONL-ként írja ki.
pub struct CallersCommand {
    pattern: String,
    depth: usize,
    project: Option<PathBuf>,
    /// `--by-layer`: szintenként rétegek szerint rendezve (a hívotthoz legközelebbi réteg elöl), `layer` mezővel.
    by_layer: bool,
    /// `--format json`: mindig JSON-sorok (különben a `Típus::metódus` minta szakaszolt szöveget ad).
    json: bool,
}

/// Egy sor a `--by-layer` kimenetben: a szokásos mezők és a hívó fájl szerepe (ismeretlennél nincs `layer`).
#[derive(serde::Serialize)]
struct LayeredRow<'a> {
    #[serde(flatten)]
    row: &'a crate::index::CallerRow,
    #[serde(skip_serializing_if = "Option::is_none")]
    layer: Option<&'static str>,
}

impl CallersCommand {
    pub fn new(pattern: String, depth: usize, project: Option<PathBuf>) -> Self {
        Self {
            pattern,
            depth,
            project,
            by_layer: false,
            json: false,
        }
    }

    /// A `--format json` kapcsoló.
    pub fn json(mut self, on: bool) -> Self {
        self.json = on;
        self
    }

    /// A `--by-layer` kapcsoló (alapból ki: a kimenet változatlan).
    pub fn by_layer(mut self, on: bool) -> Self {
        self.by_layer = on;
        self
    }

    /// A projekt-gyökér ugyanúgy, mint az elemzésnél (ProjectLocator): a megadott útról vagy a munkakönyvtárról
    /// felfelé a legközelebbi composer.json / package.json / .git — így a cache és az index egy helyen van.
    fn root(&self) -> Project {
        let start = self.project.as_deref().unwrap_or_else(|| Path::new("."));
        ProjectLocator::default().locate(start)
    }

    /// A projekt-gráfból (`.callgraph/`, a folyamatban közös példány) a minta hívói; előtte a gráf
    /// naprakészre hozva: csak a változott fájlok elemződnek újra, a törölt / átnevezett fájlok kikerülnek.
    /// Mellé a szintaktikai hibás fájlok (gyökérhez relatív út, az első hiba sora) a figyelmeztetéshez, és
    /// `--by-layer`-nél a rétegek a profillal azonos besorolással (a frissített gráfból).
    fn callers(&self, project: &Project) -> Result<Callers> {
        let store = ProjectStore::new(project);
        store.ensure()?;
        let analyzer = Analyzer::shared();
        let shared = crate::graph::shared(project.root());
        let mut guard = shared.as_ref().map(crate::graph::lock);
        let mut owned = None;
        let graph: &mut ProjectGraph = match guard.as_deref_mut() {
            Some(graph) => graph,
            None => owned.insert(ProjectGraph::open(store.dir().to_path_buf())),
        };
        // meleg MCP-ben a változatlan projekten bejárás és bélyeg-ellenőrzés nélkül
        let files = crate::graph::project_files(graph, project.root(), analyzer)?;
        graph.ensure_callers(analyzer)?;
        graph.save()?;
        let issues = files
            .iter()
            .filter_map(|file| {
                let stored = graph.slim_graph(&file.to_string_lossy())?;
                crate::query::format::parse_issue(project.root(), file, stored)
            })
            .collect();
        let scope = if self.by_layer {
            let mut scope = crate::profile::LayerScope::new(project.root(), None, true)
                .map_err(crate::error::CallgraphError::Usage)?;
            scope.settle_with(&files, graph);
            Some(scope)
        } else {
            None
        };
        // `Típus::metódus` (nincs fájl): a definíciót tartalmazó fájlok, hogy a kimenet a `<fájl>::<metódus>`
        // szakaszolt szövege legyen; `--by-layer` / `--format json` mellett marad a JSON
        let defining = if self.json || self.by_layer {
            Vec::new()
        } else {
            graph
                .slim_graphs()
                .filter(|(_, file_graph)| super::callers_of::defines(file_graph, &self.pattern))
                .map(|(key, _)| PathBuf::from(key))
                .collect()
        };
        let rows = graph.caller_index().callers(&self.pattern, self.depth)?;
        // nulla találat és fájlnak látszó cél: az elgépelt úthoz a leghasonlóbb indexelt fájlok
        let similar = match crate::cli::args::path_like_target(&self.pattern) {
            Some((file, _)) if rows.is_empty() && defining.is_empty() => {
                similar_files(project.root(), graph, file)
            }
            _ => Vec::new(),
        };
        Ok((rows, issues, scope, defining, similar))
    }

    /// Nulla találat: a kimenet nem maradhat néma. Fájlnak látszó cél (`app/X.php::m`), amelynek a fájlja nincs
    /// meg: hiba a leghasonlóbb indexelt fájlokkal (elgépelt út). Ha a fájl a projekt-gyökérhez képest megvan (a
    /// parancs almappából futott), a definícióhoz horgonyzott keresés fut le. Egyébként egy sor a hibakimenetre
    /// (a standard kimenet gépi JSONL: nulla találatnál üres marad).
    fn nothing_found(
        &self,
        project: &Project,
        similar: &[String],
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> Result<i32> {
        let pattern = &self.pattern;
        if let Some((file, method)) = crate::cli::args::path_like_target(pattern) {
            let at_root = project.root().join(file);
            if !Path::new(file).is_file() && !at_root.is_file() {
                let mut message = crate::tf!(
                    "Not found: {file} (and no call target matches '{pattern}')",
                    "Nem található: {file} (és a(z) '{pattern}' mintára sincs hívás-cél)"
                );
                // a javaslat a teljes, újra kiadható cél: `<fájl>::<metódus>`
                let targets: Vec<String> = similar
                    .iter()
                    .map(|path| format!("{path}::{method}"))
                    .collect();
                let line = crate::query::hint::did_you_mean(crate::i18n::lang(), &targets);
                if !line.is_empty() {
                    message.push('\n');
                    message.push_str(&line);
                }
                return Err(CallgraphError::Usage(message));
            }
            if at_root.is_file() && !self.json && !self.by_layer {
                let command = super::CallersOfCommand::new(
                    at_root,
                    method.to_owned(),
                    self.depth,
                    Some(project.root().to_path_buf()),
                );
                return command.run(out, err);
            }
        }
        let line = crate::tf!(
            "no call target matches '{pattern}'",
            "a(z) '{pattern}' mintára nincs hívás-cél"
        );
        writeln!(err, "{line}")?;
        Ok(0)
    }
}

/// A nem létező `file` úthoz hasonló indexelt fájlok (gyökérhez relatívan, `/`-jellel; Windowson a `\`-es kulcsokból
/// is): előbb az azonos nevű fájl más mappában, utána a hasonló nevűek (`query::hint::similar_paths`).
fn similar_files(root: &Path, graph: &ProjectGraph, file: &str) -> Vec<String> {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let base = canonical.as_path();
    let relative = |path: &str| {
        let path = Path::new(path);
        path.strip_prefix(root)
            .or_else(|_| path.strip_prefix(base))
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let known: Vec<String> = graph.slim_graphs().map(|(key, _)| relative(key)).collect();
    crate::query::hint::similar_paths(&relative(file), &known)
}

impl Command for CallersCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        let project = self.root();
        let (mut rows, issues, scope, defining, similar) = self.callers(&project)?;
        // a JSONL-kimenet gépi: a szintaktikai hibás fájlok figyelmeztetése a hibakimenetre megy (kilépési kód: 0)
        let warning = crate::query::format::parse_trailer(&issues, crate::i18n::lang());
        _err.write_all(warning.as_bytes())?;
        if rows.is_empty() && defining.is_empty() {
            return self.nothing_found(&project, &similar, out, _err);
        }
        if !defining.is_empty() {
            // legfeljebb 5 definíciós fájl (egy névnek több osztály is lehet gazdája): mind külön szakasz
            for file in defining.into_iter().take(5) {
                let command = super::CallersOfCommand::new(
                    file,
                    self.pattern.clone(),
                    self.depth,
                    Some(project.root().to_path_buf()),
                )
                .located(self.project.is_none());
                command.run(&mut *out, &mut *_err)?;
            }
            return Ok(0);
        }
        let Some(scope) = scope else {
            for row in rows {
                serde_json::to_writer(&mut *out, &row)?;
                writeln!(out)?;
            }
            return Ok(0);
        };
        // stabil rendezés: szinten belül a réteg, azon belül az eredeti sorrend
        rows.sort_by_key(|row| (row.level, scope.order_key(&row.file)));
        for row in &rows {
            let layered = LayeredRow {
                row,
                layer: scope.role_of_key(&row.file).map(|role| role.name()),
            };
            serde_json::to_writer(&mut *out, &layered)?;
            writeln!(out)?;
        }
        Ok(0)
    }
}
