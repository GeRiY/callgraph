//! A Laravel-féle `config/<név>.php` olvasója: a fájl `return [ … ];` literál-tömbje → kulcs-út → érték, `fájl:sor`-ral.
//!
//! Csak literál tömböt ért (`[ … ]` / `array( … )`, string- / szám- / `X::class`-kulcs, lista-elem): az érték
//! osztály-hivatkozás (`X::class`, `'App\X'`), `'Osztály@metódus'` (vagy `'Osztály::metódus'`) string, más string,
//! beágyazott tömb, vagy „egyéb” (`env(...)`, kifejezés: nem értelmezi). Az `X::class` rövid nevét a fájl `use`
//! sorai oldják fel.
//!
//! Két fogyasztója van: a `--uses <config.kulcs>` (`super::keys`) és az osztály-mód `cfg` sorai (`super::class`);
//! a dinamikus hívás-élek (`config('a.b.' . $x)` → a kulcs alatti `'Osztály@metódus'` / `X::class` értékek) ugyanezt
//! az API-t használhatják: `split_key` → `ConfigFile::load` → `under` → `Entry::target`.

use std::path::Path;

/// Egy konfig-érték.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    /// `X::class` vagy osztálynév-string: a teljes név, vezető `\` nélkül.
    Class(String),
    /// `'Osztály@metódus'` / `'Osztály::metódus'`.
    Action { class: String, method: String },
    /// Más string-literál.
    Text(String),
    /// Beágyazott tömb (az elemei külön bejegyzések, hosszabb kulcs-úttal).
    Array,
    /// Nem literál (`env(...)`, szám, kifejezés).
    Other,
}

/// Egy kulcs a fájlban.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// A kulcs-út a fájlnév alatt (`drivers`, `card`); a lista-elem kulcsa a sorszáma.
    pub path: Vec<String>,
    /// A kulcs (lista-elemnél az érték) sora, 1-től.
    pub line: u32,
    pub value: Value,
}

impl Entry {
    /// Az érték célja: (osztály teljes neve, metódus ha a string megnevezi); nem osztály-értéknél `None`.
    pub(crate) fn target(&self) -> Option<(&str, Option<&str>)> {
        match &self.value {
            Value::Class(class) => Some((class, None)),
            Value::Action { class, method } => Some((class, Some(method))),
            _ => None,
        }
    }

    /// A teljes pontozott kulcs (`payment.drivers.card`).
    pub(crate) fn key(&self, name: &str) -> String {
        let mut key = name.to_owned();
        for part in &self.path {
            key.push('.');
            key.push_str(part);
        }
        key
    }
}

/// Egy beolvasott `config/<név>.php`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfigFile {
    /// A fájl neve kiterjesztés nélkül: a kulcs első szegmense.
    pub name: String,
    /// A projekthez viszonyított, `/`-es út (`config/payment.php`).
    pub file: String,
    /// A kulcsok a forrás sorrendjében (a tömb a saját elemei előtt áll).
    pub entries: Vec<Entry>,
}

impl ConfigFile {
    /// A forrásszövegből.
    pub(crate) fn parse(name: &str, file: &str, source: &str) -> Self {
        let tokens = tokenize(source);
        let mut parser = Parser {
            tokens: &tokens,
            imports: imports(&tokens),
            entries: Vec::new(),
        };
        if let Some((open, close)) = parser.returned_array() {
            parser.array(open + 1, close, &mut Vec::new());
        }
        Self {
            name: name.to_owned(),
            file: file.to_owned(),
            entries: parser.entries,
        }
    }

    /// A `root/config/<name>.php`; `None`, ha nincs ilyen fájl (vagy a név nem fájlnév-alakú).
    pub(crate) fn load(root: &Path, name: &str) -> Option<Self> {
        if !segment(name) {
            return None;
        }
        let bytes = std::fs::read(root.join("config").join(format!("{name}.php"))).ok()?;
        Some(Self::parse(
            name,
            &format!("config/{name}.php"),
            &String::from_utf8_lossy(&bytes),
        ))
    }

    /// A `path` kulcs és minden alatta lévő kulcs (üres út: a fájl összes kulcsa).
    pub(crate) fn under<'a>(&'a self, path: &'a [String]) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries
            .iter()
            .filter(move |entry| entry.path.starts_with(path))
    }
}

