//! Kognitív bonyolultság (SonarSource-stílus, becslés) a forrásból, render-időben: láncindító `if` / `switch` /
//! `match` / ciklus / `catch` / ternáris `+1` és a beágyazási szint, minden azonos logikai operátor-sorozat `+1`, a
//! `goto` és a rekurzió `+1`. Kulcsszó- és zárójel-szkennelés (szöveg és megjegyzés kihagyva); Python nincs.

use std::path::Path;

/// Egy kód-elem és a környező üres hely (a ternáris `?` felismeréséhez).
struct Token {
    text: String,
    spaced_before: bool,
    spaced_after: bool,
}

/// A nyelv lexikai és kulcsszó-szabályai.
#[derive(Clone, Copy)]
struct Rules {
    ext: &'static str,
    /// `'` karakter-literál / élettartam (nem szöveg-határoló).
    char_quote: bool,
    ternary: bool,
}

fn rules(file: &str) -> Option<Rules> {
    let ext = Path::new(file)
        .extension()?
        .to_string_lossy()
        .to_ascii_lowercase();
    let (ext, char_quote, ternary) = match ext.as_str() {
        "php" => ("php", false, true),
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" => ("js", false, true),
        "swift" => ("swift", false, true),
        "java" => ("java", true, true),
        "rs" => ("rs", true, false),
        "go" => ("go", true, false),
        "kt" | "kts" => ("kt", true, false),
        _ => return None,
    };
    Some(Rules {
        ext,
        char_quote,
        ternary,
    })
}

const OPERATORS: [&str; 10] = ["?->", "->", "::", "??", "?.", "?:", "&&", "||", "=>", "//"];

/// A forrás-szöveg elemei; a szöveg-literál egyetlen `"` elem, a megjegyzés üres helynek számít.
fn tokens(text: &str, rules: Rules) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Token> = Vec::new();
    let mut spaced = true;
    let mut i = 0;
    let push = |out: &mut Vec<Token>, text: String, spaced: &mut bool| {
        out.push(Token {
            text,
            spaced_before: *spaced,
            spaced_after: false,
        });
        *spaced = false;
    };
    let space = |out: &mut Vec<Token>, spaced: &mut bool| {
        if let Some(last) = out.last_mut()
            && !*spaced
        {
            last.spaced_after = true;
        }
        *spaced = true;
    };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let line_comment = (c == '/' && next == Some('/'))
            || (rules.ext == "php" && c == '#' && next != Some('['));
        if line_comment {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            space(&mut out, &mut spaced);
            continue;
        }
        if c == '/' && next == Some('*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
            space(&mut out, &mut spaced);
            continue;
        }
        if c.is_whitespace() {
            space(&mut out, &mut spaced);
            i += 1;
        } else if c == '"' || c == '`' || (c == '\'' && !rules.char_quote) {
            i += 1;
            while i < chars.len() && chars[i] != c {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            push(&mut out, "\"".to_owned(), &mut spaced);
        } else if c == '\'' {
            // `'x'` / `'\n'`: karakter-literál; különben élettartam
            if next == Some('\\') {
                i += 3;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
                push(&mut out, "\"".to_owned(), &mut spaced);
            } else if chars.get(i + 2) == Some(&'\'') {
                i += 3;
                push(&mut out, "\"".to_owned(), &mut spaced);
            } else {
                i += 1;
            }
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$')) {
                i += 1;
            }
            push(&mut out, chars[start..i].iter().collect(), &mut spaced);
        } else {
            let found = OPERATORS.iter().find(|op| {
                op.chars()
                    .enumerate()
                    .all(|(n, o)| chars.get(i + n) == Some(&o))
            });
            let token = found.map_or_else(|| c.to_string(), |op| (*op).to_owned());
            i += token.chars().count();
            push(&mut out, token, &mut spaced);
        }
    }
    out
}

/// Vezérlési szerkezet-e a kulcsszó, amely beágyazást nyit és `+1`-et ad.
fn control(word: &str, ext: &str) -> bool {
    match word {
        "if" | "for" | "while" | "do" | "switch" | "catch" => true,
        "foreach" => ext == "php",
        "match" => matches!(ext, "php" | "rs"),
        "loop" => ext == "rs",
        "when" => ext == "kt",
        "guard" | "repeat" => ext == "swift",
        "select" => ext == "go",
        _ => false,
    }
}

/// A `name` metódus kognitív bonyolultsága a `source` `start`–`end` soraiból; `None`: nem támogatott nyelv.
pub(crate) fn cognitive(
    file: &str,
    source: &str,
    start: u32,
    end: u32,
    name: &str,
) -> Option<usize> {
    let rules = rules(file)?;
    let text = source
        .lines()
        .skip(start.saturating_sub(1) as usize)
        .take(end.saturating_sub(start) as usize + 1)
        .collect::<Vec<_>>()
        .join("\n");
    Some(score(&tokens(&text, rules), rules, name))
}

