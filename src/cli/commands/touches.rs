//! `callgraph show [<út>] --uses <X> [--full]`: minden, ami X-hez nyúl PHP-ban (`crate::uses`). A projekt gyökere a
//! `--project` (alapból a munkakönyvtár); az `<út>` (alapból a gyökér) csak a találatokat szűkíti, a család-elemzés
//! (`Osztály.x`) az egész projektet látja.

use std::io::Write;
use std::path::PathBuf;

use crate::cli::Command;
use crate::error::Result;

/// A `--uses` parancs.
pub struct TouchesCommand {
    target: String,
    path: Option<PathBuf>,
    project: Option<PathBuf>,
    full: bool,
    tests: bool,
}

impl TouchesCommand {
    pub fn new(
        target: String,
        path: Option<PathBuf>,
        project: Option<PathBuf>,
        full: bool,
        tests: bool,
    ) -> Self {
        Self {
            target,
            path,
            project,
            tests,
            full,
        }
    }
}

impl Command for TouchesCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        let cwd = std::env::current_dir()?;
        let canonical = |path: PathBuf| path.canonicalize().unwrap_or(path);
        let root = canonical(match &self.project {
            Some(project) if project.is_relative() => cwd.join(project),
            Some(project) => project.clone(),
            None => cwd.clone(),
        });
        let scope = match &self.path {
            Some(path) if path.is_relative() => canonical(cwd.join(path)),
            Some(path) => canonical(path.clone()),
            None => root.clone(),
        };
        // a tesztfájlok érintései alapból kimaradnak (mint a `--strings`-nél): `--tests` / `--full` hozza őket
        let text = crate::uses::run_with(
            &root,
            &scope,
            &self.target,
            self.full,
            self.tests || self.full,
        );
        out.write_all(text.as_bytes())?;
        Ok(0)
    }
}
