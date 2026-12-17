//! `callgraph modify <fájl>[@rev] [szerkesztések…]` — címzett sor-szerkesztés (`crate::modify`). A szerkesztések
//! argumentumként (soronként egy) vagy, ha nincs ilyen, a stdin-en jönnek. Kimenet: fájlonként egy fejléc és
//! szerkesztésenként egy sor; hiba: egy (vagy néhány) sor a stderr-en, 2-es kilépési kód, a fájlok érintetlenek.

use std::io::{IsTerminal, Read, Write};

use crate::cli::Command;
use crate::error::Result;
use crate::generate::{Env, RealFs, SystemClock};
use crate::modify::{Modifier, ModifyRequest};
use crate::skill::SkillHome;

pub struct ModifyCommand {
    request: ModifyRequest,
    project: Option<String>,
    home: SkillHome,
}

impl ModifyCommand {
    pub fn new(request: ModifyRequest, project: Option<String>, home: SkillHome) -> Self {
        Self {
            request,
            project,
            home,
        }
    }
}

impl Command for ModifyCommand {
    fn run(&self, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32> {
        let mut request = self.request.clone();
        if request.edits.trim().is_empty() {
            let stdin = std::io::stdin();
            if !stdin.is_terminal() {
                let mut text = String::new();
                if stdin.lock().read_to_string(&mut text).is_err() {
                    writeln!(
                        err,
                        "modify: {}",
                        crate::t!("stdin is not UTF-8 text", "a stdin nem UTF-8 szöveg")
                    )?;
                    return Ok(2);
                }
                request.edits = text;
            }
        }
        let root = super::project_root(&self.home, self.project.as_deref())?;
        let env = Env {
            root: &root,
            fs: &RealFs,
            clock: &SystemClock,
        };
        let callers = super::callers_of::ProjectCallers { root: root.clone() };
        match Modifier::new(env).with_callers(&callers).run(&request) {
            Ok(lines) => {
                for line in lines {
                    writeln!(out, "{line}")?;
                }
                Ok(0)
            }
            Err(e) => {
                writeln!(err, "modify: {e}")?;
                Ok(2)
            }
        }
    }
}
