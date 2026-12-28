//! `callgraph trace <target> [--project <alias|path>]`: the task slice of a route, controller action or page
//! (`crate::packages::frameworks::trace`). An unknown target: one hint line, exit code 0.

use std::io::Write;

use crate::cli::Command;
use crate::error::Result;
use crate::skill::SkillHome;

/// The trace command; the `--project` alias is resolved through the `SkillHome` registry.
pub struct TraceCommand {
    target: String,
    project: Option<String>,
    /// `--effects [--depth N]`: a hívásmélység (a cél mellékhatásai a feladat-szelet helyett).
    effects: Option<usize>,
    /// `--to <B> [--depth N]`: a másik végpont és a hívásmélység (hívás-út a cél és a B között).
    to: Option<(String, usize)>,
    /// A további `--to` végpontok (`trace A --to B --to C`: az összekötő fa).
    extra_to: Vec<String>,
    /// `--budget [N]`: a token-keret (a cél módosításához kellő kontextus).
    budget: Option<usize>,
    /// `--effects --full`: minden hívási hely.
    full: bool,
    home: SkillHome,
}

impl TraceCommand {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        target: String,
        project: Option<String>,
        effects: Option<usize>,
        to: Option<(String, usize)>,
        extra_to: Vec<String>,
        budget: Option<usize>,
        full: bool,
        home: SkillHome,
    ) -> Self {
        Self {
            target,
            project,
            effects,
            to,
            extra_to,
            budget,
            full,
            home,
        }
    }
}

impl Command for TraceCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        let root = super::project_root(&self.home, self.project.as_deref())?;
        let lang = crate::i18n::lang();
        let text = match (&self.to, self.effects) {
            _ if self.budget.is_some() => crate::packages::frameworks::trace_context::run(
                &root,
                &self.target,
                self.budget.unwrap_or(crate::algo::context::DEFAULT_BUDGET),
                lang,
            ),
            (Some((to, depth)), _) if !self.extra_to.is_empty() => {
                let mut all = vec![self.target.clone(), to.clone()];
                all.extend(self.extra_to.iter().cloned());
                crate::packages::frameworks::trace_connect::run(
                    &root, &all, *depth, self.full, lang,
                )
            }
            (Some((to, depth)), _) => {
                crate::packages::frameworks::trace_path::run(&root, &self.target, to, *depth, lang)
            }
            (None, Some(depth)) => crate::packages::frameworks::trace_effects::run_with(
                &root,
                &self.target,
                depth,
                self.full,
                lang,
            ),
            (None, None) => crate::packages::frameworks::trace::run(&root, &self.target, lang),
        };
        out.write_all(text.as_bytes())?;
        Ok(0)
    }
}
