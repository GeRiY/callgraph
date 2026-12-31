//! A parancsszó nélküli („puszta”) alak: `callgraph <út|fájl::metódus> [kapcsolók]`. A skill példái így írják, a
//! `callgraph.sh` burok pedig mindent, ami nem alparancs, a `show`-nak ad (`wrap`): a bináris ugyanígy dönt, hogy a
//! kettő egyezzen. Itt van a `--format` nevének ellenőrzése is (a hibaüzenet listája a valódi formátumoké).

use crate::i18n::Lang;
use crate::query::format::FormatterRegistry;

/// A puszta `callgraph <fájl|mappa>` (egyetlen kapcsoló nélkül) nézete: `true` = `show` (outline), `false` = a régi
/// nyers JSON(L)-elemzés. EGYETLEN kapcsoló: átbillentve minden más szabály marad (a `show`-kapcsolós és a
/// `fájl::metódus` alak akkor is `show`, a `--json` / `--lang` / `--cache` / `--no-cache` akkor is nyers JSON).
pub const fn bare_path_is_show() -> bool {
    true
}

/// A bináris első szavai, amelyek NEM utak: az alparancsok (a `CliArgs::parse` ágai) és a skill-parancsok.
pub(super) const COMMANDS: [&str; 29] = [
    "mcp",
    "setup",
    "prune",
    "callers",
    "note",
    "show",
    "refresh",
    "locate",
    "uses",
    "trace",
    "field",
    "impact",
    "deps",
    "hook",
    "profile",
    "stats",
    "next",
    "gen",
    "rename",
    "undo",
    "modify",
    "telemetry",
    "project",
    "feedback",
    "wrap",
    "error",
    "set-lang",
    "self-update",
    "usage-check",
];

/// A `show` értéket váró kapcsolói (a `--név=érték` alak is): a `parse_show` ágaival egyezik.
const SHOW_VALUE_FLAGS: [&str; 12] = [
    "--format",
    "--grep",
    "--category",
    "--depth",
    "--lines",
    "--strings",
    "--const",
    "--uses",
    "--notes",
    "--layer",
    "--project",
    "--label",
];

/// A `show` érték nélküli kapcsolói.
const SHOW_SWITCHES: [&str; 9] = [
    "--full",
    "--body",
    "--doc",
    "--raw",
    "--guess",
    "--compact",
    "--tests",
    "--layers",
    "--by-layer",
];

/// A nyers JSON-elemzés kapcsolói: bármelyikük a régi (gépi) kimenetet kéri.
const ANALYZE_FLAGS: [&str; 4] = ["--json", "--no-cache", "--lang", "--cache"];

/// A kapcsoló neve az `=érték` rész nélkül (`--grep=x` → `--grep`).
fn flag_name(arg: &str) -> &str {
    match arg.split_once('=') {
        Some((name, _)) if name.starts_with("--") => name,
        _ => arg,
    }
}

/// `show`-kapcsoló-e (bármelyik alakban).
pub(super) fn is_show_flag(arg: &str) -> bool {
    let name = flag_name(arg);
    SHOW_VALUE_FLAGS.contains(&name) || SHOW_SWITCHES.contains(&name)
}

fn is_analyze_flag(arg: &str) -> bool {
    ANALYZE_FLAGS.contains(&flag_name(arg))
}

/// `fájl::metódus` szelektor: nem kapcsoló, és van benne `::` nem üres bal oldallal (Windows-út is:
/// `C:\app\Order.php::save`; a meghajtó-jel egyetlen `:`).
fn is_selector(arg: &str) -> bool {
    !arg.starts_with('-') && arg.find("::").is_some_and(|at| at > 0)
}

/// Alparancs-e az első szó (akkor az argumentumlista nem puszta alak).
pub(super) fn is_command(word: &str) -> bool {
    COMMANDS.contains(&word)
}

/// A puszta alak `show`-e — a döntés sorrendje:
/// 1. nyers JSON-kapcsoló (`--json`, `--lang`, `--cache`, `--no-cache`) → nem (a régi elemzés);
/// 2. bármely `show`-kapcsoló, vagy egy `fájl::metódus` szelektor → igen;
/// 3. csak utak → a [`bare_path_is_show`] dönt (`path_is_show`).
fn bare_is_show(args: &[String], path_is_show: bool) -> bool {
    if args.iter().any(|a| is_analyze_flag(a)) {
        return false;
    }
    args.iter().any(|a| is_show_flag(a) || is_selector(a)) || path_is_show
}

/// A puszta alakot `show …`-vá írja (a `show` szó az elejére), ha az `show`-nak számít; az alparancsos, az üres és a
/// nyers JSON-t kérő lista változatlan. A belépő (`main`) is ezt hívja, hogy a mérés és a javaslat-sor is `show`-t
/// lásson.
pub fn normalize(args: Vec<String>) -> Vec<String> {
    normalize_with(args, bare_path_is_show())
}

