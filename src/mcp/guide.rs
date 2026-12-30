//! Az MCP-kliensek útmutatója a skill-utasítás forrásából (fordításkor beágyazva), hogy a kettő ne csússzon szét.
//! A skill csak angolul létezik (`skill/SKILL.md` + `skill/ref/*.md`):
//! - `instructions`: az `initialize` válaszába kerülő tömör útmutató — a források `<!-- mcp:<név> -->` …
//!   `<!-- /mcp -->` közé jelölt szakaszai a [`SECTIONS`] sorrendjében, a CLI-kapcsolók az MCP-eszköz / -paraméter
//!   nevére cserélve ([`CLI_TO_MCP`]). A források: az alap SKILL.md (`start`, `output`) és a `ref/mcp.md` (`tools`).
//!   Minden munkamenet elején fizetett szöveg, és a kliensek 2 kB körül levágják: a profillal együtt maradjon alatta;
//! - `manual`: a `guide` eszköz válasza téma nélkül — az alap SKILL.md-törzs (frontmatter és jelölő-sorok nélkül), a
//!   végén a témák MCP-s elérésével ([`TOPIC_HINT`]);
//! - `topic`: a `guide` eszköz válasza `topic`-kal — pontosan az adott `ref/*.md` fájl.

use crate::i18n::Lang;

const SKILL: &str = include_str!("../../skill/SKILL.md");

/// A `guide` témái: név → a beágyazott `skill/ref/<név>.md`.
const TOPICS: [(&str, &str); 19] = [
    ("php", include_str!("../../skill/ref/php.md")),
    ("blade", include_str!("../../skill/ref/blade.md")),
    ("twig", include_str!("../../skill/ref/twig.md")),
    ("livewire", include_str!("../../skill/ref/livewire.md")),
    ("filament", include_str!("../../skill/ref/filament.md")),
    ("js", include_str!("../../skill/ref/js.md")),
    ("jsx", include_str!("../../skill/ref/jsx.md")),
    ("vue", include_str!("../../skill/ref/vue.md")),
    ("css", include_str!("../../skill/ref/css.md")),
    ("rust", include_str!("../../skill/ref/rust.md")),
    ("swift", include_str!("../../skill/ref/swift.md")),
    ("kotlin", include_str!("../../skill/ref/kotlin.md")),
    ("python", include_str!("../../skill/ref/python.md")),
    ("go", include_str!("../../skill/ref/go.md")),
    ("gen", include_str!("../../skill/ref/gen.md")),
    ("modify", include_str!("../../skill/ref/modify.md")),
    ("mcp", include_str!("../../skill/ref/mcp.md")),
    ("formats", include_str!("../../skill/ref/formats.md")),
    ("reference", include_str!("../../skill/ref/reference.md")),
];

/// A kivágott szakaszok, az útmutatóbeli sorrendjükben (a munkamegosztás és a `locate` elöl, utána az eszközök).
const SECTIONS: [&str; 3] = ["start", "tools", "output"];

/// A `manual` vége: a SKILL.md `ref/<név>.md` fájljai a fájlrendszer nélküli MCP-kliensnek a `guide` témái (a
/// SKILL.md-ben ez a mondat csak token lenne: ott a fájlok olvashatók).
const TOPIC_HINT: &str = "\nMCP: `guide {topic: \"<name>\"}` returns `ref/<name>.md` (e.g. `guide {topic: \"formats\"}`).\n";

/// Egy jelölt szakasz vége.
const END: &str = "<!-- /mcp -->";

/// CLI-kapcsoló → MCP-eszköz / -paraméter (a jelölt szakaszokban, backtickkel együtt). A név szerinti hívó-minta
/// idézőjelei is lekerülnek: MCP-n a `pattern` sima JSON-string.
const CLI_TO_MCP: [(&str, &str); 15] = [
    ("`--grep`", "`find_callers`"),
    ("`--depth`", "`depth`"),
    ("`--strings`", "`search` (strings)"),
    ("`--const`", "`search` (constants)"),
    ("`--body`", "`method_body`"),
    ("`--raw`", "`raw: true`"),
    ("`--doc`", "`doc: true`"),
    ("`--guess`", "`guess: true`"),
    ("`--full`", "`full: true`"),
    ("`--project`", "`project`"),
    ("`--format`", "`format`"),
    ("`--all`", "`all: true`"),
    ("`profile`", "`project_profile`"),
    ("`'(^|::|\\.|->)", "`(^|::|\\.|->)"),
    ("$'`", "$`"),
];

