//! A keresett kifejezések és az azonosítók szavakra bontása: kisbetűsítés, camelCase / PascalCase / snake_case /
//! kebab-case / pont mentén bontás, egyes / többes szám tűrés (`refund` ~ `refunds`, `status` ~ `statuses`,
//! `category` ~ `categories`). Két különleges alak: a szóközt tartalmazó argumentum egyetlen kifejezés (`Phrase`:
//! felirat / fordítási szöveg, egészében a string-literálokra illesztve), a `route::név` pedig egy útvonal neve
//! (`Route`: a `route('név')` / `to_route` / `redirect()->route` hívások stringjei és a `->name('név')` definíció).

/// A kifejezés fajtája: név / fogalom, több szavas kifejezés, vagy útvonalnév.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TermKind {
    /// Név vagy fogalom (függvény, osztály, fájl, oszlop): pontos, név-részlet, string és hívás egyezés.
    Name,
    /// Szóközt tartalmazó kifejezés (`"Szervező további eseményei"`): csak string-literál, egészében, kis- /
    /// nagybetűtől és a szóközök számától függetlenül; nem bontva, név-részletként nem illeszt.
    Phrase,
    /// `route::név`: a név kisbetűvel (`events.show`).
    Route(String),
    /// Fájlnév-minta (`*Samples.js`, `src/**/*.vue`, `Orders?.php`): a projekt-fájlok útjára illesztve, kisbetűvel.
    Glob,
}

/// Egy keresett kifejezés, ahogy az agent átadta, és az illesztéshez előkészített alakjai.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Term {
    /// Az átadott alak (a kimenetben így jelenik meg).
    pub raw: String,
    /// Kisbetűs alak (pontos egyezéshez); a több szavas kifejezésnél egy szóközzel.
    pub lower: String,
    /// A kifejezés szavai kisbetűvel (név-részlet egyezéshez; a `Phrase` és a `Route` kifejezésnél üres).
    pub words: Vec<String>,
    /// `Típus::metódus` / `Típus.metódus` / `Típus->metódus` alak: (a típus rövid neve, a név), kisbetűvel.
    pub member: Option<(String, String)>,
    /// A kifejezés fajtája.
    pub kind: TermKind,
    /// Az agent idézőjelek közé tette (`"felirat"`): egy `Phrase` ilyenkor sosem bontódik szavakra.
    pub quoted: bool,
    /// `Név.kiterjesztés` alakú kifejezésnél a teljes (kisbetűs) fájlnév: pontos egyezés rangsorol elöl; a `lower` és a
    /// `words` ilyenkor a törzs (az is közönséges kifejezésként keres).
    pub file: Option<String>,
}

/// Az útvonalnév-kifejezés előtagja.
const ROUTE_PREFIX: &str = "route::";

/// Ige és URI alak-e (`get:/orders/{order}`, kisbetűs bemenettel): betűs ige, `:`, `/`-rel kezdődő URI.
pub(crate) fn is_verb_uri(route: &str) -> bool {
    route.split_once(':').is_some_and(|(verb, uri)| {
        !verb.is_empty() && verb.chars().all(|c| c.is_ascii_alphabetic()) && uri.starts_with('/')
    })
}