/// Az MCP-eszközök nevei parancsszóként (`callgraph find-callers …`): a megfelelő CLI-alak. A harmadik elem a hozzáfűzendő
/// kapcsoló (`method_body` = `show <fájl>::<metódus> --body`).
const COMMAND_ALIASES: [(&str, &str, Option<&str>); 7] = [
    ("find-callers", "callers", None),
    ("find_callers", "callers", None),
    ("project_profile", "profile", None),
    ("project-profile", "profile", None),
    ("outline", "show", None),
    ("method_body", "show", Some("--body")),
    ("method-body", "show", Some("--body")),
];

/// Az első szó MCP-eszköznévből CLI-parancsra írva (ha nincs ilyen nevű fájl/mappa: az elsőbbséget élvez).
fn resolve_alias(args: &mut Vec<String>) {
    let Some(first) = args.first() else {
        return;
    };
    let Some((_, command, flag)) = COMMAND_ALIASES.iter().find(|(alias, ..)| alias == first) else {
        return;
    };
    if std::path::Path::new(first).exists() {
        return;
    }
    args[0] = (*command).to_owned();
    if let Some(flag) = flag
        && !args.iter().any(|a| a.as_str() == *flag)
    {
        args.push((*flag).to_owned());
    }
}

/// Parancsszónak látszó, de ismeretlen első szó (`callgraph calers x`, normalizálás után `show calers x`): hiba a
/// legközelebbi parancs nevével. `None`: nem ilyen (út, szelektor, létező fájl, vagy nincs hasonló parancs).
pub(super) fn unknown_command(args: &[String], lang: Lang) -> Option<String> {
    let word = match args {
        [show, word, ..] if show == "show" => word,
        _ => return None,
    };
    // kapcsoló (`--project …`) nem parancs; más projekt-gyökérnél a munkamappához mért létezés-próba nem dönthet
    if word.starts_with('-')
        || args
            .iter()
            .any(|a| a == "--project" || a.starts_with("--project="))
    {
        return None;
    }
    let wordlike = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !wordlike || std::path::Path::new(word).exists() {
        return None;
    }
    let lower = word.to_ascii_lowercase().replace('_', "-");
    let known = COMMANDS
        .iter()
        .chain(["help", "analyze"].iter())
        .map(|known| (distance(&lower, known), *known))
        // rövid szónál (`app` ~ `mcp`) csak egy elütés számít, hogy egy hiányzó mappa ne legyen parancs-tévesztés
        .filter(|(d, known)| {
            *d <= usize::from(lower.len() > 4) + 1 || (known.len() >= 5 && lower.contains(*known))
        })
        .min()?
        .1;
    Some(crate::tfl!(
        lang,
        "Unknown command: {word}; did you mean {known}? (callgraph help)",
        "Ismeretlen parancs: {word}; erre gondoltál: {known}? (callgraph help)"
    ))
}

fn normalize_with(mut args: Vec<String>, path_is_show: bool) -> Vec<String> {
    resolve_alias(&mut args);
    // `analyze <út>…`: a nyers JSONL-elemzés kifejezett neve → `<út>… --json`
    if args.first().is_some_and(|first| first == "analyze") {
        args.remove(0);
        if !args.iter().any(|a| is_analyze_flag(a)) {
            args.push("--json".to_owned());
        }
        return args;
    }
    let bare = args
        .first()
        .is_some_and(|first| !is_command(first) && !is_help_form(&args));
    if bare && bare_is_show(&args, path_is_show) {
        args.insert(0, "show".to_owned());
    }
    args
}

/// A súgó (`help` elöl, `--help` / `-h` bárhol) és a magában álló verzió-kérés: ezeket a `CliArgs::parse` a puszta
/// alak előtt kezeli.
fn is_help_form(args: &[String]) -> bool {
    let flag = |arg: &String| matches!(arg.as_str(), "--help" | "-h");
    match args {
        [only] => matches!(
            only.as_str(),
            "--help" | "-h" | "help" | "--version" | "-V" | "version"
        ),
        [first, ..] => first == "help" || args.iter().any(flag),
        [] => false,
    }
}

/// A projekt-gráfból számolt nézetek: nincsenek a formázó-registryben (`ShowCommand::graph_view`).
const GRAPH_FORMATS: [&str; 4] = ["arch", "unused", "clusters", "risks"];

/// A hibaüzenetben felsorolt (felhasználónak szánt) formátumok; a belső nevek (`grep-outline`, `method-index`,
/// `body`, `jsonl`) érvényesek, de nem hirdetjük őket. Teszt őrzi, hogy mind létezik.
pub(super) const FORMATS: &str = "outline|api|flow|arch|hotspots|unused|clusters|risks|events|summary|layout|stats|coverage|json|mermaid|dot|routes|middleware|validation|jobs|providers|magic|di|views|inertia|ziggy|forms|models|i18n|classes|props|livewire|filament";

