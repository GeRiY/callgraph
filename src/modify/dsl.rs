//! A `modify` szerkesztő-nyelve: `@@ <cím> <művelet> [egysoros tartalom]` parancssorok, alattuk nyersen a többsoros
//! tartalom a következő `@@`-ig. Nincs idézőjel, nincs escape (a tartalomban egy `@@ `-vel kezdődő sor: `\@@ `).
//!
//! ```text
//! @@ file app/Pay.php@7f3a        ← fájl (és opcionális verzió); egy szövegben több fájl is lehet
//! @@ 52 s/'EUR'/$currency/        ← szövegrész cseréje a sorban (szó szerinti; `g` = minden előfordulás)
//! @@ 5 > use App\Money;           ← beszúrás a sor után (`<` = elé)
//! @@ 47-48 =                      ← a sorok cseréje az alábbi tartalomra
//! $amount = $order->total;
//! @@ 60-63 -                      ← törlés
//! @@ refund{} =                   ← a metódus törzse
//! ```
//!
//! Címek: `42`, `42-45`, `charge` / `Pay::charge` (metódus), `charge{}` (törzs), `charge:3-4` (a metódus 3–4. sora),
//! `Pay$` (az osztály vége), `0` (a fájl eleje), `$` (a fájl vége). A sorszámok az eredeti (látott) fájlra vonatkoznak.

/// Egy cím (a feloldás az `addr` modulban).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Addr {
    /// `42` / `42-45` (1-alapú, zárt tartomány).
    Lines(usize, usize),
    /// `0`: a fájl eleje (csak beszúráshoz).
    Start,
    /// `$`: a fájl vége (csak beszúráshoz).
    End,
    /// `charge` / `Pay::charge`: a metódus (a docblock nélkül).
    Method(String),
    /// `charge{}`: a metódus törzse.
    Body(String),
    /// `charge:3-4`: a metódus 3–4. sora (a metódus első sora az 1.).
    MethodLines(String, usize, usize),
    /// `Pay$`: az osztály vége (a záró `}` elé; csak beszúráshoz).
    ClassEnd(String),
}

/// Egy `s/régi/új/[g]` csere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subst {
    pub old: String,
    pub new: String,
    pub all: bool,
}

/// A művelet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// `=`: csere a tartalomra (üres tartalom = törlés).
    Replace(Vec<String>),
    /// `>`: beszúrás a cím után.
    After(Vec<String>),
    /// `<`: beszúrás a cím elé.
    Before(Vec<String>),
    /// `-`: törlés.
    Delete,
    /// `s/a/b/`: szövegrész-csere(k) a cím sorai(ban).
    Subst(Vec<Subst>),
}

/// Egy szerkesztés: cím + művelet, és a parancssor sorszáma a bemenetben (a hibaüzenethez).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub addr: Addr,
    pub action: Action,
    pub input_line: usize,
}

/// Egy fájl szerkesztései.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEdits {
    pub path: String,
    pub rev: Option<String>,
    pub edits: Vec<Edit>,
}

/// Egysoros, felhasználónak szánt értelmezési hiba (`input L3: …`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn err(line: usize, en: &str, hu: &str) -> ParseError {
    ParseError(crate::tf!(
        "edits L{}: {}",
        "edits L{}: {}",
        line,
        crate::i18n::tr(en, hu)
    ))
}

/// `út[@rev]` szétválasztása (a rev 4–64 hex karakter).
pub fn split_rev(spec: &str) -> (String, Option<String>) {
    if let Some((path, rev)) = spec.rsplit_once('@')
        && (4..=64).contains(&rev.len())
        && rev.chars().all(|c| c.is_ascii_hexdigit())
        && !path.is_empty()
    {
        return (path.to_owned(), Some(rev.to_ascii_lowercase()));
    }
    (spec.to_owned(), None)
}