impl Term {
    /// Egy kifejezés előkészítése; a körülötte álló idézőjelek / backtickek lekerülnek. Üres kifejezés: `None`.
    /// Szóközzel: `Phrase`; `route::név`: `Route`; különben `Name`.
    pub(crate) fn new(raw: &str) -> Option<Self> {
        let quoted = raw.trim().len() > 1 && raw.trim().starts_with(['"', '`']);
        let raw = raw.trim().trim_matches(['"', '\'', '`']).trim();
        if raw.is_empty() {
            return None;
        }
        if raw.contains(char::is_whitespace) {
            let raw = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            return Some(Self {
                lower: raw.to_lowercase(),
                raw,
                words: Vec::new(),
                member: None,
                kind: TermKind::Phrase,
                file: None,
                quoted,
            });
        }
        let lower = raw.to_lowercase();
        // `route:GET:/orders/{order}` (ige és URI, a `trace` alakja): szintén útvonal-kifejezés, a route-táblából
        let route = lower
            .strip_prefix(ROUTE_PREFIX)
            .or_else(|| lower.strip_prefix("route:").filter(|r| is_verb_uri(r)));
        if let Some(route) = route.filter(|r| !r.is_empty()) {
            let route = route.to_owned();
            return Some(Self {
                raw: raw.to_owned(),
                lower,
                words: Vec::new(),
                member: None,
                kind: TermKind::Route(route),
                file: None,
                quoted: false,
            });
        }
        if raw.contains(['*', '?']) {
            return Some(Self {
                raw: raw.to_owned(),
                lower: lower.replace('\\', "/"),
                words: Vec::new(),
                member: None,
                kind: TermKind::Glob,
                file: None,
                quoted: false,
            });
        }
        // `Samples.js`: a pontos fájlnév + a törzs közönséges kifejezésként (tartalék)
        let ext = known_ext_len(&lower);
        let file = ext.map(|_| lower.replace('\\', "/"));
        let (raw_stem, lower) = match ext {
            Some(n) => (&raw[..raw.len() - n], lower[..lower.len() - n].to_owned()),
            None => (raw, lower),
        };
        let member = match split_member(&lower) {
            (Some(owner), name) if !name.is_empty() => {
                let owner = short_name(owner);
                (!owner.is_empty()).then(|| (owner.to_owned(), name.to_owned()))
            }
            _ => None,
        };
        Some(Self {
            raw: raw.to_owned(),
            words: words(raw_stem),
            lower,
            member,
            kind: TermKind::Name,
            file,
            quoted: false,
        })
    }

    /// Ismert forrás- / dokumentum-kiterjesztések (a `Név.kiterjesztés` kifejezés fájlnévnek számít); a hosszabb elöl.
    const SOURCE_EXTS: &[&str] = &[
        "blade.php",
        "php",
        "js",
        "jsx",
        "ts",
        "tsx",
        "vue",
        "py",
        "rs",
        "go",
        "swift",
        "kt",
        "md",
    ];

    /// A kisbetűs kifejezés végén álló ismert `.kiterjesztés` hossza (a ponttal), ha van előtte nem üres törzs.
    fn known_ext_len(lower: &str) -> Option<usize> {
        SOURCE_EXTS.iter().find_map(|ext| {
            let n = ext.len() + 1;
            let stem = lower.len().checked_sub(n).filter(|&at| at > 0)?;
            (lower.ends_with(ext)
                && lower.as_bytes()[stem] == b'.'
                && !lower[..stem].ends_with(['/', '\\']))
            .then_some(n)
        })
    }

    /// Illeszkedik-e a `/`-jeles, kisbetűs út a fájlnév-mintára: `*` = bármi `/` nélkül, `**` = bármi `/`-lel, `?` = egy
    /// karakter. `/` nélküli minta a fájl nevére (az út utolsó tagjára), `/`-es a gyökérhez relatív teljes útra illik.
    pub(crate) fn glob_matches(glob: &str, path: &str) -> bool {
        let text = if glob.contains('/') {
            path
        } else {
            path.rsplit('/').next().unwrap_or(path)
        };
        let (g, t): (Vec<char>, Vec<char>) = (glob.chars().collect(), text.chars().collect());
        glob_from(&g, &t)
    }

    fn glob_from(glob: &[char], text: &[char]) -> bool {
        match glob.split_first() {
            None => text.is_empty(),
            Some((&'*', rest)) if rest.first() == Some(&'*') => {
                let rest = &rest[rest.iter().take_while(|c| **c == '*').count()..];
                // `**/`: nulla mappa is lehet
                if rest.first() == Some(&'/') && glob_from(&rest[1..], text) {
                    return true;
                }
                (0..=text.len()).any(|k| glob_from(rest, &text[k..]))
            }
            Some((&'*', rest)) => {
                let reach = text.iter().position(|c| *c == '/').unwrap_or(text.len());
                (0..=reach).any(|k| glob_from(rest, &text[k..]))
            }
            Some((&'?', rest)) => {
                text.first().is_some_and(|c| *c != '/') && glob_from(rest, &text[1..])
            }
            Some((c, rest)) => text.first() == Some(c) && glob_from(rest, &text[1..]),
        }
    }
    /// A parancssori / MCP-bemenet kifejezései, kis-/nagybetűtől függetlenül egyszer. A szóközt tartalmazó elem
    /// egyetlen kifejezés (`Phrase`); a szóköz nélküli vessző mentén bontva (egy agent néha egy stringben küld
    /// többet: `refund,payment_status`).
    pub(crate) fn parse_all<S: AsRef<str>>(inputs: &[S]) -> Vec<Self> {
        let mut out: Vec<Self> = Vec::new();
        for input in inputs {
            let input = input.as_ref().trim();
            let parts: Vec<String> = if input.contains(char::is_whitespace) {
                inner_quote_parts(input)
            } else {
                input.split(',').map(str::to_owned).collect()
            };
            for part in parts {
                let Some(term) = Self::new(&part) else {
                    continue;
                };
                if !out.iter().any(|t| t.lower == term.lower) {
                    out.push(term);
                }
            }
        }
        out
    }

