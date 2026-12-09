//! `callgraph --help` / `-h` / `help` — a rövid súgó (`skill/help/callgraph-short.{en,hu}.txt`, ~2 ezer karakter: az
//! agent minden munkamenetben elolvassa, a teljes szöveg ~29 ezer volt); `callgraph help <parancs>` — egy parancs
//! részletei (a használati szövege); `callgraph help all` — a teljes súgó, a `skill/help/callgraph.{en,hu}.txt`-ből
//! (bináris híján a `callgraph.sh --help` is ezt a fájlt írja ki). A teljes szövegben a burok hívása
//! (`bash …/callgraph.sh`) a bináris saját nevére cserélődik.

use std::io::Write;

use crate::cli::Command;
use crate::error::Result;

const HELP_EN: &str = include_str!("../../../skill/help/callgraph.en.txt");
const HELP_HU: &str = include_str!("../../../skill/help/callgraph.hu.txt");
const SHORT_EN: &str = include_str!("../../../skill/help/callgraph-short.en.txt");
const SHORT_HU: &str = include_str!("../../../skill/help/callgraph-short.hu.txt");
const WRAPPER: &str = "bash ~/.claude/skills/callgraph/callgraph.sh";
/// A `callgraph.sh` burok ebben adja át a megjelenített skill-utat (`lib.sh`).
const WRAPPER_HOME_ENV: &str = "PHP_AST_HOME";

/// A súgó-kiíró parancs; `topic`: `None` = a rövid súgó, `all` = a teljes, más = egy parancs részletei.
pub struct HelpCommand {
    topic: Option<String>,
}

impl HelpCommand {
    pub fn new(topic: Option<String>) -> Self {
        Self { topic }
    }

    /// A teljes súgó szövege az aktuális nyelven, a burok-hívás `callgraph`-ra cserélve.
    pub fn text() -> String {
        crate::t!(HELP_EN, HELP_HU).replace(WRAPPER, "callgraph")
    }

    /// A rövid súgó: a leggyakoribb parancsok egy-egy sorban, a részletekhez a `help <parancs>` / `help all` utalással.
    pub fn short() -> &'static str {
        crate::t!(SHORT_EN, SHORT_HU)
    }

    /// A kért téma szövege (az ismeretlen témát az argumentum-értelmező már elutasította: itt a rövid súgó).
    fn render(&self) -> String {
        match self.topic.as_deref() {
            None => Self::short().to_owned(),
            Some("all") => Self::text(),
            Some("gen") => GenHelpCommand::text(),
            Some(topic) => {
                crate::cli::topic_text(topic).unwrap_or_else(|| Self::short().to_owned())
            }
        }
    }
}

impl Command for HelpCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        write!(out, "{}", self.render())?;
        // a burokból hívva (`callgraph.sh --help`) egy sor arról, hogy ott ugyanezek az argumentumok hogyan mennek
        if self.topic.is_none()
            && let Ok(home) = std::env::var(WRAPPER_HOME_ENV)
            && !home.is_empty()
        {
            writeln!(
                out,
                "{}",
                crate::tf!(
                    "(via the skill: bash {home}/callgraph.sh <the same arguments>)",
                    "(a skillen át: bash {home}/callgraph.sh <ugyanezek az argumentumok>)"
                )
            )?;
        }
        Ok(0)
    }
}

/// `callgraph gen --help` / `-h`: a súgó „Code generator” szakasza (a `rename` sora előtt véget ér).
pub struct GenHelpCommand;

impl GenHelpCommand {
    pub fn text() -> String {
        let full = HelpCommand::text();
        let start = full
            .find(crate::t!("\nCode generator (", "\nKódgenerátor ("))
            .map_or(0, |i| i + 1);
        let tail = &full[start..];
        let end = tail
            .find("callgraph rename route")
            .and_then(|i| tail[..i].rfind('\n'))
            .unwrap_or(tail.len());
        let mut text = tail[..end].trim_end().to_owned();
        text.push('\n');
        text
    }
}

impl Command for GenHelpCommand {
    fn run(&self, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32> {
        write!(out, "{}", Self::text())?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn help(topic: Option<&str>) -> String {
        HelpCommand::new(topic.map(str::to_owned)).render()
    }

    #[test]
    fn prints_the_full_help_with_the_binary_name() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let command = HelpCommand::new(Some("all".to_owned()));
        assert_eq!(command.run(&mut out, &mut err).unwrap(), 0);
        let s = String::from_utf8(out).unwrap();
        assert_eq!(s, HelpCommand::text());
        assert!(s.contains("callgraph locate <"), "{s}");
        assert!(!s.contains("callgraph.sh <"), "{s}");
        assert!(s.chars().count() > 20_000);
    }

    #[test]
    fn the_default_help_is_short_and_names_the_commands_an_agent_needs() {
        for (lang, text) in [("en", SHORT_EN), ("hu", SHORT_HU)] {
            assert!(
                text.chars().count() <= 2_100,
                "{lang}: {}",
                text.chars().count()
            );
            for needle in [
                "::<",
                "--body",
                "--lines",
                "--grep <",
                "--depth N",
                "--strings <",
                "--uses <X>",
                "api (",
                "flow (",
                "arch (",
                "hotspots (",
                "unused (",
                "events (",
                "callgraph locate <",
                "callgraph callers <",
                "callgraph field <",
                "callgraph trace <",
                "--effects [--full]",
                "--to <B>",
                "--budget [N]",
                "callgraph impact",
                "callgraph profile",
                "--format json",
                "callgraph help <",
                "callgraph help all",
            ] {
                assert!(text.contains(needle), "{lang}: {needle}");
            }
            // a puszta alakot hirdeti (a burok és a bináris is érti), nem a `show` szót
            assert!(!text.contains("callgraph show "), "{lang}");
            assert!(text.ends_with('\n'), "{lang}");
        }
        assert_eq!(help(None), HelpCommand::short());
        assert!(help(None).chars().count() * 10 < HelpCommand::text().chars().count());
    }

    #[test]
    fn a_topic_prints_that_commands_usage() {
        let trace = help(Some("trace"));
        assert!(trace.starts_with("callgraph trace <"), "{trace}");
        assert!(trace.contains("--budget"), "{trace}");
        let show = help(Some("show"));
        assert!(show.starts_with("callgraph show ["), "{show}");
        assert!(show.contains("|unused|"), "{show}");
        assert_eq!(help(Some("gen")), GenHelpCommand::text());
        for topic in crate::cli::HELP_TOPICS {
            let text = help(Some(topic));
            assert!(text.ends_with('\n'), "{topic}");
            assert!(topic == "all" || text != HelpCommand::short(), "{topic}");
        }
    }

    #[test]
    fn gen_help_is_only_the_generator_section() {
        let s = GenHelpCommand::text();
        assert!(s.contains("callgraph gen '"), "{s}");
        assert!(s.contains("Examples") || s.contains("Példák"), "{s}");
        assert!(!s.contains("callgraph rename route"), "{s}");
        assert!(!s.contains("callgraph locate <"), "{s}");
    }
}
