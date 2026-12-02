//! `callgraph field <Osztály>.<mező> [--project <alias|út>]`: egy PHP-osztály mezőjének írásai / olvasásai, Laravel-modellnél
//! minden érintési pontja (`crate::field`). Ismeretlen osztály: egy tájékoztató sor, 0-s kilépési kód.

use std::io::Write;

use crate::cli::Command;
use crate::error::Result;
use crate::skill::SkillHome;

/// A `field` parancs; a `--project` aliast a `SkillHome` registryje oldja fel.
pub struct FieldCommand {
    target: String,
    project: Option<String>,
    home: SkillHome,
}

impl FieldCommand {
    pub fn new(target: String, project: Option<String>, home: SkillHome) -> Self {
        Self {
            target,
            project,
            home,
        }
    }
}

impl Command for FieldCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        let root = super::project_root(&self.home, self.project.as_deref())?;
        let text = crate::field::run(&root, &self.target);
        out.write_all(text.as_bytes())?;
        Ok(0)
    }
}
