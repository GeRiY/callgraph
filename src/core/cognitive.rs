//! Kognitív bonyolultság (SonarSource-szabályok, forrás-szkennelésből, render-időben). `+1` + a beágyazási szint:
//! `if`, ternáris `a ? b : c`, `switch` / `match`, ciklus, `catch`. `+1` szint nélkül: `else` / `else if` / `elseif`,
//! minden azonos logikai operátor-sorozat, `goto`, címkés `break` / `continue`, közvetlen rekurzió. A szintet az
//! if/else-, switch-, ciklus-, catch- és a beágyazott függvény- / closure- / nyíl-törzsek növelik. Nem számít:
//! `try` / `finally`, `??`, `?:`, `?.` / `?->`, a Rust `?`, `return` / `throw`, `throw_if`. Python nincs.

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
        "php" | "phtml" => ("php", false, true),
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

/// Egy törzsére váró szerkezet: a zárójel- és kapcsos-mélység, ahol állt.
struct Pending {
    paren: usize,
    braces: usize,
    do_loop: bool,
    guard: bool,
}

/// A bejárás állapota.
#[derive(Default)]
struct Scan {
    total: usize,
    /// a nyitott `{`-k: beágyaz-e
    stack: Vec<bool>,
    nesting: usize,
    paren: usize,
    pending: Vec<Pending>,
    /// a `{` nélküli nyíl- / closure-törzsek: (zárójel-mélység, kapcsos-mélység)
    exprs: Vec<(usize, usize)>,
    /// az elem, ahol a következő closure törzse kezdődik
    body_at: Option<usize>,
    /// a PHP `fn` zárójel-mélysége a `=>`-ig
    php_fn: Option<usize>,
    /// a mért függvény maga is nyíl / closure: az első nem szint
    outer: bool,
    do_braces: Vec<usize>,
    skip_while: bool,
    last_bool: Option<String>,
}

impl Scan {
    fn depth(&self) -> usize {
        self.nesting + self.exprs.len()
    }

    fn wait(&mut self, do_loop: bool, guard: bool) {
        let (paren, braces) = (self.paren, self.stack.len());
        // ugyanott a második szerkezet (`else if`) az elsőt váltja
        if self
            .pending
            .last()
            .is_some_and(|p| p.paren == paren && p.braces == braces)
        {
            self.pending.pop();
        }
        self.pending.push(Pending {
            paren,
            braces,
            do_loop,
            guard,
        });
    }

    fn open_closure(&mut self, body: usize) {
        if self.stack.is_empty() && !self.outer {
            self.outer = true;
        } else {
            self.body_at = Some(body);
        }
    }

    /// A kifejezés-törzsek vége `,` / `;` / új utasítás helyén.
    fn end_exprs(&mut self) {
        while self
            .exprs
            .last()
            .is_some_and(|&(p, b)| p >= self.paren && b >= self.stack.len())
        {
            self.exprs.pop();
        }
    }

    fn open_brace(&mut self, closure: bool) {
        let owned = self.pending.last().is_some_and(|p| p.paren == self.paren);
        if owned && self.pending.pop().is_some_and(|p| p.do_loop) {
            self.do_braces.push(self.stack.len());
        }
        // az első `{` a metódus törzse: nem szint
        let nests = !self.stack.is_empty() && (owned || closure);
        self.stack.push(nests);
        self.nesting += usize::from(nests);
        self.last_bool = None;
    }

    fn close_brace(&mut self) {
        if self.stack.pop() == Some(true) {
            self.nesting -= 1;
        }
        let open = self.stack.len();
        self.exprs.retain(|&(_, b)| b <= open);
        self.pending.retain(|p| p.braces <= open);
        if self.do_braces.last() == Some(&open) {
            self.do_braces.pop();
            self.skip_while = true;
        }
        self.last_bool = None;
    }
}

