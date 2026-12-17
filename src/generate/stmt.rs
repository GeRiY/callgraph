//! Egysoros törzs szétvágása utasításonként egy sorra (PHP, JS / TS, React törzsek és `php{…}` blokkok közös
//! segédje). Egy apró lexer átugorja a szövegliterálokat (`'…'`, `"…"`, sablon-literál `${…}`-szel) és a
//! kommentet; a `( )` / `[ ]` belsejében lévő `;` (pl. `for (i = 0; i < n; i++)`) nem vág. Az olyan `{ … }`
//! blokkot, amelynek legfelső szintjén van `;`, kibontja (a tartalom eggyel mélyebben, a `}` külön sorban);
//! az objektum-literál / `match` / destrukturálás (nincs benne `;`) egy sorban marad. Pontosvesszőt nem vesz el és
//! nem tesz hozzá; bármilyen egyensúlyhiánynál `None` (a hívó az eredeti szöveget írja ki).

/// A `text` utasításonként egy sorban, a behúzás-egységgel (`unit`) a belső blokkokhoz; a sorok relatív behúzásúak.
/// `None`, ha a szöveg többsoros (a kézzel tördelt törzset változatlanul hagyjuk), üres vagy kiegyensúlyozatlan.
pub fn split_one_line(text: &str, unit: &str) -> Option<Vec<String>> {
    let text = text.trim();
    if text.is_empty() || text.contains(['\n', '\r']) {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    statements(&chars, unit, 0)
}

/// Egy literál (szöveg, sablon, komment) utáni pozíció, ha `i` ilyen kezdete; `Ok(None)`: nem az; `Err`: lezáratlan.
fn literal_end(c: &[char], i: usize) -> Result<Option<usize>, ()> {
    match c[i] {
        q @ ('\'' | '"') => {
            let mut j = i + 1;
            while j < c.len() {
                match c[j] {
                    '\\' => j += 2,
                    x if x == q => return Ok(Some(j + 1)),
                    _ => j += 1,
                }
            }
            Err(())
        }
        '`' => {
            let mut j = i + 1;
            while j < c.len() {
                match c[j] {
                    '\\' => j += 2,
                    '`' => return Ok(Some(j + 1)),
                    '$' if c.get(j + 1) == Some(&'{') => j = close_brace(c, j + 1)? + 1,
                    _ => j += 1,
                }
            }
            Err(())
        }
        '/' => match c.get(i + 1) {
            Some('/') => Ok(Some(c.len())),
            Some('*') => (i + 2..c.len().saturating_sub(1))
                .find(|&j| c[j] == '*' && c[j + 1] == '/')
                .map(|j| Some(j + 2))
                .ok_or(()),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Az `open`-nél nyíló `{` párjának pozíciója.
fn close_brace(c: &[char], open: usize) -> Result<usize, ()> {
    let mut depth = 0usize;
    let mut i = open;
    while i < c.len() {
        if let Some(j) = literal_end(c, i)? {
            i = j;
            continue;
        }
        match c[i] {
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1).ok_or(())?;
                if depth == 0 {
                    return Ok(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err(())
}

/// Utasítás-blokk-e a tartalom: a legfelső szintjén (zárójelen kívül) van `;`, vagy egy beágyazott, `)` / `=>` /
/// `else` / `try` / `finally` / `do` utáni blokkja az.
fn needs_expand(c: &[char]) -> Result<bool, ()> {
    let mut depth = 0usize;
    let mut i = 0;
    while i < c.len() {
        if let Some(j) = literal_end(c, i)? {
            i = j;
            continue;
        }
        match c[i] {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.checked_sub(1).ok_or(())?,
            ';' if depth == 0 => return Ok(true),
            '{' => {
                let j = close_brace(c, i)?;
                if depth == 0 && introduces_block(&c[..i]) && needs_expand(&c[i + 1..j])? {
                    return Ok(true);
                }
                i = j;
            }
            '}' => return Err(()),
            _ => {}
        }
        i += 1;
    }
    Ok(false)
}

/// A `{` előtti szöveg utasítás-blokkot nyit-e (`if (…)`, `=>`, `else` …), nem objektum-literált.
fn introduces_block(before: &[char]) -> bool {
    let text: String = before.iter().collect();
    let text = text.trim_end();
    text.ends_with(')')
        || text.ends_with("=>")
        || ["else", "try", "finally", "do"]
            .iter()
            .any(|w| text.ends_with(w))
}

/// A `}` után ugyanabban a sorban marad-e a folytatás (`else`, `catch`, `finally`, `while`, `)`, `,`, `;`, `.`, `]`)?
fn attaches(rest: &[char]) -> bool {
    let Some(&first) = rest.first() else {
        return false;
    };
    if matches!(first, ')' | ',' | ';' | '.' | ']') {
        return true;
    }
    ["else", "catch", "finally", "while"].iter().any(|w| {
        let w: Vec<char> = w.chars().collect();
        rest.starts_with(&w)
            && !rest
                .get(w.len())
                .is_some_and(|x| x.is_alphanumeric() || *x == '_')
    })
}

fn flush(cur: &mut String, lines: &mut Vec<String>, pad: &str) {
    let t = cur.trim();
    if !t.is_empty() {
        lines.push(format!("{pad}{t}"));
    }
    cur.clear();
}

fn skip_space(c: &[char], mut i: usize) -> usize {
    while c.get(i).is_some_and(|x| x.is_whitespace()) {
        i += 1;
    }
    i
}

fn statements(c: &[char], unit: &str, level: usize) -> Option<Vec<String>> {
    let pad = unit.repeat(level);
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut paren = 0usize;
    let mut i = 0;
    while i < c.len() {
        if let Some(j) = literal_end(c, i).ok()? {
            cur.extend(&c[i..j]);
            i = j;
            continue;
        }
        match c[i] {
            '(' | '[' => {
                paren += 1;
                cur.push(c[i]);
                i += 1;
            }
            ')' | ']' => {
                paren = paren.checked_sub(1)?;
                cur.push(c[i]);
                i += 1;
            }
            '}' => return None,
            ';' if paren == 0 => {
                cur.push(';');
                flush(&mut cur, &mut lines, &pad);
                i = skip_space(c, i + 1);
            }
            '{' => {
                let j = close_brace(c, i).ok()?;
                let inner = &c[i + 1..j];
                if needs_expand(inner).ok()? {
                    cur.push('{');
                    flush(&mut cur, &mut lines, &pad);
                    lines.extend(statements(inner, unit, level + 1)?);
                    cur.push('}');
                    i = j + 1;
                    let k = skip_space(c, i);
                    if !attaches(&c[k..]) {
                        flush(&mut cur, &mut lines, &pad);
                        i = k;
                    }
                } else {
                    cur.extend(&c[i..=j]);
                    i = j + 1;
                }
            }
            ch => {
                cur.push(ch);
                i += 1;
            }
        }
    }
    flush(&mut cur, &mut lines, &pad);
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::split_one_line;

    fn split(text: &str) -> Vec<String> {
        split_one_line(text, "  ").expect("balanced")
    }

    #[test]
    fn two_php_statements_become_two_lines() {
        assert_eq!(
            split("$c = Contact::create($r->validated()); return response()->json($c, 201);"),
            vec![
                "$c = Contact::create($r->validated());",
                "return response()->json($c, 201);"
            ]
        );
    }

    #[test]
    fn three_js_statements_and_a_last_one_without_semicolon() {
        assert_eq!(
            split("loading.value = true; const r = await fetch('/api/x'); loading.value = false"),
            vec![
                "loading.value = true;",
                "const r = await fetch('/api/x');",
                "loading.value = false"
            ]
        );
    }

    #[test]
    fn for_header_semicolons_do_not_split() {
        assert_eq!(
            split("for (let i = 0; i < n; i++) { a(); b(); } c();"),
            vec![
                "for (let i = 0; i < n; i++) {",
                "  a();",
                "  b();",
                "}",
                "c();"
            ]
        );
        assert_eq!(split("for (;;) x();"), vec!["for (;;) x();"]);
    }

    #[test]
    fn object_literal_and_destructuring_stay_inline() {
        assert_eq!(
            split("const r = await fetch(u, { method: 'DELETE' }); const { a, b } = x;"),
            vec![
                "const r = await fetch(u, { method: 'DELETE' });",
                "const { a, b } = x;"
            ]
        );
        assert_eq!(
            split("return match ($x) { 1 => 'a', default => 'b' };"),
            vec!["return match ($x) { 1 => 'a', default => 'b' };"]
        );
    }

    #[test]
    fn if_else_blocks_are_expanded() {
        assert_eq!(
            split("if (x) { a(); b(); } else { c(); }"),
            vec!["if (x) {", "  a();", "  b();", "} else {", "  c();", "}"]
        );
    }

    #[test]
    fn arrow_function_in_a_call_keeps_the_tail_attached() {
        assert_eq!(
            split("setTimeout(() => { a(); b(); }, 100); done();"),
            vec![
                "setTimeout(() => {",
                "  a();",
                "  b();",
                "}, 100);",
                "done();"
            ]
        );
    }

    #[test]
    fn template_literal_and_string_semicolons_do_not_split() {
        assert_eq!(
            split("const s = `a; {b} ${f({ x: 1 })}; c`; const t = 'x; y'; u();"),
            vec![
                "const s = `a; {b} ${f({ x: 1 })}; c`;",
                "const t = 'x; y';",
                "u();"
            ]
        );
    }

    #[test]
    fn multi_line_and_unbalanced_text_is_not_touched() {
        assert_eq!(split_one_line("a();\nb();", "  "), None);
        assert_eq!(split_one_line("a('x; b();", "  "), None);
        assert_eq!(split_one_line("a()); b();", "  "), None);
        assert_eq!(split_one_line("a(); }", "  "), None);
    }

    #[test]
    fn nested_blocks_are_indented_deeper() {
        assert_eq!(
            split("try { if (a) { b(); c(); } } catch (e) { d(); }"),
            vec![
                "try {",
                "  if (a) {",
                "    b();",
                "    c();",
                "  }",
                "} catch (e) {",
                "  d();",
                "}"
            ]
        );
    }
}
