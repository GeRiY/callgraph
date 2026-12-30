//! Hibatűrő Twig-szkenner: a sablonból a nyers HTML-szakaszok, a `{{ }}` kimenetek és a `{% %}` címkék forrásbeli
//! sorrendben, és egy kifejezés-tokenizáló. A `{# #}` komment kimarad, a `{% verbatim %}` / `{% raw %}` törzse
//! nyers szöveg. Nem teljes parser: a lezáratlan szerkezet a fájl végéig elhagyott, soha nem hiba.

/// A szkennelt elemek; a `*_at` / `start` bájt-hely a sablonban.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Item {
    /// Nyers HTML a címkék között.
    Text { start: usize, end: usize },
    /// `{{ kifejezés }}`.
    Output { body: String, body_at: usize },
    /// `{% név kifejezés %}`.
    Tag {
        name: String,
        rest: String,
        rest_at: usize,
        start: usize,
    },
}

/// A kifejezés egy tokenje.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Tok {
    Name(String),
    Str(String),
    Num,
    /// Egykarakteres írásjel; a `=>` `'→'`, a többkarakteres operátor (`==`, `!=`, `<=`, `??` …) `'≠'`.
    Punct(char),
}

/// A záró jel (`}}` / `%}`) helye `from`-tól: a string-literálok és (a `}}`-nél) a `{}` mélység figyelembe vételével.
fn find_close(b: &[u8], from: usize, output: bool) -> Option<usize> {
    let close: &[u8] = if output { b"}}" } else { b"%}" };
    let mut quote: Option<u8> = None;
    let mut depth = 0i32;
    let mut i = from;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 1;
            } else if c == q {
                quote = None;
            }
        } else if c == b'\'' || c == b'"' {
            quote = Some(c);
        } else if depth <= 0 && b[i..].starts_with(close) {
            return Some(i);
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
        }
        i += 1;
    }
    None
}

/// A címke törzse a térköz-vezérlő (`-` / `~`) nélkül: (a törzs, a kezdetének helye a sablonban).
fn trimmed(text: &str, from: usize, to: usize) -> (&str, usize) {
    let body = &text[from..to];
    let body = body.strip_prefix(['-', '~']).unwrap_or(body);
    let lead = to - from - body.len();
    let body = body.strip_suffix(['-', '~']).unwrap_or(body);
    let start = body.len() - body.trim_start().len();
    (body.trim(), from + lead + start)
}

/// A `{% endverbatim %}` eleje és vége `from`-tól.
fn end_tag(text: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let mut at = from;
    while let Some(found) = text[at..].find("{%") {
        let open = at + found;
        let close = find_close(text.as_bytes(), open + 2, false)?;
        let (body, _) = trimmed(text, open + 2, close);
        if body.strip_prefix("end") == Some(name) {
            return Some((open, close + 2));
        }
        at = open + 2;
    }
    None
}

/// A sablon elemei.
pub(super) fn scan(text: &str) -> Vec<Item> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let push_text = |out: &mut Vec<Item>, start: usize, end: usize| {
        if end > start {
            out.push(Item::Text { start, end });
        }
    };
    let mut from = 0;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] != b'{' || !matches!(b[i + 1], b'#' | b'{' | b'%') {
            i += 1;
            continue;
        }
        push_text(&mut out, from, i);
        let kind = b[i + 1];
        if kind == b'#' {
            i = text[i + 2..]
                .find("#}")
                .map_or(b.len(), |at| i + 2 + at + 2);
            from = i;
            continue;
        }
        let Some(close) = find_close(b, i + 2, kind == b'{') else {
            return out;
        };
        let (body, at) = trimmed(text, i + 2, close);
        let start = i;
        i = close + 2;
        if kind == b'{' {
            out.push(Item::Output {
                body: body.to_owned(),
                body_at: at,
            });
        } else {
            let name_len = body
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(body.len());
            let name = &body[..name_len];
            if matches!(name, "verbatim" | "raw") {
                let (end, after) = end_tag(text, i, name).unwrap_or((b.len(), b.len()));
                push_text(&mut out, i, end);
                i = after;
            } else {
                let rest = body[name_len..].trim_start();
                out.push(Item::Tag {
                    name: name.to_owned(),
                    rest: rest.to_owned(),
                    rest_at: at + body.len() - rest.len(),
                    start,
                });
            }
        }
        from = i;
    }
    push_text(&mut out, from, b.len());
    out
}

/// Egy kifejezés tokenjei a kezdőhelyükkel (a kifejezésen belüli bájt-hely).
pub(super) fn tokens(code: &str) -> Vec<(Tok, usize)> {
    let mut out = Vec::new();
    let mut chars = code.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let mut name = String::from(c);
            while let Some(&(_, n)) = chars.peek() {
                if !(n.is_alphanumeric() || n == '_') {
                    break;
                }
                name.push(n);
                chars.next();
            }
            out.push((Tok::Name(name), at));
        } else if c.is_ascii_digit() {
            while chars.peek().is_some_and(|(_, n)| n.is_ascii_digit()) {
                chars.next();
            }
            out.push((Tok::Num, at));
        } else if c == '\'' || c == '"' {
            let mut value = String::new();
            while let Some((_, n)) = chars.next() {
                if n == '\\' {
                    // csak az idézőjel és a `\` escape-je oldódik fel; a többi a `\`-sel együtt marad
                    match chars.next() {
                        Some((_, e)) if e == c || e == '\\' => value.push(e),
                        Some((_, e)) => {
                            value.push('\\');
                            value.push(e);
                        }
                        None => {}
                    }
                } else if n == c {
                    break;
                } else {
                    value.push(n);
                }
            }
            out.push((Tok::Str(value), at));
        } else {
            let next = chars.peek().map(|&(_, n)| n);
            let pair = match (c, next) {
                ('=', Some('>')) => Some('→'),
                ('=', Some('=')) | ('!', Some('=')) | ('<', Some('=')) | ('>', Some('=')) => {
                    Some('≠')
                }
                ('?', Some('?')) | ('?', Some(':')) | ('.', Some('.')) => Some('≠'),
                _ => None,
            };
            if let Some(op) = pair {
                chars.next();
                // `===` / `!==`
                if op == '≠' && chars.peek().is_some_and(|&(_, n)| n == '=') {
                    chars.next();
                }
                out.push((Tok::Punct(op), at));
            } else {
                out.push((Tok::Punct(c), at));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_verbatim_are_not_code() {
        let text = "a{# {{ x }} #}b{%- verbatim -%}{{ y }}{% endverbatim %}{{ '}}' }}";
        let items = scan(text);
        let outputs: Vec<&str> = items
            .iter()
            .filter_map(|item| match item {
                Item::Output { body, .. } => Some(body.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(outputs, ["'}}'"]);
    }

    #[test]
    fn unterminated_constructs_do_not_panic() {
        for text in ["{{ a", "{% if", "{# x", "{", "{% verbatim %}x", "{{ 'é"] {
            scan(text);
        }
        assert!(tokens("'é").len() == 1);
    }

    #[test]
    fn arrows_and_comparisons_are_not_assignments() {
        let kinds: Vec<Tok> = tokens("a == b => c = 1")
            .into_iter()
            .map(|(tok, _)| tok)
            .collect();
        assert!(kinds.contains(&Tok::Punct('→')));
        assert!(kinds.contains(&Tok::Punct('≠')));
        assert!(kinds.contains(&Tok::Punct('=')));
    }
}
