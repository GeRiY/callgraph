//! A súgó kérése (`--help` / `-h` / `help [<téma>]`, `<parancs> --help`) és az egysoros használati hiba: a hibás
//! hívás nem a teljes használati szöveget kapja (az 0,3–1,5 KB minden hibánál), hanem egy sort a rossz kapcsolóval, a
//! legközelebbi jó alakkal és a `callgraph help <parancs>` utalással.

use crate::error::{CallgraphError, Result};
use crate::i18n::Lang;

use super::CliArgs;
use super::bare_args::{distance, is_command, is_show_flag};

/// Ennél rövidebb használati hiba már célzott üzenet: változatlan marad.
const PASS_LIMIT: usize = 200;
/// A rövidített hiba törzsének hossza (a `usage: ` / `használat: ` előtaggal együtt is 200 karakter alatt).
const BODY_LIMIT: usize = 188;

/// A `callgraph help <téma>` témái: a parancsok, plusz `all` (a teljes súgó) és `json` (a nyers JSON-elemzés).
pub(crate) const TOPICS: [&str; 24] = [
    "all",
    "show",
    "callers",
    "trace",
    "locate",
    "field",
    "impact",
    "profile",
    "uses",
    "deps",
    "gen",
    "rename",
    "undo",
    "modify",
    "note",
    "refresh",
    "hook",
    "stats",
    "next",
    "telemetry",
    "setup",
    "mcp",
    "prune",
    "json",
];

/// Egy parancs teljes használati szövege (a hibaüzenetek és a `help <parancs>` közös forrása).
pub(crate) fn usage_of(command: &str) -> Option<String> {
    Some(match command {
        "show" => super::args::show_usage().to_owned(),
        "callers" => super::args::callers_usage().to_owned(),
        "note" => super::args::note_usage().to_owned(),
        "refresh" => super::args::refresh_usage().to_owned(),
        "hook" => super::args::hook_usage().to_owned(),
        "prune" => super::args::prune_usage().to_owned(),
        "setup" => super::args::setup_usage().to_owned(),
        "mcp" => super::args::mcp_usage().to_owned(),
        "json" => super::args::usage(),
        "locate" => crate::locate::usage().to_owned(),
        "field" => crate::field::usage().to_owned(),
        "trace" => super::trace_args::trace_usage().to_owned(),
        "impact" => super::impact_args::impact_usage().to_owned(),
        "uses" => super::uses_args::uses_usage().to_owned(),
        "deps" => super::uses_args::deps_usage().to_owned(),
        "profile" => super::profile_args::profile_usage().to_owned(),
        "stats" => super::stats_args::stats_usage(),
        "next" => super::next_args::next_usage(),
        "rename" => super::rename_args::rename_usage(),
        "gen" => super::generate_args::gen_usage(),
        "undo" => super::generate_args::undo_usage(),
        "modify" => super::generate_args::modify_usage(),
        "telemetry" => super::telemetry_args::telemetry_usage(),
        _ => return None,
    })
}

/// A `help <téma>` szövege (az `all` és a `gen` a súgó-fájlból jön: `commands::help`). A `show`-nál a formátumok
/// listája és a `--uses` sora is.
pub(crate) fn topic_text(topic: &str) -> Option<String> {
    let mut text = usage_of(topic)?;
    if topic == "show" {
        text.push_str("\n--format: ");
        text.push_str(super::bare_args::FORMATS);
        text.push('\n');
        text.push_str(crate::t!(
            "\nhotspots rows: cog:N (cognitive complexity) · arch: `coupling` section · layout --budget [N]: folder overview within N bytes (default 2000)",
            "\nhotspots sorok: cog:N (kognitív bonyolultság) · arch: `coupling` szakasz · layout --budget [N]: mappa-áttekintés N bájtba (alap: 2000)"
        ));
        text.push_str(crate::uses::usage());
    }
    text.push('\n');
    Some(text)
}