fn topic_source(name: &str) -> Option<&'static str> {
    TOPICS
        .iter()
        .find(|(topic, _)| *topic == name)
        .map(|(_, text)| *text)
}

/// Az összes jelölt szakasz forrása: az alap és a szakaszt tartalmazó referencia-fájl.
fn marked_sources() -> String {
    format!("{SKILL}\n{}", topic_source("mcp").unwrap_or_default())
}

/// Az `initialize` válaszának `instructions` mezője.
pub(crate) fn instructions() -> String {
    instructions_from(&marked_sources())
}

/// Az útmutató vége (`initialize`): a munkakönyvtár tömör projekt-profilja (`profile`: a nevekből, gyorsan, elemzés
/// nélkül — `crate::profile::startup_summary`), vagy ha a munkakönyvtár nem projekt (pl. Claude Desktop), egy tipp a
/// `project_profile` eszközre.
pub(crate) fn startup_text(profile: Option<&str>, lang: Lang) -> String {
    match profile {
        Some(profile) => {
            let mut text = lang
                .pick(
                    "\nProject (details: `project_profile`; `layer` narrows a query):\n",
                    "\nProjekt (részletek: `project_profile`; a `layer` szűkíti a lekérdezést):\n",
                )
                .to_owned();
            text.push_str(profile);
            text
        }
        None => lang
            .pick(
                "\nUnfamiliar project: `project_profile` first, then narrow queries with `layer`.\n",
                "\nIsmeretlen projekt: előbb a `project_profile`, utána a lekérdezések szűkíthetők a `layer` paraméterrel.\n",
            )
            .to_owned(),
    }
}

/// A `guide` eszköz válasza téma nélkül: az alap skill-útmutató.
pub(crate) fn manual() -> String {
    manual_from(SKILL) + TOPIC_HINT
}

/// A `guide` eszköz válasza `topic`-kal: pontosan a téma `ref/*.md` fájlja; ismeretlen témára hibaüzenet.
pub(crate) fn topic(name: &str) -> Result<String, String> {
    topic_source(name).map(str::to_owned).ok_or_else(|| {
        let names: Vec<&str> = TOPICS.iter().map(|(topic, _)| *topic).collect();
        format!("unknown topic `{name}`; available: {}", names.join(", "))
    })
}

fn instructions_from(source: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let parts: Vec<&str> = SECTIONS
        .iter()
        .filter_map(|name| section(&source, name))
        .collect();
    let mut text = parts.join("\n\n");
    for (cli, mcp) in CLI_TO_MCP {
        text = text.replace(cli, mcp);
    }
    text.push('\n');
    text
}

/// A `<!-- mcp:<name> -->` és a következő `<!-- /mcp -->` közötti szöveg; `None`, ha a jelölő hiányzik vagy
/// többször szerepel.
fn section<'a>(source: &'a str, name: &str) -> Option<&'a str> {
    let start = format!("<!-- mcp:{name} -->\n");
    let mut found = source.match_indices(start.as_str());
    let (at, _) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let body = &source[at + start.len()..];
    let end = body.find(END)?;
    Some(body[..end].trim_end())
}

fn manual_from(source: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let body = source
        .strip_prefix("---\n")
        .and_then(|rest| {
            rest.find("\n---\n")
                .map(|end| &rest[end + "\n---\n".len()..])
        })
        .unwrap_or(source.as_str());
    let mut text = body
        .trim_start()
        .lines()
        .filter(|line| !is_marker(line))
        .collect::<Vec<_>>()
        .join("\n");
    text.push('\n');
    text
}

