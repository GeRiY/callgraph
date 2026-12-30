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
//! Címek: `42`, `42-45`, `1-$` (a fájl végéig), `charge` / `Pay::charge` (metódus), `charge{}` (törzs), `charge:3-4` (a
//! Sor- és regex-cím mögé `in Pay::charge` írható: a soroknak azon belül kell lenniük, különben elutasítás.
//! metódus 3–4. sora), `Pay$` (az osztály vége), `0` (a fájl eleje), `$` (a fájl vége), `/regex/[+N]` (az egyetlen
//! illeszkedő sor, N-nel lejjebb), `charge/regex/` (az első illeszkedés a metódusban), `name>` / `name<` (beszúrás az
//! egész elem — függvény, metódus, típus — után / elé), `mod$` (a legfelső szintű elemek vége, a záró tesztmodul előtt).
//! A sorszámok az eredeti (látott) fájlra vonatkoznak.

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
    /// `/regex/[+N]` vagy `charge/regex/[+N]`: a regexre illeszkedő sor (`scope`: csak az első illeszkedés a
    /// metódusban; nélküle pontosan egy illeszkedés kell), `offset` sorral lejjebb.
    Regex {
        scope: Option<String>,
        pattern: String,
        offset: usize,
    },
    /// `name>` / `name<`: az egész elem (függvény, metódus, struct, enum, impl) után / elé beszúrás.
    Item(String),
    /// `mod$`: a legfelső szintű elemek vége (a záró `mod tests` előtt; csak beszúráshoz).
    TopEnd,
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
    /// `@@ 42 in Osztály::metódus …`: a címzett soroknak ezen a szimbólumon belül kell lenniük.
    pub pin: Option<String>,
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
    parse_with(text, default_path, true)
}

/// Mint a `parse`; `force == false`: a nyitott tartalom közben megjelenő, művelet-alakú, cím nélküli sor hiba
/// (`s/b/B/`, `= x`, `> x`, `< x`, `-`): nem szöveg, hanem egy elfelejtett `@@ <cím>`.
pub fn parse_with(
    text: &str,
    default_path: Option<&str>,
    force: bool,
) -> Result<Vec<FileEdits>, ParseError> {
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
        if !force && open.is_some() && looks_like_operation(line) {
            return Err(err(
                line_no,
                &format!(
                    "line {line_no} looks like an operation but has no address; put `@@ <addr>` before it (or indent it / use a separate @@ block if it is meant as text)"
                ),
                &format!(
                    "a(z) {line_no}. sor műveletnek látszik, de nincs címe; tedd elé: `@@ <cím>` (vagy húzd be / külön @@ blokkba, ha szöveg)"
                ),
            ));
        }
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

/// Címtelen `s/a/b/` (a `s` után elválasztó): a hiba külön üzenetet kap.
fn bare_subst(rest: &str) -> bool {
    let mut chars = rest.chars();
    chars.next() == Some('s')
        && chars.next().is_some_and(|d| {
            !d.is_alphanumeric()
                && !d.is_whitespace()
                && !matches!(d, '_' | ':' | '\\' | '.' | '$' | '-' | '{')
        })
}

/// `/regex/[+N]` vagy `név/regex/[+N]` cím (a regex szóközt is tartalmazhat; `\/` = `/`), és utána a művelet szövege.
fn regex_addr(rest: &str, line: usize) -> Result<Option<(Addr, &str)>, ParseError> {
    let Some(slash) = rest.find('/') else {
        return Ok(None);
    };
    let scope = &rest[..slash];
    if !scope.is_empty()
        && (scope.contains(char::is_whitespace)
            || !symbol_ok(scope)
            || scope.starts_with(|c: char| c.is_ascii_digit()))
    {
        return Ok(None);
    }
    let body = &rest[slash + 1..];
    let mut pattern = String::new();
    let mut close = None;
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some((_, '/')) => pattern.push('/'),
                Some((_, n)) => {
                    pattern.push('\\');
                    pattern.push(n);
                }
                None => pattern.push('\\'),
            },
            '/' => {
                close = Some(i);
                break;
            }
            _ => pattern.push(c),
        }
    }
    let Some(close) = close else {
        return Err(err(
            line,
            "unterminated `/regex/` address — it needs a closing `/` (a literal one: `\\/`)",
            "lezáratlan `/regex/` cím — záró `/` kell (szó szerinti: `\\/`)",
        ));
    };
    if pattern.is_empty() {
        return Err(err(line, "empty `//` address", "üres `//` cím"));
    }
    if let Err(e) = regex::Regex::new(&pattern) {
        let why = e.to_string();
        let why = why.lines().last().unwrap_or("").trim().to_owned();
        return Err(err(
            line,
            &format!("bad regex `{pattern}`: {why}"),
            &format!("hibás regex: `{pattern}`: {why}"),
        ));
    }
    let mut tail = &body[close + 1..];
    let mut offset = 0;
    if let Some(digits) = tail.strip_prefix('+') {
        let len = digits.bytes().take_while(u8::is_ascii_digit).count();
        offset = number(&digits[..len], line)?;
        tail = &digits[len..];
    }
    let scope = (!scope.is_empty()).then(|| scope.to_owned());
    Ok(Some((
        Addr::Regex {
            scope,
            pattern,
            offset,
        },
        tail.trim_start(),
    )))
}

