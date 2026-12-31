//! CLI-réteg: argumentumok → Command → futtatás.

mod args;
mod bare_args;
mod command;
pub mod commands;
mod daily_use;
mod field_args;
mod generate_args;
mod help_args;
mod impact_args;
mod next_args;
mod profile_args;
mod rename_args;
pub mod signatures;
mod stats_args;
pub mod strict;
mod telemetry_args;
mod trace_args;
mod uses_args;

pub use args::{CliArgs, HookAction, NO_GITIGNORE_FLAG, NoteAction, take_no_gitignore};
pub(crate) use args::{field_target, path_like_target};
pub use bare_args::{bare_path_is_show, normalize};
pub use command::Command;
pub use daily_use::DailyUse;
pub(crate) use generate_args::compact_usage;
#[cfg(test)]
pub(crate) use help_args::TOPICS as HELP_TOPICS;
pub(crate) use help_args::topic_text;
pub use profile_args::LayerArgs;
pub use telemetry_args::TelemetryAction;

use crate::error::Result;
use crate::lang::LanguageRegistry;

/// Az argumentumokból a futtatandó parancsot állítja elő (Command minta).
pub fn build_command(args: CliArgs) -> Result<Box<dyn Command>> {
    match args {
        CliArgs::Analyze {
            paths,
            lang,
            cache,
            no_cache,
        } => Ok(Box::new(commands::AnalyzeCommand::new(
            paths,
            lang,
            cache,
            no_cache,
            LanguageRegistry::with_defaults(),
        ))),
        CliArgs::Prune {
            paths,
            cache,
            dry_run,
        } => Ok(Box::new(commands::PruneCommand::new(paths, cache, dry_run))),
        CliArgs::Callers {
            pattern,
            depth,
            project,
            by_layer,
            json,
        } => Ok(Box::new(
            commands::CallersCommand::new(pattern, depth, project)
                .by_layer(by_layer)
                .json(json),
        )),
        CliArgs::CallersOf {
            file,
            method,
            depth,
            project,
            full,
        } => Ok(Box::new(
            commands::CallersOfCommand::new(file, method, depth, project).full(full),
        )),
        CliArgs::Show {
            paths,
            project,
            label,
            format,
            full,
            limit,
            lines,
            strings,
            const_filter,
            body,
            body_mode,
            grep,
            category,
            depth,
            guess,
            notes,
            layers,
            compact,
            tests,
            budget,
        } => Ok(Box::new(
            commands::ShowCommand::new(
                paths,
                project,
                label,
                format,
                full,
                limit,
                lines,
                strings,
                const_filter,
                body,
                body_mode,
                grep,
                category,
                depth,
                guess,
                notes,
                layers,
            )
            .compact(compact)
            .budget(budget)
            .tests(tests),
        )),
        CliArgs::Note { action, project } => Ok(Box::new(commands::NoteCommand::new(
            action,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Refresh {
            paths,
            project,
            background,
        } => Ok(Box::new(commands::RefreshCommand::new(
            paths,
            project,
            background,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Locate {
            terms,
            all,
            project,
        } => Ok(Box::new(commands::LocateCommand::new(
            terms,
            all,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Uses {
            package,
            calls,
            project,
        } => Ok(Box::new(commands::UsesCommand::new(
            package,
            calls,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Trace {
            target,
            project,
            effects,
            to,
            extra_to,
            budget,
            full,
        } => Ok(Box::new(commands::TraceCommand::new(
            target,
            project,
            effects,
            to,
            extra_to,
            budget,
            full,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Touches {
            target,
            path,
            project,
            full,
            tests,
        } => Ok(Box::new(commands::TouchesCommand::new(
            target, path, project, full, tests,
        ))),
        CliArgs::Field { target, project } => Ok(Box::new(commands::FieldCommand::new(
            target,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Impact {
            source,
            depth,
            project,
            compact,
            json,
            full,
            cochange,
        } => Ok(Box::new(commands::ImpactCommand::new(
            crate::impact::Request {
                source,
                depth,
                compact,
                json,
                full,
                cochange,
            },
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Deps { project } => Ok(Box::new(commands::DepsCommand::new(
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Hook { action, settings } => Ok(Box::new(commands::HookCommand::new(
            action,
            settings,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Next {
            id,
            choices,
            project,
        } => Ok(Box::new(commands::NextCommand::new(
            id,
            choices,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::NextEval { project } => Ok(Box::new(commands::NextEvalCommand::new(
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Telemetry { action } => Ok(Box::new(commands::TelemetryCommand::new(
            action,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Generate {
            request,
            project,
            pin,
        } => Ok(Box::new(
            commands::GenerateCommand::new(request, project, crate::skill::SkillHome::from_env())
                .pinned(pin),
        )),
        CliArgs::Rename { request, project } => Ok(Box::new(commands::RenameCommand::new(
            request,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Modify { request, project } => Ok(Box::new(commands::ModifyCommand::new(
            request,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Undo { file, project } => Ok(Box::new(commands::UndoCommand::new(
            file,
            project,
            crate::skill::SkillHome::from_env(),
        ))),
        CliArgs::Version => Ok(Box::new(commands::VersionCommand)),
        CliArgs::Help { topic } => Ok(Box::new(commands::HelpCommand::new(topic))),
        CliArgs::GenHelp => Ok(Box::new(commands::GenHelpCommand)),
        CliArgs::Stats {
            days,
            events,
            clear,
        } => Ok(Box::new(
            commands::StatsCommand::new(days, crate::skill::SkillHome::from_env())
                .with_events(events)
                .with_clear(clear),
        )),
        CliArgs::Profile {
            project,
            full,
            with_vendor,
            packages,
        } => Ok(Box::new(
            commands::ProfileCommand::new(project, full, crate::skill::SkillHome::from_env())
                .with_vendor(with_vendor)
                .with_packages(packages),
        )),
        CliArgs::Setup {
            clients,
            project,
            user,
            dry_run,
            uninstall,
        } => Ok(Box::new(commands::SetupCommand::new(
            crate::setup::Options {
                clients,
                project,
                user,
                dry_run,
                uninstall,
            },
        ))),
        CliArgs::Mcp { auto_update, allow } => Ok(Box::new(commands::McpCommand::new(
            crate::skill::SkillHome::from_env(),
            auto_update,
            allow,
        ))),
        CliArgs::Skill { command, args } => {
            let home = crate::skill::SkillHome::from_env();
            Ok(match command.as_str() {
                "project" => Box::new(commands::ProjectCommand::new(args, home)),
                "feedback" => Box::new(commands::FeedbackCommand::new(args, home)),
                "error" => Box::new(commands::ErrorCommand::new(args, home)),
                "set-lang" => Box::new(commands::LangCommand::new(args, home)),
                "self-update" => Box::new(commands::SelfUpdateCommand::new(args, home)),
                "usage-check" => Box::new(commands::UsageCheckCommand::new(args)),
                _ => Box::new(commands::WrapCommand::new(args, home)),
            })
        }
    }
}
