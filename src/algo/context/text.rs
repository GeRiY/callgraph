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

/// A közös bal oldali behúzás levágása, az üres sorok nélkül.
pub(super) fn dedent(lines: &[String]) -> Vec<String> {
    let indent = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.get(indent..)
                .unwrap_or(line.trim_start())
                .trim_end()
                .to_owned()
        })
        .collect()
}