/// `name>` / `name<` (az `@@` utáni cím szóköz nélkül, tartalommal): beszúrás az egész elem után / elé.
fn whole_item(addr_text: &str, op_text: &str, line: usize) -> Option<Edit> {
    let after = match addr_text.chars().last()? {
        '>' => true,
        '<' => false,
        _ => return None,
    };
    let name = &addr_text[..addr_text.len() - 1];
    if name.starts_with(|c: char| c.is_ascii_digit()) || !symbol_ok(name) {
        return None;
    }
    let content = if op_text.is_empty() {
        Vec::new()
    } else {
        vec![op_text.to_owned()]
    };
    Some(Edit {
        addr: Addr::Item(name.to_owned()),
        action: if after {
            Action::After(content)
        } else {
            Action::Before(content)
        },
        input_line: line,
        pin: None,
    })
}

/// Az `in <szimbólum>` a sor-cím és a művelet között (művelet nem kezdődhet `i`-vel, így nem ütközik semmivel).
fn take_pin<'a>(
    addr: &Addr,
    op_text: &'a str,
    line: usize,
) -> Result<(Option<String>, &'a str), ParseError> {
    let Some(rest) = op_text
        .strip_prefix("in")
        .filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))
    else {
        return Ok((None, op_text));
    };
    if !matches!(addr, Addr::Lines(..) | Addr::Regex { .. }) {
        return Err(err(
            line,
            "`in` pins a line or regex address; this address already names its symbol",
            "az `in` sor- vagy regex-címet rögzít; ez a cím már megnevezi a szimbólumot",
        ));
    }
    let rest = rest.trim_start();
    let (name, tail) = match rest.find(char::is_whitespace) {
        Some(at) => (&rest[..at], rest[at..].trim_start()),
        None => (rest, ""),
    };
    if !symbol_ok(name) {
        return Err(err(
            line,
            "`in` needs a symbol: `@@ 42 in Class::method = …`",
            "az `in` után szimbólum kell: `@@ 42 in Osztály::metódus = …`",
        ));
    }
    Ok((Some(name.to_owned()), tail))
}

/// Egy parancssor (`@@` után): `<cím> <művelet> [tartalom]`.
fn parse_command(rest: &str, line: usize) -> Result<Edit, ParseError> {
    if bare_subst(rest) {
        return Err(err(
            line,
            "s/// needs a line, range or method before it: `@@ 42 s/a/b/` or `@@ 1-$ s/a/b/g`",
            "az s/// elé sor, tartomány vagy metódus kell: `@@ 42 s/a/b/` vagy `@@ 1-$ s/a/b/g`",
        ));
    }
    if let Some((addr, op_text)) = regex_addr(rest, line)? {
        let (pin, op_text) = take_pin(&addr, op_text, line)?;
        let action = parse_action(op_text, line)?;
        return Ok(Edit {
            addr,
            action,
            input_line: line,
            pin,
        });
    }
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
    if let Some(edit) = whole_item(addr_text, op_text, line) {
        return Ok(edit);
    }
    let addr = parse_addr(addr_text, line)?;
    let (pin, op_text) = take_pin(&addr, op_text, line)?;
    let action = parse_action(op_text, line)?;
    // a címhez nem illő művelet
    match (&addr, &action) {
        (
            Addr::Start | Addr::End | Addr::ClassEnd(_) | Addr::TopEnd,
            Action::After(_) | Action::Before(_),
        ) => {}
        (Addr::Start | Addr::End | Addr::ClassEnd(_) | Addr::TopEnd, _) => {
            return Err(err(
                line,
                "`0`, `$`, `Class$` and `mod$` only take `>` or `<` (insert)",
                "a `0`, a `$`, az `Osztály$` és a `mod$` csak `>` vagy `<` (beszúrás) lehet",
            ));
        }
        _ => {}
    }
    Ok(Edit {
        addr,
        action,
        input_line: line,
        pin,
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
        Some((a, "$")) => (number(a, line)?, usize::MAX),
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
    // a closure-cím (`{closure@14}`, `Osztály::m.{closure@14:2}`) egy névtag: a jelölő egy betű az ellenőrzéshez
    let mut plain = name.to_owned();
    while let Some(at) = plain.find(crate::model::CLOSURE_MARK) {
        let Some(len) = plain[at..].find('}') else {
            break;
        };
        plain.replace_range(at..=at + len, "c");
    }
    !plain.is_empty()
        && !plain.starts_with('-')
        && plain
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '\\' | '.' | '$' | '-'))
}

fn parse_addr(text: &str, line: usize) -> Result<Addr, ParseError> {
    if text == "*" || text == "all" {
        return Ok(Addr::Lines(1, usize::MAX));
    }
    if text == "0" {
        return Ok(Addr::Start);
    }
    if text == "$" {
        return Ok(Addr::End);
    }
    if text == "mod$" {
        return Ok(Addr::TopEnd);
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
        && !rel.ends_with('}')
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

/// Cím nélküli, művelet-alakú sor: `s/régi/új/`, `s|régi|új|`, `= x`, `> x`, `< x`, `-` (behúzás nélkül).
fn looks_like_operation(line: &str) -> bool {
    if line == "-" || ["= ", "> ", "< "].iter().any(|p| line.starts_with(p)) {
        return true;
    }
    let mut chars = line.chars();
    if chars.next() != Some('s') {
        return false;
    }
    match chars.next() {
        Some(d @ ('/' | '|')) => line[2..].matches(d).count() >= 2,
        _ => false,
    }
}