    /// A kifejezés szavaira bontva (a mondatként átadott kifejezés tartaléka, ha egészében nem illeszkedett): a
    /// zajszavak (<= 2 betű, töltelékszó) nélkül; ha csak zaj maradna, az összes szó.
    /// A második elem az elhagyott zajszavak (a fejléc `ignored:` részéhez).
    pub(crate) fn split_into_words(&self) -> (Vec<Self>, Vec<String>) {
        let all: Vec<&str> = self.raw.split_whitespace().collect();
        let noise = |w: &str| w.chars().count() <= 2 || is_stopword(w);
        if all.iter().all(|w| noise(w)) {
            return (all.into_iter().filter_map(Self::new).collect(), Vec::new());
        }
        let (dropped, keep): (Vec<&str>, Vec<&str>) = all.into_iter().partition(|w| noise(w));
        (
            keep.into_iter().filter_map(Self::new).collect(),
            dropped.into_iter().map(str::to_owned).collect(),
        )
    }

    /// Név / fogalom kifejezés-e (a `Phrase` és a `Route` csak a saját egyezéseit adja).
    pub(crate) fn is_plain(&self) -> bool {
        self.kind == TermKind::Name
    }

    /// Pontosan ez a név-e (névtérrel adott névnél a rövid név is számít). A `lower` a név már kisbetűsítve: a
    /// hívó egyszer kisbetűsít, nem kifejezésenként.
    pub(crate) fn is_name(&self, lower: &str) -> bool {
        lower == self.lower || short_name(lower) == self.lower
    }

    /// `Típus::név` alakú kifejezésnél: a típus és a név is egyezik-e (kisbetűs bemenettel).
    pub(crate) fn is_member(&self, owner: Option<&str>, name: &str) -> bool {
        match (&self.member, owner) {
            (Some((want_owner, want_name)), Some(owner)) => {
                want_name == name && short_name(owner) == want_owner
            }
            _ => false,
        }
    }

    /// Név-részlet egyezés: a kifejezés minden szava megvan az azonosító szavai között (egyes / többes szám tűréssel).
    /// Túl rövid (3 betűnél rövidebb) kifejezés nem illeszt név-részletre.
    pub(crate) fn matches_words(&self, ident_words: &[String]) -> bool {
        self.lower.chars().count() >= 3
            && !self.words.is_empty()
            && self
                .words
                .iter()
                .all(|w| ident_words.iter().any(|x| same_word(x, w)))
    }
}

/// Gyakori angol töltelékszavak: a mondatként átadott feladatban csak zajt adnak a rangsorba.
const STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "from", "with", "by", "at", "is",
    "are", "be", "where", "what", "how", "which", "that", "this", "it", "its", "as", "into",
    "their", "them", "then", "when", "all", "any", "some", // Hungarian
    "az", "egy", "és", "hogy", "hol", "mit", "mik", "ki", "kit", "meg", "van", "vannak", "nincs",
    "nem", "de", "ha", "kell", "lesz", "volt", "ahol", "amely", "amelyik", "ami", "amit", "melyik",
    "milyen", "hogyan", "miért", "mikor", "itt", "ott", "ez", "ezt", "azt", "el", "fel", "le",
    "át", "csak", "már", "még", "minden", "mind", "vagy", "ill", "pedig", "majd", "után", "előtt",
    "alatt", "között", "szerint", "nálunk", "nekünk", "mi", "mink",
];

/// Töltelékszó-e (kis-/nagybetűtől függetlenül).
pub(crate) fn is_stopword(word: &str) -> bool {
    let lower = word.to_lowercase();
    STOPWORDS.contains(&lower.as_str())
}