/// A projekt összes `config/*.php` fájlja, név szerint rendezve.
pub(crate) fn load_all(root: &Path) -> Vec<ConfigFile> {
    let Ok(dir) = std::fs::read_dir(root.join("config")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".php").map(str::to_owned)
        })
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|name| ConfigFile::load(root, name))
        .collect()
}

/// `payment.drivers.card` → (`payment`, [`drivers`, `card`]); `None`, ha nem pontozott kulcs-alak (legalább két,
/// betű / szám / `_` / `-` szegmens; az első kisbetűvel kezdődik).
pub(crate) fn split_key(key: &str) -> Option<(&str, Vec<String>)> {
    let mut parts = key.trim().split('.');
    let name = parts.next()?;
    let rest: Vec<String> = parts.map(str::to_owned).collect();
    let fits = segment(name)
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && !rest.is_empty()
        && rest.iter().all(|part| segment(part));
    fits.then_some((name, rest))
}

fn segment(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn identifier(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !text.starts_with(|c: char| c.is_ascii_digit())
}

/// Osztálynév-alak: `\`-sel tagolt azonosítók, az utolsó nagybetűvel kezdődik.
fn class_like(text: &str) -> bool {
    let text = text.trim_start_matches('\\');
    !text.is_empty()
        && text.split('\\').all(identifier)
        && text
            .rsplit('\\')
            .next()
            .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_uppercase()))
}

/// Egy string-literál értéke: `Osztály@metódus`, osztálynév (névtérrel), vagy sima szöveg.
fn classify(text: &str) -> Value {
    let action = text
        .split_once('@')
        .or_else(|| text.split_once("::"))
        .filter(|(class, method)| class_like(class) && identifier(method));
    if let Some((class, method)) = action {
        return Value::Action {
            class: class.trim_start_matches('\\').to_owned(),
            method: method.to_owned(),
        };
    }
    if text.contains('\\') && class_like(text) {
        return Value::Class(text.trim_start_matches('\\').to_owned());
    }
    Value::Text(text.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Str(String),
    /// Név (`\`-sel is): kulcsszó, osztály, függvény.
    Name(String),
    Num(String),
    Arrow,
    Scope,
    /// Egy írásjel (`[`, `]`, `(`, `)`, `{`, `}`, `,`, `;`).
    Punct(u8),
    /// Bármi más (változó, operátor).
    Other,
}

/// A forrás tokenjei a sorukkal; a kommentek és a szóközök kimaradnak.
fn tokenize(source: &str) -> Vec<(Tok, u32)> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let (mut at, mut line) = (0usize, 1u32);
    while at < bytes.len() {
        let byte = bytes[at];
        let next = bytes.get(at + 1).copied();
        match byte {
            b'\n' => {
                line += 1;
                at += 1;
            }
            b' ' | b'\t' | b'\r' => at += 1,
            b'/' if next == Some(b'/') => at = line_end(bytes, at),
            b'#' if next != Some(b'[') => at = line_end(bytes, at),
            b'/' if next == Some(b'*') => {
                let end = find(bytes, at + 2, b"*/").map_or(bytes.len(), |end| end + 2);
                line += newlines(&bytes[at..end]);
                at = end;
            }
            b'\'' | b'"' => {
                let (text, end) = string(bytes, at);
                out.push((Tok::Str(text), line));
                line += newlines(&bytes[at..end]);
                at = end;
            }
            b'=' if next == Some(b'>') => {
                out.push((Tok::Arrow, line));
                at += 2;
            }
            b':' if next == Some(b':') => {
                out.push((Tok::Scope, line));
                at += 2;
            }
            b'[' | b']' | b'(' | b')' | b'{' | b'}' | b',' | b';' => {
                out.push((Tok::Punct(byte), line));
                at += 1;
            }
            _ if byte.is_ascii_digit() => {
                let end = run(bytes, at, |b| b.is_ascii_alphanumeric() || b == b'.');
                out.push((Tok::Num(text(bytes, at, end)), line));
                at = end;
            }
            _ if byte.is_ascii_alphabetic() || byte == b'_' || byte == b'\\' => {
                let end = run(bytes, at, |b| {
                    b.is_ascii_alphanumeric() || b == b'_' || b == b'\\'
                });
                out.push((Tok::Name(text(bytes, at, end)), line));
                at = end;
            }
            b'$' => {
                let end = run(bytes, at + 1, |b| b.is_ascii_alphanumeric() || b == b'_');
                out.push((Tok::Other, line));
                at = end.max(at + 1);
            }
            _ => {
                out.push((Tok::Other, line));
                at += 1;
            }
        }
    }
    out
}

