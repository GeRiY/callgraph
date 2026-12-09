//! Forrássor-olvasás és szöveg-vágás a `trace --budget` kimenetéhez.

use std::cell::RefCell;
use std::collections::HashMap;

/// A fájl szövegét adó függvény (a gráfbeli út → tartalom; olvashatatlan: `None`).
pub(crate) type Source<'a> = &'a dyn Fn(&str) -> Option<String>;

/// A fájlok sorai, fájlonként egyszer olvasva.
pub(super) struct Lines<'a> {
    source: Source<'a>,
    cache: RefCell<HashMap<String, Option<Vec<String>>>>,
}

impl<'a> Lines<'a> {
    pub(super) fn new(source: Source<'a>) -> Self {
        Self {
            source,
            cache: RefCell::new(HashMap::new()),
        }
    }

    /// Az `a..=b` (1-alapú) sorok; a fájlon túli rész nem szerepel.
    pub(super) fn range(&self, path: &str, from: u32, to: u32) -> Vec<String> {
        let mut cache = self.cache.borrow_mut();
        let entry = cache.entry(path.to_owned()).or_insert_with(|| {
            (self.source)(path).map(|text| text.lines().map(str::to_owned).collect())
        });
        let Some(lines) = entry else {
            return Vec::new();
        };
        let start = from.max(1) as usize - 1;
        let end = (to as usize).min(lines.len());
        lines
            .get(start..end)
            .map(<[String]>::to_vec)
            .unwrap_or_default()
    }

    /// Egy sor, a szóközöktől megtisztítva (üres: ismeretlen).
    pub(super) fn line(&self, path: &str, at: u32) -> String {
        self.range(path, at, at)
            .first()
            .map(|line| line.trim().to_owned())
            .unwrap_or_default()
    }
}

/// A szöveg legfeljebb `max` karakter; a levágott vég helyén `…`.
pub(super) fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A definíció aláírása a deklarációs sorból: a névtől a `{` / `;` előttig (`addItem(Product $p, int $q): static`);
/// ha a név nem található, a megtisztított sor.
pub(super) fn signature(name: &str, declaration: &str) -> String {
    let head = declaration
        .split(['{', ';'])
        .next()
        .unwrap_or(declaration)
        .trim();
    let from = head
        .match_indices(name)
        .find(|(at, _)| {
            head[at + name.len()..]
                .trim_start()
                .starts_with(['(', '<', ':'])
                && head[..*at]
                    .chars()
                    .next_back()
                    .is_none_or(|before| !before.is_alphanumeric() && before != '_')
        })
        .map(|(at, _)| at);
    match from {
        Some(at) => head[at..].trim().to_owned(),
        None => head.to_owned(),
    }
}

/// A törzs sorai a fájlbeli sorszámukkal (`33 │ $this->settle($order);`): a közös bal oldali behúzás levágva, az
/// üres sorok nélkül (a sorszám ettől még a fájlé). A `first` az első sor 1-alapú száma; a számok jobbra igazítva.
pub(super) fn numbered(lines: &[String], first: u32) -> Vec<String> {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let first = first.max(1) as usize;
    let width = (first + lines.len().saturating_sub(1)).to_string().len();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(at, line)| {
            let code = line.get(indent..).unwrap_or(line.trim_start()).trim_end();
            format!("{:>width$} │ {code}", first + at)
        })
        .collect()
}

/// A metódust tartalmazó típus fajtája (a hívott sor jelöléséhez).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Owner {
    Interface,
    Trait,
    /// Absztrakt osztály.
    Abstract,
    /// Sima osztály / struct, vagy nem derült ki.
    Other,
}

/// A típus-deklaráció kulcsszavai (a deklarációs sor felismeréséhez).
const DECLARES: &[&str] = &[
    "class",
    "struct",
    "enum",
    "impl",
    "type",
    "extension",
    "object",
];

/// A `container` típus fajtája a deklarációs sorából: az `above` a fájl sorai a metódus soráig, alulról az első sor,
/// amelyben a típus neve és egy deklaráló kulcsszó is áll (`interface X`, `trait X`, `abstract class X`,
/// `type X interface`, `protocol X`). A megjegyzés-sorok kimaradnak; ha nincs ilyen sor, `Other`.
pub(super) fn owner_kind(above: &[String], container: &str) -> Owner {
    for line in above.iter().rev() {
        let text = line.trim_start();
        if text.starts_with("//")
            || text.starts_with("/*")
            || text.starts_with('*')
            || text.starts_with('#')
        {
            continue;
        }
        let words: Vec<&str> = text
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty())
            .collect();
        if !words.contains(&container) {
            continue;
        }
        if words.contains(&"interface") || words.contains(&"protocol") {
            return Owner::Interface;
        }
        if words.contains(&"trait") {
            return Owner::Trait;
        }
        if words.contains(&"abstract") && words.contains(&"class") {
            return Owner::Abstract;
        }
        if DECLARES.iter().any(|keyword| words.contains(keyword)) {
            return Owner::Other;
        }
    }
    Owner::Other
}