/// A szerkesztő-szöveg értelmezése. A `default_path` az első `@@ file` előtti szerkesztések fájlja (a parancssori
/// `<fájl>[@rev]`); ha nincs, a szövegnek `@@ file`-lal kell kezdődnie.
pub fn parse(text: &str, default_path: Option<&str>) -> Result<Vec<FileEdits>, ParseError> {
    let mut files: Vec<FileEdits> = Vec::new();
    if let Some(spec) = default_path {
        let (path, rev) = split_rev(spec);
        files.push(FileEdits {
            path,
            rev,
            edits: Vec::new(),
        });
    }
    // a nyitott (többsoros tartalmat gyűjtő) szerkesztés: (fájl-index, szerkesztés-index)
    let mut open: Option<(usize, usize)> = None;
    let mut saw_command = false;
    for (index, raw) in text.split('\n').enumerate() {
        let line_no = index + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        // a parancssor előtt állhat behúzás (behúzott heredoc, JSON-szöveg)
        if let Some(rest) = line.trim_start().strip_prefix("@@") {
            saw_command = true;
            let rest = rest.trim();
            if let Some(spec) = rest.strip_prefix("file ").map(str::trim) {
                if spec.is_empty() {
                    return Err(err(
                        line_no,
                        "`@@ file` needs a path",
                        "az `@@ file` után út kell",
                    ));
                }
                let (path, rev) = split_rev(spec);
                // a parancssori fájl, ha még nincs szerkesztése: az `@@ file` felülírja (ugyanaz a fájl: a verziót adja)
                if files.len() == 1 && files[0].edits.is_empty() {
                    let rev = if files[0].path == path {
                        rev.or(files[0].rev.take())
                    } else {
                        rev
                    };
                    files[0] = FileEdits {
                        path,
                        rev,
                        edits: Vec::new(),
                    };
                } else if files.iter().any(|f| f.path == path) {
                    // a sorszámok a látott fájlra vonatkoznak: egy fájl szerkesztései egy `@@ file` alatt
                    return Err(err(
                        line_no,
                        "the same file twice — put all its edits under one `@@ file`",
                        "ugyanaz a fájl kétszer — az összes szerkesztése egy `@@ file` alá",
                    ));
                } else {
                    files.push(FileEdits {
                        path,
                        rev,
                        edits: Vec::new(),
                    });
                }
                open = None;
                continue;
            }
            if files.is_empty() {
                return Err(err(
                    line_no,
                    "no file: give <file> or start with `@@ file <path>`",
                    "nincs fájl: add meg a <fájl>-t, vagy kezdd így: `@@ file <út>`",
                ));
            }
            let edit = parse_command(rest, line_no)?;
            let file = files.len() - 1;
            files[file].edits.push(edit);
            let at = files[file].edits.len() - 1;
            // a tartalmas művelet nyitva marad a következő `@@`-ig: az egysoros szöveg után jövő sorok is az övéi
            open = match &files[file].edits[at].action {
                Action::Replace(_) | Action::After(_) | Action::Before(_) => Some((file, at)),
                _ => None,
            };
            continue;
        }
        // tartalomsor: a nyitott szerkesztéshez; `\@@` → `@@`
        let content = line
            .strip_prefix('\\')
            .filter(|l| l.starts_with("@@"))
            .unwrap_or(line);
        match open {
            Some((file, at)) => match &mut files[file].edits[at].action {
                Action::Replace(c) | Action::After(c) | Action::Before(c) => {
                    c.push(content.to_owned())
                }
                _ => unreachable!("only content actions stay open"),
            },
            None if line.trim().is_empty() => {}
            None => {
                return Err(if saw_command {
                    err(
                        line_no,
                        "a line outside any edit — only `=`, `>` and `<` take content lines",
                        "szerkesztésen kívüli sor — tartalomsort csak az `=`, `>` és `<` kap",
                    )
                } else {
                    err(
                        line_no,
                        "edits start with `@@ <where> <op>` (e.g. `@@ 42 = new line`)",
                        "a szerkesztés `@@ <hol> <művelet>`-tel kezdődik (pl. `@@ 42 = új sor`)",
                    )
                });
            }
        }
    }
    // a többsoros tartalom végén a bemenet záró üres sora (heredoc / szöveg vége) nem része a tartalomnak
    for file in &mut files {
        for edit in &mut file.edits {
            if let Action::Replace(c) | Action::After(c) | Action::Before(c) = &mut edit.action {
                while c.last().is_some_and(|l| l.is_empty()) {
                    c.pop();
                }
            }
        }
    }
    files.retain(|f| !f.edits.is_empty());
    if files.is_empty() {
        return Err(ParseError(
            crate::t!("no edits given", "nincs szerkesztés megadva").to_owned(),
        ));
    }
    Ok(files)
}

/// Egy parancssor (`@@` után): `<cím> <művelet> [tartalom]`.
fn parse_command(rest: &str, line: usize) -> Result<Edit, ParseError> {
    let (addr_text, op_text) = match rest.find(char::is_whitespace) {
        Some(at) => (&rest[..at], rest[at..].trim_start()),
        None => (rest, ""),
    };
    if addr_text.is_empty() {
        return Err(err(
            line,
            "missing address after `@@`",
            "hiányzik a cím az `@@` után",
        ));
    }
    let addr = parse_addr(addr_text, line)?;
    let action = parse_action(op_text, line)?;
    // a címhez nem illő művelet
    match (&addr, &action) {
        (Addr::Start | Addr::End | Addr::ClassEnd(_), Action::After(_) | Action::Before(_)) => {}
        (Addr::Start | Addr::End | Addr::ClassEnd(_), _) => {
            return Err(err(
                line,
                "`0`, `$` and `Class$` only take `>` or `<` (insert)",
                "a `0`, a `$` és az `Osztály$` csak `>` vagy `<` (beszúrás) lehet",
            ));
        }
        _ => {}
    }
    Ok(Edit {
        addr,
        action,
        input_line: line,
    })
}

fn number(text: &str, line: usize) -> Result<usize, ParseError> {
    text.parse::<usize>().map_err(|_| {
        err(
            line,
            &format!("not a line number: `{text}`"),
            &format!("nem sorszám: `{text}`"),
        )
    })
}