/// Gyakori, nem létező formátumnevek → a nézet, amelyik azt tudja (és hogy mit ad).
const FORMAT_ALIASES: [(&[&str], &str, &str, &str); 7] = [
    (
        &[
            "nplus1", "n+1", "n1", "nplusone", "loops", "loop", "branches", "queries",
        ],
        "flow",
        "branches, loops, N+1 marks",
        "ágak, ciklusok, N+1 jelek",
    ),
    (
        &[
            "cycles",
            "cycle",
            "layers",
            "architecture",
            "circular",
            "graph",
        ],
        "arch",
        "layers, call cycles",
        "rétegek, hívási körök",
    ),
    (
        &["dead", "deadcode", "dead-code", "orphans", "unreferenced"],
        "unused",
        "methods nobody calls",
        "senki által nem hívott metódusok",
    ),
    (
        &[
            "features",
            "feature",
            "slices",
            "communities",
            "community",
            "cluster",
        ],
        "clusters",
        "files that form one feature",
        "az egy funkciót alkotó fájlok",
    ),
    (
        &["pagerank", "centrality", "central", "hot", "top"],
        "hotspots",
        "the most central methods",
        "a legközpontibb metódusok",
    ),
    (
        &["listeners", "event"],
        "events",
        "events with their listeners",
        "események a figyelőikkel",
    ),
    (
        &["text", "tree", "default", "methods"],
        "outline",
        "the default view",
        "az alap nézet",
    ),
];

fn format_exists(name: &str) -> bool {
    GRAPH_FORMATS.contains(&name) || FormatterRegistry::with_defaults().has(name)
}