fn score(tokens: &[Token], rules: Rules, name: &str) -> usize {
    let mut total = 0;
    // a nyitott `{`-k: beágyaz-e
    let mut stack: Vec<bool> = Vec::new();
    let mut nesting = 0usize;
    let mut paren = 0usize;
    // a törzsére váró szerkezet: (zárójel-mélység, `do`-e)
    let mut pending: Option<(usize, bool)> = None;
    let mut do_braces: Vec<usize> = Vec::new();
    let mut skip_while = false;
    let mut last_bool: Option<&str> = None;
    let mut recursive = false;
    let text = |at: usize| tokens.get(at).map_or("", |t| t.text.as_str());
    for (at, token) in tokens.iter().enumerate() {
        let word = token.text.as_str();
        let prev = at.checked_sub(1).map_or("", &text);
        let member = matches!(
            prev,
            "->" | "?->" | "::" | "." | "?." | "function" | "fn" | "func"
        );
        match word {
            "(" | "[" => paren += 1,
            ")" | "]" => paren = paren.saturating_sub(1),
            "{" => {
                let closure = prev == "=>" && rules.ext == "js";
                let owned = pending.is_some_and(|(depth, _)| depth == paren);
                // az első `{` a metódus törzse: nem szint
                let nests = !stack.is_empty() && (owned || closure);
                if owned {
                    if pending.is_some_and(|(_, is_do)| is_do) {
                        do_braces.push(stack.len());
                    }
                    pending = None;
                }
                stack.push(nests);
                nesting += usize::from(nests);
                last_bool = None;
            }
            "}" => {
                if stack.pop() == Some(true) {
                    nesting -= 1;
                }
                if do_braces.last() == Some(&stack.len()) {
                    do_braces.pop();
                    skip_while = true;
                }
                last_bool = None;
            }
            ";" => {
                if pending.is_some_and(|(depth, _)| depth == paren) {
                    pending = None;
                }
                last_bool = None;
            }
            "," => last_bool = None,
            "goto" if !member => total += 1,
            "&&" | "||" | "and" | "or" if !member => {
                if matches!(word, "and" | "or") && rules.ext != "php" {
                    continue;
                }
                if last_bool != Some(word) {
                    total += 1;
                }
                last_bool = Some(word);
            }
            "?" if rules.ternary && token.spaced_before && token.spaced_after => {
                total += 1 + nesting;
            }
            "?:" if rules.ternary && token.spaced_before => total += 1 + nesting,
            "else" | "elseif" if !member => pending = Some((paren, false)),
            "function" if !stack.is_empty() => pending = Some((paren, false)),
            _ if !member && control(word, rules.ext) && text(at + 1) != ":" => {
                if word == "while" && skip_while {
                    skip_while = false;
                    continue;
                }
                // `else if`: a lánc része, nem új szerkezet
                if !(word == "if" && prev == "else") {
                    total += 1 + nesting;
                }
                pending = Some((paren, matches!(word, "do" | "repeat")));
            }
            _ if word == name && text(at + 1) == "(" => {
                let own = matches!(prev, "->" | "?->" | "::" | ".")
                    && matches!(
                        at.checked_sub(2).map_or("", &text),
                        "$this" | "this" | "self" | "static" | "Self"
                    );
                recursive |= !stack.is_empty() && (own || !member);
            }
            _ => {}
        }
    }
    total + usize::from(recursive)
}

#[cfg(test)]
mod tests {
    use super::cognitive;

    fn of(file: &str, source: &str, name: &str) -> Option<usize> {
        cognitive(file, source, 1, source.lines().count() as u32, name)
    }

    #[test]
    fn a_chain_counts_once_and_nesting_adds_up() {
        let src = "function a($x, $y, $z) {\n  if ($x && $y && $z) {\n    foreach ($x as $i) {\n      if ($i) { b(); }\n    }\n  } elseif ($y) {\n    b();\n  } else if ($z) {\n    b();\n  } else {\n    b();\n  }\n}";
        // if 1, && 1, foreach 2, belső if 3
        assert_eq!(of("a.php", src, "a"), Some(7));
    }

    #[test]
    fn switch_ternary_catch_and_operator_changes() {
        let src = "function f(a, b, c) {\n  switch (a) {\n    case 1: return a ? 1 : 2;\n  }\n  try { g(); } catch (e) {\n    if (a || b && c) { g?.(); }\n  }\n}";
        // switch 1, ternáris 2, catch 1, if 2, `||` és `&&` 2
        assert_eq!(of("f.ts", src, "f"), Some(8));
    }

    #[test]
    fn a_do_while_a_short_ternary_and_recursion() {
        let src = "function walk($n) {\n  do { $n--; } while ($n > 0);\n  return $n ?: $this->walk($n);\n}";
        assert_eq!(of("w.php", src, "walk"), Some(3));
        // más objektum azonos nevű metódusa nem rekurzió
        assert_eq!(
            of("w.php", "function walk($o) {\n  $o->walk();\n}", "walk"),
            Some(0)
        );
    }

    #[test]
    fn strings_comments_and_the_try_operator_are_skipped() {
        let src = "fn f(x: Option<u8>) -> Option<u8> {\n    // if a && b\n    let s = \"if || while\";\n    match x? {\n        1 => if true { None } else if false { None } else { x },\n        _ => x,\n    }\n}";
        // match 1, a karban lévő if 2
        assert_eq!(of("f.rs", src, "f"), Some(3));
        assert_eq!(of("f.py", "def f():\n    pass", "f"), None);
    }
}
