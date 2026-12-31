//! A névtelen napi ping parancssori indítója: az EGYETLEN hely, ahol a CLI eldönti, hogy egy lefutott parancs valódi
//! használat volt-e (a `main` hívja). Az MCP-eszközhívások a szerverben pingelnek (`mcp/server.rs`). Nem függ a helyi
//! méréstől (`CALLGRAPH_STATS=0` mellett is megy); a kikapcsolók és a napi egyszeri küldés a `telemetry`-ben vannak.

use crate::cli::CliArgs;
use crate::skill::SkillHome;
use crate::telemetry::{Telemetry, Via};

/// Egy CLI-futás, amely (ha valódi használat) a parancs után pingelhet.
pub struct DailyUse {
    counts: bool,
}

impl DailyUse {
    /// A sikeresen feldolgozott argumentumokból (a használati hiba idáig el sem jut) és a környezetből: a háttérben
    /// vagy hookból indított gyerekfolyamat (`CLIENT_ENV`) soha nem számít, így a leválasztott küldő nem rekurzál.
    pub fn of(args: &CliArgs) -> Self {
        let client = std::env::var(crate::stats::CLIENT_ENV).ok();
        Self::with_client(args, client.as_deref())
    }

    pub(crate) fn with_client(args: &CliArgs, client: Option<&str>) -> Self {
        Self {
            counts: crate::stats::is_cli_client(client) && counts_as_use(args),
        }
    }

    /// A parancs lefutása után (nem nulla kilépési kóddal is): a napi ping, ha esedékes.
    pub fn finish(self) {
        if self.counts {
            let telemetry = Telemetry::from_env(&SkillHome::from_env());
            self.send(&telemetry, crate::telemetry::now_secs());
        }
    }

    pub(crate) fn send(&self, telemetry: &Telemetry, now: u64) {
        if self.counts {
            telemetry.after_use(now, Via::Cli);
        }
    }
}

/// Kódot olvas, elemez vagy szerkeszt-e a parancs (ember vagy asszisztens kérésére). A `match` szándékosan teljes,
/// `_` nélkül: új változatnál itt kell dönteni. A skill-parancsok közül csak a `wrap` (a `callgraph.sh` alakjai).
fn counts_as_use(args: &CliArgs) -> bool {
    match args {
        CliArgs::Analyze { .. }
        | CliArgs::Callers { .. }
        | CliArgs::CallersOf { .. }
        | CliArgs::Show { .. }
        | CliArgs::Profile { .. }
        | CliArgs::Note { .. }
        | CliArgs::Locate { .. }
        | CliArgs::Uses { .. }
        | CliArgs::Trace { .. }
        | CliArgs::Field { .. }
        | CliArgs::Touches { .. }
        | CliArgs::Impact { .. }
        | CliArgs::Deps { .. }
        | CliArgs::Next { .. }
        | CliArgs::NextEval { .. }
        | CliArgs::Generate { .. }
        | CliArgs::Rename { .. }
        | CliArgs::Modify { .. }
        | CliArgs::Undo { .. } => true,
        CliArgs::Prune { .. }
        | CliArgs::Refresh { .. }
        | CliArgs::Hook { .. }
        | CliArgs::Stats { .. }
        | CliArgs::Telemetry { .. }
        | CliArgs::Version
        | CliArgs::Help { .. }
        | CliArgs::GenHelp
        | CliArgs::Mcp { .. }
        | CliArgs::Setup { .. } => false,
        CliArgs::Skill { command, .. } => command == "wrap",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parancssor → pingel-e. A `bare_args::COMMANDS` minden szava szerepel benne (lásd lent).
    const TABLE: &[(&[&str], bool)] = &[
        (&["--json", "src"], true),
        (&["src/main.rs"], true),
        (&["show", "src/main.rs"], true),
        (&["outline", "src/main.rs"], true),
        (&["src/main.rs::main", "--body"], true),
        (&["src", "--grep", "main"], true),
        (&["src", "--strings", "main"], true),
        (&["src", "--uses", "main"], true),
        (&["wrap", "src/main.rs"], true),
        (&["callers", "main"], true),
        (&["callers", "src/main.rs::main"], true),
        (&["locate", "main"], true),
        (&["trace", "route::a"], true),
        (&["field", "User.name"], true),
        (&["impact"], true),
        (&["deps"], true),
        (&["profile"], true),
        (&["uses", "serde"], true),
        (&["note", "list"], true),
        (&["next", "r1", "1"], true),
        (&["next", "--eval"], true),
        (&["gen", "c:A"], true),
        (&["rename", "method", "A::b", "c"], true),
        (&["modify", "a.rs", "@@ 1 -"], true),
        (&["undo"], true),
        (&["gen", "--help"], false),
        (&["prune"], false),
        (&["refresh"], false),
        (&["hook", "status"], false),
        (&["stats"], false),
        (&["telemetry", "status"], false),
        (&["setup", "--dry-run"], false),
        (&["mcp"], false),
        (&["help"], false),
        (&["locate", "--help"], false),
        (&["--version"], false),
        (&["project", "list"], false),
        (&["feedback", "x"], false),
        (&["error", "x"], false),
        (&["set-lang", "en"], false),
        (&["self-update"], false),
        (&["usage-check", "--background", "v=1"], false),
    ];

    fn parse(line: &[&str]) -> CliArgs {
        CliArgs::parse(line.iter().map(|a| (*a).to_owned()))
            .unwrap_or_else(|e| panic!("{line:?}: {e}"))
    }

    #[test]
    fn every_command_is_classified() {
        for (line, pings) in TABLE {
            assert_eq!(
                DailyUse::with_client(&parse(line), None).counts,
                *pings,
                "{line:?}"
            );
        }
        // új parancsszó: fel kell venni a táblába
        for command in crate::cli::bare_args::COMMANDS {
            assert!(
                TABLE.iter().any(|(line, _)| line.contains(&command)),
                "{command}"
            );
        }
    }

    #[test]
    fn hook_and_background_children_never_ping() {
        let args = parse(&["locate", "main"]);
        for client in ["hook", "background"] {
            let daily = DailyUse::with_client(&args, Some(client));
            assert!(!daily.counts, "{client}");
        }
        assert!(DailyUse::with_client(&args, Some("")).counts);
    }
}