/// Két rövid név szerkesztési távolsága (a legközelebbi formátum / kapcsoló kereséséhez).
pub(super) fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let cost = previous + usize::from(x != y);
            previous = row[j + 1];
            row[j + 1] = cost.min(previous + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// Az ismeretlen `--format` név hibája (`None`: a név létezik). Ismert tévesztésnél (`nplus1`, `cycles` …) egyetlen
/// rövid sor a jó nézettel; különben a valódi formátumok listája, a legközelebbi névvel.
pub(super) fn unknown_format(name: &str, lang: Lang) -> Option<String> {
    if format_exists(name) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if let Some((_, target, en, hu)) = FORMAT_ALIASES
        .iter()
        .find(|(aliases, ..)| aliases.contains(&lower.as_str()))
    {
        return Some(crate::tfl!(
            lang,
            "Unknown format: {name}; use --format {target} ({en})",
            "Ismeretlen formátum: {name}; a jó nézet: --format {target} ({hu})"
        ));
    }
    let closest = FORMATS
        .split('|')
        .map(|known| (distance(&lower, known), known))
        .filter(|(d, _)| *d <= 2)
        .min()
        .map(|(_, known)| {
            crate::tfl!(
                lang,
                "; did you mean {known}?",
                "; erre gondoltál: {known}?"
            )
        })
        .unwrap_or_default();
    Some(crate::tfl!(
        lang,
        "Unknown format: {name}{closest} ({FORMATS})",
        "Ismeretlen formátum: {name}{closest} ({FORMATS})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn show_options_and_selectors_are_show_in_both_modes() {
        for path_is_show in [true, false] {
            for args in [
                &[".", "--grep", "save"][..],
                &["app", "--format", "arch"],
                &["app", "--format=arch"],
                &[".", "--strings", "x"],
                &["a.php::m", "--body"],
                &["a.php::m"],
                &["C:\\app\\Order.php::save"],
                &["--grep", "save", "app", "--depth", "2", "--compact"],
                &["app", "--uses", "Order.status"],
                &["app", "--project", "/p"],
                &["a.php", "--lines", "1-5"],
                &["--layers", "app"],
            ] {
                let out = normalize_with(s(args), path_is_show);
                assert_eq!(out[0], "show", "{args:?}");
                assert_eq!(&out[1..], &s(args)[..], "{args:?}");
            }
        }
    }

    #[test]
    fn a_plain_path_follows_the_one_switch() {
        assert_eq!(normalize_with(s(&["a.php"]), true), s(&["show", "a.php"]));
        assert_eq!(
            normalize_with(s(&["app", "src"]), true),
            s(&["show", "app", "src"])
        );
        assert_eq!(
            normalize_with(s(&["C:\\app\\Order.php"]), true),
            s(&["show", "C:\\app\\Order.php"])
        );
        assert_eq!(normalize_with(s(&["a.php"]), false), s(&["a.php"]));
        assert_eq!(
            normalize_with(s(&["app", "src"]), false),
            s(&["app", "src"])
        );
    }

    #[test]
    fn raw_json_flags_commands_and_lone_options_stay_as_they_are() {
        for path_is_show in [true, false] {
            for args in [
                &["a.php", "--json"][..],
                &["--no-cache", "a", "b"],
                &["--lang", "php", "src"],
                &["--cache=c.jsonl", "x"],
                &["show", "a.php"],
                &["locate", "x"],
                &["trace", "a.php::m"],
                &["wrap", "a.php"],
                &["--help"],
                &["help", "trace"],
                &["app", "--grep", "x", "--help"],
                &["a.php", "-h"],
                &["--version"],
                &["version"],
                &[],
            ] {
                assert_eq!(normalize_with(s(args), path_is_show), s(args), "{args:?}");
            }
        }
    }

    #[test]
    fn the_current_default_is_the_outline() {
        // a tulajdonos döntéséig: a puszta út outline; ha a kapcsoló átbillen, csak ez a teszt és a súgó első sora
        // változik
        assert_eq!(
            normalize(s(&["a.php"])).first().map(String::as_str),
            Some(if bare_path_is_show() { "show" } else { "a.php" })
        );
    }

    #[test]
    fn every_listed_format_exists() {
        for name in FORMATS.split('|') {
            assert!(format_exists(name), "{name}");
            assert_eq!(unknown_format(name, Lang::En), None, "{name}");
        }
        for (aliases, target, ..) in FORMAT_ALIASES {
            assert!(format_exists(target), "{target}");
            for alias in aliases {
                assert!(!format_exists(alias), "{alias} is a real format");
            }
        }
        // a nem hirdetett belső nevek is érvényesek
        for name in ["jsonl", "method-index", "body"] {
            assert_eq!(unknown_format(name, Lang::En), None, "{name}");
        }
    }

    #[test]
    fn an_unknown_format_names_the_right_view_or_lists_the_real_ones() {
        let flow = unknown_format("nplus1", Lang::En).unwrap();
        assert_eq!(
            flow,
            "Unknown format: nplus1; use --format flow (branches, loops, N+1 marks)"
        );
        for alias in ["loops", "n+1", "N+1"] {
            assert!(
                unknown_format(alias, Lang::En)
                    .unwrap()
                    .contains("--format flow"),
                "{alias}"
            );
        }
        for alias in ["cycles", "layers"] {
            assert!(
                unknown_format(alias, Lang::Hu)
                    .unwrap()
                    .contains("--format arch"),
                "{alias}"
            );
        }
        let typo = unknown_format("hotspot", Lang::En).unwrap();
        assert!(typo.starts_with("Unknown format: hotspot; did you mean hotspots? (outline|api|flow|arch|hotspots|unused|clusters|risks|events|"), "{typo}");
        let other = unknown_format("nope", Lang::Hu).unwrap();
        assert!(
            other.starts_with("Ismeretlen formátum: nope (outline|"),
            "{other}"
        );
    }

    #[test]
    fn mcp_tool_names_are_cli_aliases() {
        for (alias, rest, want) in [
            (
                "find-callers",
                &["a.swift::m"][..],
                &["callers", "a.swift::m"][..],
            ),
            ("find_callers", &["save"], &["callers", "save"]),
            ("project_profile", &[], &["profile"]),
            (
                "method_body",
                &["a.php::m"],
                &["show", "a.php::m", "--body"],
            ),
            ("outline", &["a.php"], &["show", "a.php"]),
        ] {
            let mut args = s(&[alias]);
            args.extend(s(rest));
            assert_eq!(normalize_with(args, true), s(want), "{alias}");
        }
    }

    #[test]
    fn an_unknown_command_word_names_the_closest_command() {
        let typo = unknown_command(&s(&["show", "calers", "x"]), Lang::En).unwrap();
        assert_eq!(
            typo,
            "Unknown command: calers; did you mean callers? (callgraph help)"
        );
        let hu = unknown_command(&s(&["show", "get-callers", "x"]), Lang::Hu).unwrap();
        assert!(hu.contains("erre gondoltál: callers?"), "{hu}");
        // út, szelektor, létező mappa vagy távoli szó: nem parancs-tévesztés
        for args in [
            &["show", "a.php"][..],
            &["show", "src"],
            &["show", "app/Order.php::save"],
            &["show", "zzzzzzzz"],
            &["show", "app"],
            &["callers", "x"],
        ] {
            assert_eq!(unknown_command(&s(args), Lang::En), None, "{args:?}");
        }
    }

    #[test]
    fn distance_counts_edits() {
        assert_eq!(distance("flow", "flow"), 0);
        assert_eq!(distance("hotspot", "hotspots"), 1);
        assert_eq!(distance("--ful", "--full"), 1);
        assert_eq!(distance("abc", ""), 3);
    }
}