/// Rust closure: a `|…|` utáni törzs kezdete; `None`: nem closure (bitenkénti / logikai `|`).
fn rust_closure(tokens: &[Token], at: usize) -> Option<usize> {
    let text = |at: usize| tokens.get(at).map_or("", |t| t.text.as_str());
    let prev = at.checked_sub(1).map_or("", text);
    if !matches!(
        prev,
        "(" | "," | "=" | "move" | "{" | ";" | "=>" | "return" | ":" | "["
    ) {
        return None;
    }
    let close = if text(at) == "||" {
        at
    } else {
        at + 1 + tokens.get(at + 1..)?.iter().position(|t| t.text == "|")?
    };
    // `-> T { … }`: a törzs a kapcsosnál kezdődik
    if text(close + 1) == "->" {
        let brace = tokens
            .get(close + 1..)?
            .iter()
            .position(|t| t.text == "{")?;
        return Some(close + 1 + brace);
    }
    Some(close + 1)
}

fn score(tokens: &[Token], rules: Rules, name: &str) -> usize {
    let mut scan = Scan::default();
    let mut recursive = false;
    let ext = rules.ext;
    let text = |at: usize| tokens.get(at).map_or("", |t| t.text.as_str());
    for (at, token) in tokens.iter().enumerate() {
        let word = token.text.as_str();
        let prev = at.checked_sub(1).map_or("", text);
        let member = matches!(
            prev,
            "->" | "?->" | "::" | "." | "?." | "function" | "fn" | "func"
        );
        let closure = scan.body_at == Some(at);
        if closure {
            scan.body_at = None;
            if word != "{" {
                scan.exprs.push((scan.paren, scan.stack.len()));
            }
        }
        match word {
            "(" | "[" => scan.paren += 1,
            ")" | "]" => {
                scan.paren = scan.paren.saturating_sub(1);
                let paren = scan.paren;
                scan.exprs.retain(|&(p, _)| p <= paren);
            }
            "{" => scan.open_brace(closure),
            "}" => scan.close_brace(),
            ";" => {
                // Go fejlécben (`if x := f(); x {`) a `;` nem zár le
                if ext != "go" && scan.pending.last().is_some_and(|p| p.paren == scan.paren) {
                    scan.pending.pop();
                }
                scan.end_exprs();
                scan.last_bool = None;
            }
            "," => {
                scan.end_exprs();
                scan.last_bool = None;
            }
            "const" | "let" | "var" | "return" if ext == "js" && prev != "=>" => scan.end_exprs(),
            "=>" => match ext {
                "js" => scan.open_closure(at + 1),
                "php" if scan.php_fn == Some(scan.paren) => {
                    scan.php_fn = None;
                    scan.open_closure(at + 1);
                }
                // `x if y => z,`: a kar-őr `if`-jének nincs törzse
                "rs" if text(at + 1) != "{"
                    && scan.pending.last().is_some_and(|p| p.paren == scan.paren) =>
                {
                    scan.pending.pop();
                }
                _ => {}
            },
            "->" if ext == "java" => scan.open_closure(at + 1),
            "fn" if ext == "php" => scan.php_fn = Some(scan.paren),
            "|" | "||" if ext == "rs" && rust_closure(tokens, at).is_some() => {
                if let Some(body) = rust_closure(tokens, at) {
                    scan.open_closure(body);
                }
            }
            "goto" if !member => scan.total += 1,
            // címkés ugrás: `break outer;`
            "break" | "continue"
                if matches!(ext, "js" | "java" | "go")
                    && matches!(text(at + 2), ";" | "}")
                    && text(at + 1).starts_with(char::is_alphabetic) =>
            {
                scan.total += 1;
            }
            "&&" | "||" | "and" | "or" if !member => {
                if matches!(word, "and" | "or") && ext != "php" {
                    continue;
                }
                if scan.last_bool.as_deref() != Some(word) {
                    scan.total += 1;
                }
                scan.last_bool = Some(word.to_owned());
            }
            // a `? :` (szóközös Elvis) nem ternáris
            "?" if rules.ternary
                && token.spaced_before
                && token.spaced_after
                && text(at + 1) != ":" =>
            {
                scan.total += 1 + scan.depth();
                scan.last_bool = None;
            }
            // a Swift `guard … else` egy szerkezet, a Kotlin `else ->` egy `when`-kar
            "else" | "elseif"
                if !member
                    && text(at + 1) != "->"
                    && !scan.pending.last().is_some_and(|p| p.guard) =>
            {
                scan.total += 1;
                scan.wait(false, false);
            }
            "function" | "func" if !scan.stack.is_empty() => scan.wait(false, false),
            "fn" if ext == "rs" && !scan.stack.is_empty() => scan.wait(false, false),
            _ if !member && control(word, ext) && text(at + 1) != ":" => {
                if word == "while" && scan.skip_while {
                    scan.skip_while = false;
                    continue;
                }
                // `else if`: az `else` már számolt
                if !(word == "if" && prev == "else") {
                    scan.total += 1 + scan.depth();
                }
                scan.wait(matches!(word, "do" | "repeat"), word == "guard");
            }
            _ if word == name && text(at + 1) == "(" => {
                let own = matches!(prev, "->" | "?->" | "::" | ".")
                    && matches!(
                        at.checked_sub(2).map_or("", text),
                        "$this" | "this" | "self" | "static" | "Self"
                    );
                recursive |= !scan.stack.is_empty() && (own || !member);
            }
            _ => {}
        }
    }
    scan.total + usize::from(recursive)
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
        // if 1, && 1, foreach 2, belső if 3, elseif 1, else if 1, else 1
        assert_eq!(of("a.php", src, "a"), Some(10));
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
        // do 1, rekurzió 1; a `?:` nem számít
        assert_eq!(of("w.php", src, "walk"), Some(2));
        // más objektum azonos nevű metódusa nem rekurzió
        assert_eq!(
            of("w.php", "function walk($o) {\n  $o->walk();\n}", "walk"),
            Some(0)
        );
    }

    #[test]
    fn strings_comments_and_the_try_operator_are_skipped() {
        let src = "fn f(x: Option<u8>) -> Option<u8> {\n    // if a && b\n    let s = \"if || while\";\n    match x? {\n        1 => if true { None } else if false { None } else { x },\n        _ => x,\n    }\n}";
        // match 1, a karban lévő if 2, else if 1, else 1
        assert_eq!(of("f.rs", src, "f"), Some(5));
        assert_eq!(of("f.py", "def f():\n    pass", "f"), None);
    }

    #[test]
    fn a_flat_method_with_elvis_and_a_closure_stays_low() {
        // koel `FileScanner::scan` alakja: ternáris 1, if 1, else 1; a három `?:`, `throw_if`, closure nem számít
        let src = "public function scan(string|SplFileInfo $path, ?string $name = null): Info\n{\n    $file = $path instanceof SplFileInfo ? $path : new SplFileInfo($path);\n    if (Arr::get($raw, 'a')) {\n        $e = Arr::get($raw, 'e') ?: null;\n    } else {\n        $e = Arr::get($raw, 'e') ?: 'Empty file';\n    }\n    throw_if($e, X::create(...), $e);\n    return tap(Info::from($raw), function (Info $info) use ($path): void {\n        $info->lyrics = $info->lyrics ?: $this->read($path);\n    });\n}";
        assert_eq!(of("s.php", src, "scan"), Some(3));
    }

    #[test]
    fn try_adds_nothing_and_real_nesting_adds_up() {
        // koel `IndividualFileHandler::handle` alakja: három egymás utáni if, egy `&&`, catch
        let flat = "function handle($p, $c) {\n  try {\n    if ($this->unfinished($p)) { return 1; }\n    if (!$c->force && $this->mtime($p) === 2) { return 2; }\n    $s = $this->make($p);\n    if ($s) { $this->go($s); }\n    return 3;\n  } catch (Throwable $e) {\n    return 4;\n  }\n}";
        assert_eq!(of("h.php", flat, "handle"), Some(5));
        // ugyanez egymásba ágyazva: 1 + (2 + `&&` 1) + 3 + catch 1
        let nested = "function h($a, $b, $c) {\n  try {\n    if ($a) {\n      if ($b && $c) {\n        if ($c) { x(); }\n      }\n    }\n  } catch (E $e) {}\n}";
        assert_eq!(of("h.php", nested, "h"), Some(8));
        // try / catch / finally: if 1, catch 1, benne if 2, finally-ben if 1
        let finally = "function f($a) {\n  try { if ($a) {} } catch (E $e) { if ($a) {} } finally { if ($a) {} }\n}";
        assert_eq!(of("t.php", finally, "f"), Some(5));
    }

    #[test]
    fn closures_and_arrow_functions_deepen_nesting() {
        // koel `SongBuilder::accessible` alakja: külső if 1, a két closure mélyén lévő if 3
        let builder = "public function accessible(): self\n{\n    if (License::isCommunity()) { return $this; }\n    $this->leftJoin('p', function (J $j): void { $j->on('a'); });\n    return $this->where(function (self $q): void {\n        $q->orWhere(function (self $q2) {\n            if (!$this->user->public()) { return $q2; }\n            return $q2->where(function (self $q3): void {\n                $q3->whereHas('o', fn (B $o) => $o->where('id', 1));\n            });\n        });\n    });\n}";
        assert_eq!(of("b.php", builder, "accessible"), Some(4));
        // closure 1. szint, benne nyíl (2.): ternáris 3, majd if 2
        let arrow = "function f($q) {\n  return $q->where(function ($a) {\n    $a->map(fn ($b) => $b ? 1 : 2);\n    if ($a) {}\n  });\n}";
        assert_eq!(of("c.php", arrow, "f"), Some(5));
        // a feltételbe írt closure nem veszi el az `if` törzsét: 1 + 2
        let cond = "function f($x) {\n  if ($x->any(function ($a) { return $a; })) {\n    if ($x) {}\n  }\n}";
        assert_eq!(of("d.php", cond, "f"), Some(3));
    }

    #[test]
    fn else_if_chains_switches_and_operator_sequences() {
        // if 1, else if 1 (+ benne if 2), else if 1, else 1
        let chain =
            "function f(a) {\n  if (a) {} else if (a) { if (a) {} } else if (a) {} else {}\n}";
        assert_eq!(of("e.js", chain, "f"), Some(6));
        // switch 1, benne if 2, else 1
        let switch =
            "function f(a) {\n  switch (a) {\n    case 1: if (a) {} else {} break;\n  }\n}";
        assert_eq!(of("s.js", switch, "f"), Some(4));
        // `&& && ` 1; `&& ||` 2
        let ops = "function f(a, b, c) {\n  x(a && b && c);\n  if (a && b || c) {}\n}";
        assert_eq!(of("o.js", ops, "f"), Some(4));
        // csak a valódi ternáris
        let elvis = "function f($x) {\n  $a = $x ?: 1;\n  $b = $x ?? 2;\n  $c = $x ? 1 : 2;\n  $d = $x?->y;\n  throw_if($a, E::class);\n}";
        assert_eq!(of("v.php", elvis, "f"), Some(1));
    }

    #[test]
    fn script_rust_and_go_shapes() {
        // ternáris nyílban 2, if blokk-nyílban 2; `?.` / `??` nem számít
        let ts = "const f = (a) => {\n  return a?.b ?? a.map((x) => x ? 1 : 2).filter(y => { if (y) { return y; } });\n};";
        assert_eq!(of("f.ts", ts, "f"), Some(4));
        // if let 1, match 2, closure-beli if 2, else 1, `||` 1; a `?` és az üres `||` closure nem
        let rs = "fn f(v: Vec<u8>) -> Option<u8> {\n    let a = v.first()?;\n    if let Some(x) = g() {\n        match x { 1 => {} _ => {} }\n    }\n    v.iter().map(|x| { if *x > 0 { 1 } else { 0 } });\n    v.iter().any(|x| x > a || x == 0);\n    let h = || a;\n    Some(1)\n}";
        assert_eq!(of("f.rs", rs, "f"), Some(7));
        // for 1, benne if 2, `go func` closure-ben if 2
        let go = "func f() {\n\tfor i := 0; i < 3; i++ {\n\t\tif err := g(); err != nil {\n\t\t\treturn\n\t\t}\n\t}\n\tgo func() {\n\t\tif x {\n\t\t}\n\t}()\n}";
        assert_eq!(of("f.go", go, "f"), Some(5));
    }
}
