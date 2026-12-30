//! Minta: fehérlista. A napi alap-csomag `opts` mezőjébe CSAK az itt felsorolt kapcsoló- / MCP-paraméter-NEVEK
//! kerülhetnek; ami nincs a listán, az nem rögzül, érték soha.

/// Az ismert nevek (a CLI `--név`, az MCP-paraméter `_` helyett `-`-lel). Mind `[a-z][a-z0-9_-]{0,23}`.
const ALLOWED: [&str; 70] = [
    "after",
    "all",
    "allow",
    "at",
    "auto-update",
    "before",
    "body",
    "budget",
    "by-layer",
    "cache",
    "calls",
    "category",
    "check",
    "client",
    "compact",
    "const",
    "days",
    "def",
    "depth",
    "deps",
    "dev",
    "diff",
    "doc",
    "dry",
    "dry-run",
    "effects",
    "events",
    "expect",
    "force",
    "format",
    "from",
    "full",
    "generate",
    "grep",
    "guess",
    "in",
    "into",
    "json",
    "keep-table",
    "lang",
    "layer",
    "layers",
    "limit",
    "lines",
    "method",
    "next",
    "no-cache",
    "no-cochange",
    "no-gitignore",
    "no-imports",
    "notes",
    "open",
    "packages",
    "pin",
    "project",
    "raw",
    "replace",
    "signatures",
    "staged",
    "strict",
    "strings",
    "tests",
    "to",
    "uninstall",
    "upsert",
    "user",
    "uses",
    "with-vendor",
    "write",
    "yes",
];

/// Ezek után a következő argumentum érték (akkor is, ha `--`-szal kezdődik): nem név.
const VALUED: [&str; 13] = [
    "category", "const", "depth", "format", "grep", "layer", "limit", "lines", "notes", "project",
    "strings", "to", "uses",
];

/// A listán lévő név, ha ismert.
fn known(name: &str) -> Option<&'static str> {
    let name = name.replace('_', "-");
    ALLOWED.iter().copied().find(|allowed| *allowed == name)
}

/// Egy parancssor (vagy MCP-ből képzett kapcsoló-lista) ismert kapcsoló-nevei, ismétlés nélkül; a `--` utáni rész
/// és az értékek kimaradnak.
pub(crate) fn names(args: &[String]) -> Vec<&'static str> {
    let mut found = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        let Some(flag) = arg.strip_prefix("--") else {
            continue;
        };
        let (flag, inline) = flag
            .split_once('=')
            .map_or((flag, false), |(flag, _)| (flag, true));
        if let Some(name) = known(flag) {
            push(&mut found, name);
            if !inline && VALUED.contains(&name) {
                iter.next();
            }
        }
    }
    found
}

/// Egy név felvétele, ha a listán van és még nincs benne.
pub(crate) fn add(found: &mut Vec<&'static str>, name: &str) {
    if let Some(name) = known(name) {
        push(found, name);
    }
}

fn push(found: &mut Vec<&'static str>, name: &'static str) {
    if !found.contains(&name) {
        found.push(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_fits_the_server_pattern_once() {
        for (i, name) in ALLOWED.iter().enumerate() {
            assert!(name.len() <= 24, "{name}");
            assert!(name.starts_with(|c: char| c.is_ascii_lowercase()), "{name}");
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'),
                "{name}"
            );
            assert!(!ALLOWED[..i].contains(name), "{name}");
        }
    }

    #[test]
    fn only_listed_names_survive_and_values_never() {
        let args: Vec<String> = [
            "show",
            "app/SecretShop.php",
            "--grep",
            "--full",
            "--format=flow",
            "--zebraSecret",
            "--depth",
            "3",
            "--body",
            "--body",
            "--",
            "--raw",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        assert_eq!(names(&args), ["grep", "format", "depth", "body"]);
        let mut found = Vec::new();
        add(&mut found, "keep_table");
        add(&mut found, "SecretShop");
        assert_eq!(found, ["keep-table"]);
    }
}