fn is_help_flag(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

/// A súgó-kérés felismerése (`None`: nem súgó):
/// - `--help` / `-h` / `help` → a rövid súgó; `help <téma>` (és `--help <téma>`) → a téma;
/// - `<parancs> … --help` → a parancs súgója (a `gen` a sajátját adja, a `note` szövegében a `--help` jegyzet lehet);
/// - puszta alak (`<út> … --help`) → a rövid súgó, mint a `callgraph.sh` buroknál.
pub(super) fn parse_help(args: &[String]) -> Option<Result<CliArgs>> {
    let topic = match args {
        [word] if is_help_flag(word) || word == "help" => None,
        [word, topic] if is_help_flag(word) || word == "help" => Some(topic.as_str()),
        [command, rest @ ..]
            if !matches!(command.as_str(), "gen" | "note")
                && TOPICS.contains(&command.as_str())
                && rest.iter().any(|a| is_help_flag(a)) =>
        {
            Some(command.as_str())
        }
        [first, ..] if !is_command(first) && args.iter().any(|a| is_help_flag(a)) => None,
        _ => return None,
    };
    let topic = match topic {
        Some("full") => Some("all"),
        Some("analyze") => Some("json"),
        other => other,
    };
    Some(match topic {
        Some(name) if !TOPICS.contains(&name) => Err(CallgraphError::Usage(crate::tf!(
            "unknown help topic: {name}; topics: {}",
            "ismeretlen súgó-téma: {name}; témák: {}",
            TOPICS.join(" ")
        ))),
        other => Ok(CliArgs::Help {
            topic: other.map(str::to_owned),
        }),
    })
}

/// A parancs teljes használati szövegével (vagy azzal végződő) hosszú hiba egy sorra rövidítve; a rövid vagy célzott
/// üzenet (pl. az ismeretlen formátum listája) és a nem használati hiba változatlan.
pub(super) fn brief(command: &str, args: &[String], error: CallgraphError) -> CallgraphError {
    let CallgraphError::Usage(text) = &error else {
        return error;
    };
    let Some(usage) = usage_of(command) else {
        return error;
    };
    if text.chars().count() <= PASS_LIMIT || !text.ends_with(&usage) {
        return error;
    }
    CallgraphError::Usage(brief_text(command, args, text, &usage, crate::i18n::lang()))
}

/// A használati szöveg eleje a magyarázó zárójel előtt: `callgraph trace <target> [--effects …] [--project <dir>]`.
fn synopsis(usage: &str) -> &str {
    usage.split("  (").next().unwrap_or(usage).trim()
}

/// A használati szövegben szereplő kapcsolók (`--effects`, `--to`, `-y` …).
fn option_tokens(usage: &str) -> Vec<&str> {
    usage
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .filter(|token| token.len() > 1 && token.starts_with('-'))
        .collect()
}

/// Kapcsolónak látszik-e az argumentum (a `-`, a `--` és a negatív szám nem az).
fn looks_like_option(arg: &str) -> bool {
    arg.len() > 1
        && arg != "--"
        && arg.starts_with('-')
        && !arg[1..].starts_with(|c: char| c.is_ascii_digit())
}

/// A kapcsoló neve az `=érték` rész nélkül.
fn option_name(arg: &str) -> &str {
    match arg.split_once('=') {
        Some((name, _)) if name.starts_with("--") => name,
        _ => arg,
    }
}

/// Értéket vár-e a kapcsoló a használati szöveg szerint (`--to <B>`, `--depth N`, `--depth 1-3`).
fn takes_value(usage: &str, option: &str) -> bool {
    usage.match_indices(option).any(|(at, _)| {
        let rest = &usage[at + option.len()..];
        rest.starts_with(" <")
            || rest
                .strip_prefix(' ')
                .is_some_and(|r| r.starts_with(|c: char| c == 'N' || c.is_ascii_digit()))
    })
}

/// Legfeljebb `max` karakter, a vágás helyén `…`.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Az egysoros hiba: az ok (ismeretlen kapcsoló a legközelebbi jóval / hiányzó érték / hibás argumentum), ha elfér,
/// a parancs alakja, és a `callgraph help <parancs>` utalás.
fn brief_text(command: &str, args: &[String], text: &str, usage: &str, lang: Lang) -> String {
    // „saját üzenet + használati sor”: a saját üzenet elég
    if let Some(head) = text.strip_suffix(usage) {
        let head = head.trim_end().trim_end_matches([';', ':']).trim_end();
        if !head.is_empty() {
            return clip(head, BODY_LIMIT);
        }
    }
    let hint = format!(" (callgraph help {command})");
    let options = option_tokens(usage);
    let given: Vec<&str> = args
        .iter()
        .take_while(|a| a.as_str() != "--")
        .map(|a| option_name(a))
        .collect();
    let unknown = given
        .iter()
        .find(|a| looks_like_option(a) && !options.contains(a));
    let missing = given
        .last()
        .filter(|a| looks_like_option(a) && takes_value(usage, a));
    let (reason, generic) = if let Some(bad) = unknown {
        let near = options
            .iter()
            .filter(|o| o.starts_with("--"))
            .map(|o| (distance(bad, o), *o))
            .filter(|(d, _)| *d <= 2)
            .min();
        let advice = match near {
            Some((_, option)) => {
                crate::tfl!(
                    lang,
                    "; did you mean {option}?",
                    "; erre gondoltál: {option}?"
                )
            }
            None if command != "show" && is_show_flag(bad) => crate::tfl!(
                lang,
                "; it is a show option: callgraph <path> {bad} …",
                "; ez show-kapcsoló: callgraph <út> {bad} …"
            ),
            None => String::new(),
        };
        (
            crate::tfl!(
                lang,
                "unknown option {bad} for {command}{advice}",
                "ismeretlen kapcsoló: {bad} ({command}){advice}"
            ),
            false,
        )
    } else if let Some(option) = missing {
        (
            crate::tfl!(lang, "{option} expects a value", "a {option} értéket vár"),
            false,
        )
    } else {
        (
            crate::tfl!(
                lang,
                "{command}: bad or missing argument",
                "{command}: hibás vagy hiányzó argumentum"
            ),
            true,
        )
    };
    let shape = synopsis(usage);
    let used = reason.chars().count() + hint.chars().count() + 2;
    if used + shape.chars().count() <= BODY_LIMIT {
        format!("{reason}; {shape}{hint}")
    } else if generic {
        format!(
            "{reason}; {}{hint}",
            clip(shape, BODY_LIMIT.saturating_sub(used))
        )
    } else {
        format!("{reason}{hint}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    fn topic(args: &[&str]) -> Option<Option<String>> {
        match parse_help(&s(args))? {
            Ok(CliArgs::Help { topic }) => Some(topic),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn recognises_the_help_forms() {
        for args in [&["--help"][..], &["-h"], &["help"]] {
            assert_eq!(topic(args), Some(None), "{args:?}");
        }
        assert_eq!(topic(&["help", "trace"]), Some(Some("trace".into())));
        assert_eq!(topic(&["help", "all"]), Some(Some("all".into())));
        assert_eq!(topic(&["--help", "full"]), Some(Some("all".into())));
        assert_eq!(topic(&["trace", "--help"]), Some(Some("trace".into())));
        assert_eq!(
            topic(&["trace", "x", "--effects", "-h"]),
            Some(Some("trace".into()))
        );
        assert_eq!(topic(&["show", "-h"]), Some(Some("show".into())));
        // puszta alak: a rövid súgó (mint a buroknál)
        assert_eq!(topic(&["app", "--grep", "x", "--help"]), Some(None));
        // nem súgó: a `gen` a sajátját adja, a jegyzet szövege `--help` is lehet, a skill-parancs maga értelmez
        assert!(parse_help(&s(&["gen", "--help"])).is_none());
        assert!(parse_help(&s(&["note", "add", "a.php", "--help"])).is_none());
        assert!(parse_help(&s(&["self-update", "--help"])).is_none());
        assert!(parse_help(&s(&["trace", "x"])).is_none());
        assert!(parse_help(&s(&[])).is_none());
        assert!(matches!(
            parse_help(&s(&["help", "nope"])),
            Some(Err(CallgraphError::Usage(_)))
        ));
    }

    #[test]
    fn every_topic_but_all_has_a_usage_text() {
        for name in TOPICS {
            assert_eq!(usage_of(name).is_some(), name != "all", "{name}");
        }
        let show = topic_text("show").unwrap();
        assert!(show.contains("--format: outline|api|flow|arch|"), "{show}");
        assert!(show.contains("--uses <X>"), "{show}");
        assert!(topic_text("nope").is_none());
    }

    fn short(command: &str, args: &[&str], lang: Lang) -> String {
        let usage = usage_of(command).unwrap();
        brief_text(command, &s(args), &usage, &usage, lang)
    }

    #[test]
    fn an_unknown_option_is_one_line_with_the_closest_form() {
        let typo = short("trace", &["x", "--efects"], Lang::En);
        assert!(
            typo.starts_with("unknown option --efects for trace; did you mean --effects?"),
            "{typo}"
        );
        let plain = short("trace", &["x", "--nope"], Lang::En);
        assert!(
            plain.starts_with("unknown option --nope for trace; callgraph trace <target> ["),
            "{plain}"
        );
        assert!(typo.ends_with("(callgraph help trace)"), "{typo}");
        let foreign = short("callers", &["a.php::m", "--grep", "x"], Lang::En);
        assert!(
            foreign.starts_with(
                "unknown option --grep for callers; it is a show option: callgraph <path> --grep …"
            ),
            "{foreign}"
        );
        let show = short("show", &["a.php", "--bogus=1"], Lang::En);
        assert_eq!(
            show,
            "unknown option --bogus for show (callgraph help show)"
        );
        let hu = short("show", &["a.php", "--ful"], Lang::Hu);
        assert_eq!(
            hu,
            "ismeretlen kapcsoló: --ful (show); erre gondoltál: --full? (callgraph help show)"
        );
    }

    #[test]
    fn a_missing_value_or_argument_is_one_line_too() {
        let value = short("show", &["a.php", "--grep"], Lang::En);
        assert_eq!(value, "--grep expects a value (callgraph help show)");
        let depth = short("callers", &["a.php::m", "--depth"], Lang::En);
        assert!(
            depth.starts_with("--depth expects a value; callgraph callers <file>::<method>"),
            "{depth}"
        );
        let field = short("field", &[], Lang::En);
        assert_eq!(
            field,
            "field: bad or missing argument; callgraph field <Class>.<field> [--project <alias|dir>] (callgraph help field)"
        );
        let locate = short("locate", &["--all"], Lang::En);
        assert!(locate.contains("callgraph locate <term>"), "{locate}");
    }

    #[test]
    fn every_command_error_fits_the_limit_in_both_languages() {
        for lang in [Lang::En, Lang::Hu] {
            for command in TOPICS.iter().filter(|name| **name != "all") {
                for args in [&[][..], &["x", "--bogus-option"], &["x", "--depth"]] {
                    let line = short(command, args, lang);
                    assert!(
                        line.chars().count() <= BODY_LIMIT,
                        "{command} {args:?}: {line}"
                    );
                    assert!(!line.contains('\n'), "{line}");
                }
            }
        }
    }

    #[test]
    fn a_message_followed_by_the_usage_keeps_only_the_message() {
        let usage = usage_of("next").unwrap();
        let text = format!("Not a result id: x7 (expected e.g. r7). {usage}");
        assert_eq!(
            brief_text("next", &s(&["x7", "1"]), &text, &usage, Lang::En),
            "Not a result id: x7 (expected e.g. r7)."
        );
    }

    #[test]
    fn short_and_other_errors_pass_unchanged() {
        let kept = brief(
            "trace",
            &[],
            CallgraphError::Usage("--full needs --effects".into()),
        );
        assert!(
            kept.to_string().ends_with(": --full needs --effects"),
            "{kept}"
        );
        let other = brief("trace", &[], CallgraphError::Unsupported("a.xyz".into()));
        assert!(matches!(other, CallgraphError::Unsupported(_)));
        // a célzott hosszú üzenet (nem a használati szöveg) is marad
        let listed = format!("Unknown format: nope ({})", "x|".repeat(150));
        let kept = brief(
            "show",
            &s(&["a", "--format", "nope"]),
            CallgraphError::Usage(listed.clone()),
        );
        assert!(kept.to_string().ends_with(&listed), "{kept}");
        let long = brief(
            "trace",
            &s(&["x", "--nope"]),
            CallgraphError::Usage(usage_of("trace").unwrap()),
        );
        assert!(long.to_string().chars().count() <= 200, "{long}");
        assert!(
            long.to_string().contains("unknown option --nope for trace"),
            "{long}"
        );
    }
}