fn text(bytes: &[u8], from: usize, to: usize) -> String {
    String::from_utf8_lossy(&bytes[from..to]).into_owned()
}

fn run(bytes: &[u8], from: usize, keep: impl Fn(u8) -> bool) -> usize {
    let mut end = from;
    while end < bytes.len() && keep(bytes[end]) {
        end += 1;
    }
    end
}

fn line_end(bytes: &[u8], from: usize) -> usize {
    run(bytes, from, |b| b != b'\n')
}

fn newlines(bytes: &[u8]) -> u32 {
    bytes.iter().filter(|b| **b == b'\n').count() as u32
}

fn find(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

/// A `from`-nál kezdődő string-literál értéke és a záró idézőjel utáni hely. A `\\` és az idézőjel escape-je
/// feloldva, a többi escape változatlan.
fn string(bytes: &[u8], from: usize) -> (String, usize) {
    let quote = bytes[from];
    let mut value = Vec::new();
    let mut at = from + 1;
    while at < bytes.len() && bytes[at] != quote {
        if bytes[at] == b'\\' && matches!(bytes.get(at + 1), Some(b) if *b == b'\\' || *b == quote)
        {
            at += 1;
        }
        value.push(bytes[at]);
        at += 1;
    }
    (
        String::from_utf8_lossy(&value).into_owned(),
        (at + 1).min(bytes.len()),
    )
}

/// A fájl `use A\B\C;` / `use A\B\C as D;` sorai: (alias, teljes név).
fn imports(tokens: &[(Tok, u32)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (at, (tok, _)) in tokens.iter().enumerate() {
        if *tok != Tok::Name("use".to_owned()) {
            continue;
        }
        let Some((Tok::Name(full), _)) = tokens.get(at + 1) else {
            continue;
        };
        let full = full.trim_start_matches('\\');
        let alias = match (tokens.get(at + 2), tokens.get(at + 3)) {
            (Some((Tok::Name(word), _)), Some((Tok::Name(alias), _))) if word == "as" => {
                alias.clone()
            }
            _ => full.rsplit('\\').next().unwrap_or(full).to_owned(),
        };
        out.push((alias, full.to_owned()));
    }
    out
}

struct Parser<'a> {
    tokens: &'a [(Tok, u32)],
    imports: Vec<(String, String)>,
    entries: Vec<Entry>,
}

impl Parser<'_> {
    fn tok(&self, at: usize) -> Option<&Tok> {
        self.tokens.get(at).map(|(tok, _)| tok)
    }

    fn punct(&self, at: usize, byte: u8) -> bool {
        self.tok(at) == Some(&Tok::Punct(byte))
    }

    /// A `at`-nál nyíló zárójel párja.
    fn closing(&self, at: usize) -> Option<usize> {
        let mut depth = 0usize;
        for (offset, (tok, _)) in self.tokens.iter().enumerate().skip(at) {
            match tok {
                Tok::Punct(b'[' | b'(' | b'{') => depth += 1,
                Tok::Punct(b']' | b')' | b'}') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(offset);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Ha a `at`-nál tömb-literál kezdődik (`[` vagy `array(`): a nyitó és a záró zárójel helye.
    fn array_at(&self, at: usize) -> Option<(usize, usize)> {
        let open = match self.tok(at)? {
            Tok::Punct(b'[') => at,
            Tok::Name(word) if word.eq_ignore_ascii_case("array") && self.punct(at + 1, b'(') => {
                at + 1
            }
            _ => return None,
        };
        Some((open, self.closing(open)?))
    }

    /// Az első `return [` / `return array(` tömbje.
    fn returned_array(&self) -> Option<(usize, usize)> {
        (0..self.tokens.len()).find_map(|at| match self.tok(at) {
            Some(Tok::Name(word)) if word == "return" => self.array_at(at + 1),
            _ => None,
        })
    }

    /// `X::class` rövid neve → teljes név (a fájl `use` sorai szerint).
    fn class_name(&self, name: &str) -> String {
        if let Some(full) = name.strip_prefix('\\') {
            return full.to_owned();
        }
        let (head, tail) = name.split_once('\\').unwrap_or((name, ""));
        match self.imports.iter().find(|(alias, _)| alias == head) {
            Some((_, full)) if tail.is_empty() => full.clone(),
            Some((_, full)) => format!("{full}\\{tail}"),
            None => name.to_owned(),
        }
    }

    /// `Név::class` a `[from, to)` tartomány egésze-e: a teljes osztálynév.
    fn class_const(&self, from: usize, to: usize) -> Option<String> {
        match (self.tok(from)?, self.tok(from + 1)?, self.tok(from + 2)?) {
            (Tok::Name(name), Tok::Scope, Tok::Name(word))
                if to == from + 3 && word.eq_ignore_ascii_case("class") =>
            {
                Some(self.class_name(name))
            }
            _ => None,
        }
    }

    /// A `[from, to)` tartomány tömb-elemei a `prefix` kulcs-út alatt.
    fn array(&mut self, from: usize, to: usize, prefix: &mut Vec<String>) {
        let mut index = 0usize;
        let mut start = from;
        while start < to {
            // az elem vége: a következő legfelső szintű vessző
            let (mut end, mut depth, mut arrow) = (start, 0usize, None);
            while end < to {
                match self.tok(end) {
                    Some(Tok::Punct(b'[' | b'(' | b'{')) => depth += 1,
                    Some(Tok::Punct(b']' | b')' | b'}')) => depth = depth.saturating_sub(1),
                    Some(Tok::Punct(b',')) if depth == 0 => break,
                    Some(Tok::Arrow) if depth == 0 && arrow.is_none() => arrow = Some(end),
                    _ => {}
                }
                end += 1;
            }
            if end > start {
                self.element(start, arrow, end, &mut index, prefix);
            }
            start = end + 1;
        }
    }

    fn element(
        &mut self,
        start: usize,
        arrow: Option<usize>,
        end: usize,
        index: &mut usize,
        prefix: &mut Vec<String>,
    ) {
        let (key, value_from) = match arrow {
            Some(arrow) => {
                let key = match self.tok(start) {
                    Some(Tok::Str(text)) if arrow == start + 1 => Some(text.clone()),
                    Some(Tok::Num(text)) if arrow == start + 1 => Some(text.clone()),
                    _ => self.class_const(start, arrow),
                };
                // nem literál kulcs (konstans, kifejezés): az elem kimarad
                let Some(key) = key else {
                    return;
                };
                (key, arrow + 1)
            }
            None => {
                *index += 1;
                ((*index - 1).to_string(), start)
            }
        };
        let line = self.tokens[start].1;
        let nested = self
            .array_at(value_from)
            .filter(|(_, close)| close + 1 == end);
        let value = match (nested, self.tok(value_from)) {
            (Some(_), _) => Value::Array,
            (None, Some(Tok::Str(text))) if end == value_from + 1 => classify(text),
            _ => self
                .class_const(value_from, end)
                .map_or(Value::Other, Value::Class),
        };
        prefix.push(key);
        self.entries.push(Entry {
            path: prefix.clone(),
            line,
            value,
        });
        if let Some((open, close)) = nested {
            self.array(open + 1, close, prefix);
        }
        prefix.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKFLOW: &str = "<?php

use App\\Workflow\\ArchiveAction;

return [
    // a kommentben lévő 'kulcs' => nem számít
    'actions' => [
        'cancel' => 'App\\Services\\OrderService@cancel',
        'archive' => ArchiveAction::class,
        'purge' => \\App\\Workflow\\PurgeAction::class, /* 'x' => 1 */
    ],
    'default' => env('WORKFLOW_DEFAULT', 'cancel'),
    'name' => 'main',
    'listeners' => array(
        \\App\\Events\\Paid::class => [
            'App\\\\Listeners\\\\SendReceipt',
            \"Mailer::send\",
        ],
    ),
    'limit' => 10,
];
";

    fn parsed() -> ConfigFile {
        ConfigFile::parse("workflow", "config/workflow.php", WORKFLOW)
    }

    fn entry<'a>(file: &'a ConfigFile, key: &str) -> &'a Entry {
        file.entries
            .iter()
            .find(|entry| entry.key(&file.name) == key)
            .unwrap_or_else(|| panic!("{key} missing: {:?}", file.entries))
    }

    #[test]
    fn literal_arrays_become_key_paths_with_lines() {
        let file = parsed();
        let actions = entry(&file, "workflow.actions");
        assert_eq!((actions.line, &actions.value), (7, &Value::Array));
        let cancel = entry(&file, "workflow.actions.cancel");
        assert_eq!(cancel.line, 8);
        assert_eq!(
            cancel.target(),
            Some(("App\\Services\\OrderService", Some("cancel")))
        );
        // a rövid nevet a `use` oldja fel, a vezető `\` lemarad
        assert_eq!(
            entry(&file, "workflow.actions.archive").target(),
            Some(("App\\Workflow\\ArchiveAction", None))
        );
        let purge = entry(&file, "workflow.actions.purge");
        assert_eq!(
            (purge.line, purge.target()),
            (10, Some(("App\\Workflow\\PurgeAction", None)))
        );
        // a komment kulcsai nem bejegyzések
        assert!(file.entries.iter().all(|entry| entry.path != ["x"]));
        assert!(file.entries.iter().all(|entry| entry.path != ["kulcs"]));
    }

    #[test]
    fn scalars_expressions_and_class_keys() {
        let file = parsed();
        assert_eq!(entry(&file, "workflow.default").value, Value::Other);
        assert_eq!(
            entry(&file, "workflow.name").value,
            Value::Text("main".to_owned())
        );
        assert_eq!(entry(&file, "workflow.limit").value, Value::Other);
        // `array( … )`, osztály-kulcs, lista-elemek sorszámmal; a `\\` escape egy `\`
        let first = entry(&file, "workflow.listeners.App\\Events\\Paid.0");
        assert_eq!(first.target(), Some(("App\\Listeners\\SendReceipt", None)));
        assert_eq!(first.line, 16);
        assert_eq!(
            entry(&file, "workflow.listeners.App\\Events\\Paid.1").target(),
            Some(("Mailer", Some("send")))
        );
    }

    #[test]
    fn under_lists_the_key_and_its_children() {
        let file = parsed();
        let path = vec!["actions".to_owned()];
        let keys: Vec<String> = file.under(&path).map(|e| e.key("workflow")).collect();
        assert_eq!(
            keys,
            [
                "workflow.actions",
                "workflow.actions.cancel",
                "workflow.actions.archive",
                "workflow.actions.purge"
            ]
        );
        assert_eq!(file.under(&["nope".to_owned()]).count(), 0);
    }

    #[test]
    fn keys_split_on_dots_and_need_a_lower_case_file_segment() {
        assert_eq!(
            split_key("payment.drivers.card"),
            Some(("payment", vec!["drivers".to_owned(), "card".to_owned()]))
        );
        assert_eq!(split_key("payment"), None);
        assert_eq!(split_key("Order.status"), None);
        assert_eq!(split_key("a..b"), None);
        assert_eq!(split_key("a.b c"), None);
    }

    #[test]
    fn a_file_without_a_returned_array_has_no_entries() {
        let file = ConfigFile::parse("x", "config/x.php", "<?php\nreturn config('y');\n");
        assert!(file.entries.is_empty());
        // CRLF sorvégek: a sorok száma ugyanaz
        let crlf = ConfigFile::parse(
            "x",
            "config/x.php",
            "<?php\r\nreturn [\r\n 'a' => 'b',\r\n];",
        );
        assert_eq!(crlf.entries[0].line, 3);
    }

    #[test]
    fn e_mail_like_strings_are_plain_text() {
        assert_eq!(
            classify("ops@example.com"),
            Value::Text("ops@example.com".to_owned())
        );
        assert_eq!(classify("hello"), Value::Text("hello".to_owned()));
        assert_eq!(
            classify("OrderService@cancel"),
            Value::Action {
                class: "OrderService".to_owned(),
                method: "cancel".to_owned()
            }
        );
    }
}
