//! `.env*` fájlok: az értékek titkok (jelszavak, API-kulcsok), ezért soha nem kerülhetnek a kimenetre — a kimenet a
//! felhasználó terminálján és az AI-modellnél is landol. Minden, ami ilyen fájl sorait írná ki (`show --lines` /
//! `--strings`, `uses env.X`, `modify`), ezen a modulon át maszkol. Kétség esetén a teljes sor rejtett.

/// Az elrejtett rész jele.
pub(crate) const HIDDEN: &str = "•••";

/// Egy `.env` sor a kimenethez: a maszkolt alak, és ha a sor kulcsot definiál, a kulcs és hogy van-e értéke.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Masked {
    pub text: String,
    pub entry: Option<(String, bool)>,
}

impl Masked {
    fn hidden(text: String) -> Self {
        Self { text, entry: None }
    }
}

/// `.env`, `.env.*`, `*.env`, `.envrc` (az út utolsó tagja szerint).
pub(crate) fn is_env_file(path: &str) -> bool {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    name == ".envrc" || name.starts_with(".env.") || name.ends_with(".env")
}

/// A sorok maszkolva, sorról sorra (a sorszám nem változik); a több soros idézőjeles érték folytatása is rejtett.
pub(crate) fn scan<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<Masked> {
    let mut open: Option<char> = None;
    lines
        .into_iter()
        .map(|line| {
            let line = line.trim_start_matches('\u{feff}').trim();
            if let Some(quote) = open {
                if closes(line, quote) {
                    open = None;
                }
                return Masked::hidden(HIDDEN.to_owned());
            }
            if line.is_empty() {
                return Masked::hidden(String::new());
            }
            // a kikommentezett sorban is lehet régi jelszó
            if line.starts_with('#') {
                return Masked::hidden(format!("# {HIDDEN}"));
            }
            let Some((left, value)) = line.split_once('=') else {
                return Masked::hidden(HIDDEN.to_owned());
            };
            let value = value.trim();
            if let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\''))
                && !closes(&value[1..], quote)
            {
                open = Some(quote);
            }
            let left = left.trim();
            let (prefix, key) = match left.strip_prefix("export ") {
                Some(key) => ("export ", key.trim()),
                None => ("", left),
            };
            if !is_key(key) {
                return Masked::hidden(HIDDEN.to_owned());
            }
            let set =
                !(value.is_empty() || value == "\"\"" || value == "''" || value.starts_with('#'));
            let shown = if set { HIDDEN } else { "" };
            Masked {
                text: format!("{prefix}{key}={shown}"),
                entry: Some((key.to_owned(), set)),
            }
        })
        .collect()
}

/// A `scan` maszkolt sorai.
pub(crate) fn mask_lines(lines: &[String]) -> Vec<String> {
    scan(lines.iter().map(String::as_str))
        .into_iter()
        .map(|line| line.text)
        .collect()
}

/// A teljes fájl maszkolva.
pub(crate) fn mask_text(text: &str) -> String {
    scan(text.lines())
        .into_iter()
        .map(|line| line.text + "\n")
        .collect()
}

fn is_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Van-e a szövegben záró idézőjel (`"`-nél a `\"` nem zár).
fn closes(text: &str, quote: char) -> bool {
    let mut escaped = false;
    text.chars().any(|c| {
        let hit = c == quote && !escaped;
        escaped = quote == '"' && c == '\\' && !escaped;
        hit
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_file_names_are_recognized() {
        for name in [
            ".env",
            "a/.env.testing",
            ".env.dusk.example",
            "prod.env",
            ".envrc",
        ] {
            assert!(is_env_file(name), "{name}");
        }
        for name in ["env.ts", "src/env.rs", ".environment", "a.env/readme.md"] {
            assert!(!is_env_file(name), "{name}");
        }
    }

    #[test]
    fn no_value_survives_the_mask() {
        let text = "APP_KEY=base64:SECRET1\nEMPTY=\nQ=\"\"\n# OLD=SECRET2\nexport T = SECRET3\n\
                    PEM=\"-----BEGIN\nSECRET4==\nSECRET5\"\nSECRET6\nSECRET+7=\nNEXT='x'\n";
        let out = mask_text(text);
        assert!(!out.contains("SECRET"), "{out}");
        assert_eq!(
            out,
            "APP_KEY=•••\nEMPTY=\nQ=\n# •••\nexport T=•••\nPEM=•••\n•••\n•••\n•••\n•••\nNEXT=•••\n"
        );
    }
}