/// `a-b` vagy `a` → (a, b), 1-alapú; `a ≤ b`.
fn range(text: &str, line: usize) -> Result<(usize, usize), ParseError> {
    let (a, b) = match text.split_once('-') {
        Some((a, b)) => (number(a, line)?, number(b, line)?),
        None => {
            let n = number(text, line)?;
            (n, n)
        }
    };
    if a == 0 || b < a {
        return Err(err(
            line,
            &format!("bad line range `{text}` (lines start at 1, start ≤ end)"),
            &format!("hibás sortartomány: `{text}` (a sorok 1-től számozódnak, eleje ≤ vége)"),
        ));
    }
    Ok((a, b))
}

fn symbol_ok(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '\\' | '.' | '$' | '-'))
}

fn parse_addr(text: &str, line: usize) -> Result<Addr, ParseError> {
    if text == "0" {
        return Ok(Addr::Start);
    }
    if text == "$" {
        return Ok(Addr::End);
    }
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        let (a, b) = range(text, line)?;
        return Ok(Addr::Lines(a, b));
    }
    if let Some(name) = text.strip_suffix("{}") {
        return checked(name, line).map(|n| Addr::Body(n.to_owned()));
    }
    if let Some(name) = text.strip_suffix('$')
        && !name.ends_with('$')
    {
        return checked(name, line).map(|n| Addr::ClassEnd(n.to_owned()));
    }
    // `charge:3-4` (de a `Pay::charge` kettőspontja nem tartomány)
    if let Some((name, rel)) = text.rsplit_once(':')
        && !name.ends_with(':')
        && rel.starts_with(|c: char| c.is_ascii_digit())
    {
        let (a, b) = range(rel, line)?;
        return checked(name, line).map(|n| Addr::MethodLines(n.to_owned(), a, b));
    }
    checked(text, line).map(|n| Addr::Method(n.to_owned()))
}

fn checked(name: &str, line: usize) -> Result<&str, ParseError> {
    if symbol_ok(name) {
        Ok(name)
    } else {
        Err(err(
            line,
            &format!(
                "unknown address `{name}` — use a line (42, 42-45), a method (charge, Pay::charge, charge{{}}, charge:3), Class$, 0 or $"
            ),
            &format!(
                "ismeretlen cím: `{name}` — sor (42, 42-45), metódus (charge, Pay::charge, charge{{}}, charge:3), Osztály$, 0 vagy $"
            ),
        ))
    }
}

fn parse_action(text: &str, line: usize) -> Result<Action, ParseError> {
    let inline = |rest: &str| -> Vec<String> {
        let rest = rest.strip_prefix(' ').unwrap_or(rest);
        if rest.is_empty() {
            Vec::new()
        } else {
            vec![rest.to_owned()]
        }
    };
    if let Some(rest) = text.strip_prefix('=') {
        return Ok(Action::Replace(inline(rest)));
    }
    if let Some(rest) = text.strip_prefix('>') {
        return Ok(Action::After(inline(rest)));
    }
    if let Some(rest) = text.strip_prefix('<') {
        return Ok(Action::Before(inline(rest)));
    }
    if text == "-" {
        return Ok(Action::Delete);
    }
    if text.starts_with('s')
        && text[1..].starts_with(|c: char| !c.is_alphanumeric() && !c.is_whitespace())
    {
        return parse_substs(text, line).map(Action::Subst);
    }
    Err(err(
        line,
        &format!("unknown operation `{text}` — use `=`, `>`, `<`, `-` or `s/old/new/`"),
        &format!("ismeretlen művelet: `{text}` — `=`, `>`, `<`, `-` vagy `s/régi/új/`"),
    ))
}

/// Egy vagy több `s<d>régi<d>új<d>[g]`, szóközzel elválasztva; a határoló bármilyen nem betű/szám karakter.
fn parse_substs(text: &str, line: usize) -> Result<Vec<Subst>, ParseError> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut chars = rest.chars();
        if chars.next() != Some('s') {
            return Err(err(
                line,
                &format!("expected another `s/old/new/`, got `{rest}`"),
                &format!("újabb `s/régi/új/` jönne, de ez áll: `{rest}`"),
            ));
        }
        let Some(delim) = chars.next() else {
            break;
        };
        let body = chars.as_str();
        let mut parts = body.splitn(3, delim);
        let (Some(old), Some(new), Some(tail)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(err(
                line,
                &format!("unterminated `s{delim}…{delim}…{delim}` — it needs three `{delim}`"),
                &format!("lezáratlan `s{delim}…{delim}…{delim}` — három `{delim}` kell"),
            ));
        };
        if old.is_empty() {
            return Err(err(
                line,
                "`s///` needs a non-empty old text",
                "az `s///` régi része nem lehet üres",
            ));
        }
        let (all, tail) = match tail.strip_prefix('g') {
            Some(t) if t.is_empty() || t.starts_with(' ') => (true, t),
            _ => (false, tail),
        };
        out.push(Subst {
            old: old.to_owned(),
            new: new.to_owned(),
            all,
        });
        rest = tail.trim_start();
    }
    Ok(out)
}
