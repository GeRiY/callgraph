//! Egyedi route-middleware: alias → osztály, és hogy a `handle()` visszautasít-e a `$next` előtt.

use std::sync::LazyLock;

use regex::Regex;

/// Egy egyedi middleware ítélete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// A `$next` előtt visszautasít: jogosultság-őr.
    Guard,
    /// Feloldott, de nem találunk benne visszautasítást (pl. csak naplóz).
    NoAbort,
    /// Az osztály nem oldható fel.
    Unresolved,
}

/// `->alias([..])`, `$middlewareAliases = [..]`, `$routeMiddleware = [..]` eleje.
static TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:->alias\(\s*|\$(?:middlewareAliases|routeMiddleware)\s*=\s*)\[")
        .expect("valid regex")
});

/// Egy `'nev' => Osztaly::class` (vagy `'Teljes\Nev'` sztring) pár a táblában.
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"['"]([^'"]+)['"]\s*=>\s*(?:(\\?[\w\\]+)::class|['"](\\?[\w\\]+)['"])"#)
        .expect("valid regex")
});

/// Visszautasítás: `abort*` / `throw*` hívás, `throw`, vagy 401 / 403 választ visszaadó `return`.
static REFUSES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:abort(?:_if|_unless)?|throw_(?:if|unless))\s*\(|\bthrow\s|\breturn\s+(?:response\s*\(|new\s+\\?\w*Response\s*\()[^;]*\b(?:401|403|HTTP_UNAUTHORIZED|HTTP_FORBIDDEN)\b",
    )
    .expect("valid regex")
});

/// A visszautasítás a kérés / felhasználó alapján dönt (a puszta funkció-kapcsoló nem jogosultság).
static ASKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$request\b|\brequest\(|\bauth\(|\bAuth::|->user\b|\$user\b").expect("valid regex")
});

static COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/|//[^\n]*").expect("valid regex"));

/// Az alias-táblák párjai: (alias, a fájlban írt osztálynév).
pub(super) fn aliases(source: &str) -> Vec<(String, String)> {
    let text = COMMENT.replace_all(source, "");
    let mut found = Vec::new();
    for table in TABLE.find_iter(&text) {
        let rest = &text[table.end()..];
        let mut depth = 0usize;
        let end = rest
            .char_indices()
            .find_map(|(at, ch)| {
                match ch {
                    '[' => depth += 1,
                    ']' if depth == 0 => return Some(at),
                    ']' => depth -= 1,
                    _ => {}
                }
                None
            })
            .unwrap_or(rest.len());
        for pair in PAIR.captures_iter(&rest[..end]) {
            if let Some(class) = pair.get(2).or_else(|| pair.get(3)) {
                found.push((pair[1].to_owned(), class.as_str().to_owned()));
            }
        }
    }
    found
}

/// A `handle()` (a `from..=to` sorok) a `$next(` előtti része visszautasít-e.
pub(super) fn verdict(source: &str, from: u32, to: u32) -> Verdict {
    let from = from.max(1);
    let body: String = source
        .lines()
        .skip(from as usize - 1)
        .take((to.max(from) - from + 1) as usize)
        .collect::<Vec<_>>()
        .join("\n");
    let body = COMMENT.replace_all(&body, "");
    // a szignatúra `$request` paramétere nem számít
    let inner = body.split_once('{').map_or("", |(_, rest)| rest);
    let before = inner.split_once("$next(").map_or(inner, |(head, _)| head);
    if REFUSES.is_match(before) && ASKS.is_match(before) {
        Verdict::Guard
    } else {
        Verdict::NoAbort
    }
}
