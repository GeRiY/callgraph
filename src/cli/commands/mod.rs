//! A CLI-alparancsok (egy fájl = egy parancs).

mod analyze;
mod callers;
mod callers_of;
mod deps;
mod error;
mod feedback;
mod field;
mod generate;
mod help;
mod hook;
mod impact;
mod lang;
mod locate;
mod mcp;
mod modify;
mod next;
mod note;
mod profile;
mod project;
mod prune;
mod refresh;
mod rename;
mod self_update;
mod setup;
mod show;
mod stats;
mod telemetry;
mod touches;
mod trace;
mod usage_check;
mod uses;
mod version;
mod wrap;

use std::path::{Path, PathBuf};

use crate::error::{CallgraphError, Result};
use crate::skill::{ProjectRegistry, SkillHome};

pub use analyze::AnalyzeCommand;
pub use callers::CallersCommand;
pub use callers_of::CallersOfCommand;
pub use deps::DepsCommand;
pub use error::ErrorCommand;
pub use feedback::FeedbackCommand;
pub use field::FieldCommand;
pub use generate::{GenerateCommand, UndoCommand};
pub use help::{GenHelpCommand, HelpCommand};
pub use hook::HookCommand;
pub use impact::ImpactCommand;
pub use lang::LangCommand;
pub use locate::LocateCommand;
pub use mcp::McpCommand;
pub use modify::ModifyCommand;
pub use next::{NextCommand, NextEvalCommand};
pub use note::NoteCommand;
pub use profile::ProfileCommand;
pub use project::ProjectCommand;
pub use prune::PruneCommand;
pub use refresh::RefreshCommand;
pub use rename::RenameCommand;
pub use self_update::SelfUpdateCommand;
pub use setup::SetupCommand;
pub use show::ShowCommand;
pub use stats::StatsCommand;
pub use telemetry::TelemetryCommand;
pub use touches::TouchesCommand;
pub use trace::TraceCommand;
pub use usage_check::UsageCheckCommand;
pub use uses::UsesCommand;
pub use version::VersionCommand;
pub use wrap::WrapCommand;

/// A `--project <alias|út>` gyökere (kanonikus): előbb a `projects.json` aliasa, utána mappa-út; nélküle a
/// munkakönyvtár (`note`, `refresh`).
pub(crate) fn project_root(home: &SkillHome, project: Option<&str>) -> Result<PathBuf> {
    let root = match project {
        None => std::env::current_dir()?,
        Some(value) => {
            let file = home.registry_file();
            let alias = if file.is_file() {
                ProjectRegistry::load(file)?.root(value)
            } else {
                None
            };
            match alias {
                Some(path) => PathBuf::from(path),
                None if Path::new(value).is_dir() => PathBuf::from(value),
                None => {
                    return Err(CallgraphError::Usage(crate::tf!(
                        "Unknown project: {value} (neither a registered alias nor a directory)",
                        "Ismeretlen projekt: {value} (se nem regisztrált alias, se nem mappa)"
                    )));
                }
            }
        }
    };
    Ok(root.canonicalize().unwrap_or(root))
}