/// A töltelékszó-`Name` kifejezések elhagyása: (a megmaradók, az elhagyott szavak). Ha minden kifejezés töltelék
/// volna, semmi sem marad el: egy önmagában kért szót megkeresünk.
pub(crate) fn drop_stopwords(terms: Vec<Term>) -> (Vec<Term>, Vec<String>) {
    let noise = |t: &Term| t.is_plain() && t.member.is_none() && is_stopword(&t.raw);
    if terms.iter().all(noise) {
        return (terms, Vec::new());
    }
    let (dropped, kept): (Vec<Term>, Vec<Term>) = terms.into_iter().partition(noise);
    (kept, dropped.into_iter().map(|t| t.raw).collect())
}

/// Egy szóközös bemenet kifejezés-darabjai: a belső `"..."` szakaszok idézett kifejezések maradnak, a többi
/// szavakra bomlik; az egészében idézett (vagy idézőjel nélküli) elem egyetlen darab.
fn inner_quote_parts(input: &str) -> Vec<String> {
    let inner = input.trim_matches('"');
    if !inner.contains('"') {
        return vec![input.to_owned()];
    }
    let mut parts = Vec::new();
    for (i, seg) in input.split('"').enumerate() {
        if i % 2 == 1 {
            if !seg.trim().is_empty() {
                parts.push(format!("\"{}\"", seg.trim()));
            }
        } else {
            parts.extend(seg.split_whitespace().map(str::to_owned));
        }
    }
    parts
}

/// Egy azonosító (vagy kifejezés) szavai kisbetűvel. Határ: minden nem betű / számjegy karakter (`_`, `-`, `.`,
/// `\`, `/`, `:`, `$`, szóköz), kisbetű / számjegy → nagybetű (`processRefund`), és a nagybetűs rövidítés vége
/// (`HTTPServer` → `http`, `server`).
pub(crate) fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in text.split(|c: char| !c.is_alphanumeric()) {
        let chars: Vec<char> = part.chars().collect();
        let mut current = String::new();
        for (i, &c) in chars.iter().enumerate() {
            let prev = i.checked_sub(1).map(|j| chars[j]);
            let next = chars.get(i + 1).copied();
            let boundary = c.is_uppercase()
                && prev.is_some_and(|p| {
                    p.is_lowercase()
                        || p.is_numeric()
                        || (p.is_uppercase() && next.is_some_and(char::is_lowercase))
                });
            if boundary && !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            current.extend(c.to_lowercase());
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

/// A `text` kisbetűsítve a `buf`-ba (az előző tartalma helyére): pontosan a `to_lowercase` eredménye, de a puffer
/// újrahasznosításával — ASCII szövegnél (ahol a kettő bájtra azonos) foglalás nélkül.
pub(crate) fn lower_into(buf: &mut String, text: &str) {
    buf.clear();
    if text.is_ascii() {
        buf.push_str(text);
        buf.make_ascii_lowercase();
    } else {
        buf.push_str(&text.to_lowercase());
    }
}

/// Két kisbetűs szó azonos-e, egyes / többes szám tűréssel (`+s`, `+es`, `y` → `ies`).
pub(crate) fn same_word(a: &str, b: &str) -> bool {
    a == b || plural_of(a, b) || plural_of(b, a)
}

/// `plural` a `singular` többes száma-e. Egybetűs szóra nem (az `a` ~ `as` zaj volna).
fn plural_of(plural: &str, singular: &str) -> bool {
    if singular.chars().count() < 2 {
        return false;
    }
    match plural.strip_prefix(singular) {
        Some("s" | "es") => true,
        _ => singular
            .strip_suffix('y')
            .is_some_and(|stem| plural.strip_prefix(stem) == Some("ies")),
    }
}

/// Egy tag-hivatkozás szétválasztása a legutolsó `::`, `->` vagy `.` mentén: (tulajdonos, név). Elválasztó nélkül
/// a tulajdonos `None`. A `?::név` (ismeretlen fogadó) tulajdonosa `?`.
pub(crate) fn split_member(text: &str) -> (Option<&str>, &str) {
    let at = ["::", "->", "."]
        .iter()
        .filter_map(|sep| text.rfind(sep).map(|at| (at, sep.len())))
        .max_by_key(|(at, _)| *at);
    match at {
        Some((at, len)) => (Some(&text[..at]), &text[at + len..]),
        None => (None, text),
    }
}

/// Egy típus- vagy fogadó-kifejezés rövid neve: a névtér (`\`), a lánc (`$this->repo` → `repo`) és a `$` nélkül.
pub(crate) fn short_name(text: &str) -> &str {
    let text = text.rsplit('\\').next().unwrap_or(text);
    let (_, last) = split_member(text);
    last.trim_start_matches('$')
}