fn is_marker(line: &str) -> bool {
    line == END || (line.starts_with("<!-- mcp:") && line.ends_with(" -->"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Az útmutatóban név szerint szereplő eszközök (a `notes` és a `projects` csak helyzettől függően van a listán,
    /// a `package_usage` ritka: ezeket a `tools/list` mutatja be).
    const TOOLS: [&str; 11] = [
        "locate",
        "outline",
        "method_body",
        "find_callers",
        "search",
        "framework_view",
        "trace",
        "field",
        "impact",
        "project_profile",
        "guide",
    ];

    /// A munkakönyvtár útmutató-vége, ahogy a szerver összerakja.
    fn startup_note(root: &std::path::Path, lang: Lang) -> String {
        startup_text(crate::profile::startup_summary(root, lang).as_deref(), lang)
    }

    #[test]
    fn every_section_is_marked_once() {
        let src = marked_sources();
        for name in SECTIONS {
            let text = section(&src, name).unwrap_or_else(|| panic!("section {name}"));
            assert!(!text.trim().is_empty(), "section {name} is empty");
            assert!(!text.contains("<!-- mcp:"), "nested marker in {name}");
        }
        // nincs más (elírt / árva) jelölő
        assert_eq!(src.matches("<!-- mcp:").count(), SECTIONS.len());
        assert_eq!(src.matches(END).count(), SECTIONS.len());
    }

    #[test]
    fn instructions_are_compact_and_complete() {
        let text = instructions();
        let lines = text.lines().count();
        assert!((4..=12).contains(&lines), "{lines} lines");
        // minden munkamenet elején a kontextusban van, a profillal együtt 2 kB alatt kell maradnia: tartsd 1,2 kB alatt
        assert!(text.len() <= 1200, "{} bytes", text.len());
        for item in [
            "`(^|::|\\.|->)",
            "`root:`",
            "`via ",
            "`?::",
            "`full: true`",
            "400",
            // a ritkább módok, amelyekért az agentek a teljes súgót olvasták végig
            "`effects`",
            "`to`",
            "`budget`",
            "`format`",
            "arch",
            "flow",
        ] {
            assert!(text.contains(item), "missing {item}\n{text}");
        }
        for tool in TOOLS {
            assert!(text.contains(&format!("`{tool}`")), "{tool}");
        }
        // a `next` alapból nincs a listán (`--next` nélkül rejtett): az útmutató sem hirdeti
        assert!(!text.contains("`next`"), "{text}");
        // a `full: true` ára is ott van: nem csalogat korlátlan kimenetre
        assert!(text.contains("10k+"), "{text}");
        // csak MCP-nevek: CLI-kapcsoló, shell-parancs és idézett minta nem maradhat benne
        assert!(!text.contains("`--"), "CLI flag left\n{text}");
        assert!(!text.contains("bash "), "shell command left");
        assert!(!text.contains("`'"), "quoted pattern left");
        assert!(!text.contains("<!--"), "marker left");
    }

    #[test]
    fn start_section_carries_the_first_move_with_mcp_names() {
        let text = instructions();
        let start = text.lines().next().unwrap_or_default();
        // az első lépés: locate → outline → method_body → find_callers, MCP-nevekkel, CLI-kapcsoló nélkül
        let mut at = 0;
        for tool in ["`locate`", "outline", "`method_body`", "`find_callers`"] {
            let found = start[at..].find(tool);
            assert!(found.is_some(), "{tool} in order\n{start}");
            at += found.unwrap_or(0);
        }
        assert!(start.contains("INSTEAD of Grep / Read"), "{start}");
        assert!(start.contains("Grep only for exact text"), "{start}");
        assert!(start.contains("Read only for a line range"), "{start}");
        assert!(!start.contains("--"), "CLI flag left\n{start}");
        assert!(!start.contains("bash "), "shell command left");
    }

    #[test]
    fn startup_note_names_the_profile_tool_without_cli_flags() {
        let dir = std::env::temp_dir().join(format!("callgraph-guide-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app/Http/Controllers")).unwrap();
        // projekt-jel nélkül: csak a tipp
        for lang in Lang::ALL {
            let text = startup_note(&dir, lang);
            assert!(text.contains("`project_profile`"), "{lang:?}: {text}");
            assert!(!text.contains("`--"), "{lang:?}: {text}");
        }
        std::fs::write(dir.join("composer.json"), "{}").unwrap();
        std::fs::write(
            dir.join("app/Http/Controllers/UserController.php"),
            "<?php\nclass UserController {}\n",
        )
        .unwrap();
        let text = startup_note(&dir, Lang::En);
        assert!(text.contains("profile: "), "{text}");
        assert!(text.contains("controller"), "{text}");
        assert!(!text.contains("💡"), "{text}");
        // indulási token: legfeljebb fejléc + profil + stack + rétegek címe + 6 réteg + a maradék száma
        assert!(text.lines().count() <= 12, "{text}");
        for dropped in ["patterns:", "unknown:", "vendor:", "--full"] {
            assert!(!text.contains(dropped), "{dropped}: {text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crlf_sources_give_the_same_text() {
        let crlf = marked_sources().replace('\n', "\r\n");
        assert_eq!(instructions_from(&crlf), instructions());
        assert_eq!(
            manual_from(&SKILL.replace('\n', "\r\n")) + TOPIC_HINT,
            manual()
        );
    }

    #[test]
    fn topics_match_the_reference_directory_and_the_router() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("skill/ref");
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        files.sort();
        let mut names: Vec<String> = TOPICS.iter().map(|(n, _)| format!("{n}.md")).collect();
        names.sort();
        assert_eq!(files, names);
        // a SKILL.md egyszer sorolja fel a témákat (`ref/<name>.md`: a név backtickben); az MCP-s elérés a `manual` végén
        assert!(SKILL.contains("`ref/<name>.md`"), "the reference line");
        let read_next = SKILL.split("## Read next").nth(1).unwrap_or_default();
        for (name, _) in TOPICS {
            assert!(read_next.contains(&format!("`{name}`")), "{name}");
        }
        assert!(
            !SKILL.contains("guide {topic:"),
            "the MCP hint is not paid on every skill load"
        );
        assert!(manual().contains("guide {topic:"), "the MCP hint");
    }

    #[test]
    fn every_topic_returns_exactly_its_file_starting_with_its_heading() {
        for (name, _) in TOPICS {
            let text = topic(name).unwrap_or_else(|e| panic!("{name}: {e}"));
            let file = std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("skill/ref")
                    .join(format!("{name}.md")),
            )
            .unwrap();
            assert_eq!(
                text.replace("\r\n", "\n"),
                file.replace("\r\n", "\n"),
                "{name}"
            );
            assert!(text.starts_with("# callgraph — "), "{name}: {text}");
            assert!(text.len() > 200, "{name}");
        }
    }

    #[test]
    fn unknown_topic_is_an_error_listing_the_topics() {
        let err = topic("cobol").unwrap_err();
        assert!(err.contains("unknown topic `cobol`"), "{err}");
        for (name, _) in TOPICS {
            assert!(err.contains(name), "{err}");
        }
        assert!(topic("").is_err());
        assert!(topic("Php").is_err());
    }

    #[test]
    fn manual_is_the_core_body_without_frontmatter_and_markers() {
        let text = manual();
        assert!(text.starts_with("# callgraph — code map without Read\n"));
        assert!(!text.contains("<!--"));
        assert!(!text.contains("\nname: callgraph"));
        assert!(text.contains("## Read next"));
        assert!(text.contains("`--grep`"), "the long form keeps the CLI");
        // a kérdés → hívás útválasztó: e nélkül az agentek a teljes súgót olvasták végig
        for call in [
            "--format arch",
            "--format hotspots",
            "--format unused",
            "--format flow",
            "--format events",
            "--effects",
            "--to B",
            "--budget",
            "field Order.status",
            "--uses",
            "callers Order.status",
            "--lines",
            "::__top__",
        ] {
            assert!(text.contains(call), "missing {call}");
        }
        assert!(text.contains("guide {topic:"), "the MCP hint");
        // minden skill-betöltéskor fizetett szöveg: a keret emelése előtt vágj máshol
        assert!(
            text.len() <= 3_600,
            "the core manual is {} bytes",
            text.len()
        );
        assert!(text.ends_with('\n') && !text.ends_with("\n\n"));
    }
}
