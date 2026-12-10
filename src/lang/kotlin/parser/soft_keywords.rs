//! Módosító kulcsszavak azonosítóként (`var open = false`, `fun open()`, `open = true`): a tree-sitter-kotlin-ng
//! ezeket (open, private, override, suspend, …) csak módosítóként ismeri, így a fájl szétesik. A Kotlinban ezek
//! puha kulcsszavak, azonosítónak is jók. Megoldás: hibás fánál a forrás egy *azonos hosszú* maszkolt másolatát is
//! parse-oljuk, amelyben az azonosítóként használt előfordulás első betűje `_` (`open` → `_pen`); a bájt-pozíciók
//! nem változnak, ezért a node-ok szövege az eredeti forrásból jön (`open`). A grammar által már kezelt puha
//! kulcsszavak (data, value, get, set, …) nincsenek a listán.

/// A grammarban csak módosítóként létező, de Kotlinban azonosítónak is használható szavak.
const MODIFIER_WORDS: &[&str] = &[
    "open",
    "sealed",
    "override",
    "private",
    "internal",
    "public",
    "protected",
    "abstract",
    "final",
    "lateinit",
    "inline",
    "infix",
    "suspend",
    "tailrec",
    "external",
    "crossinline",
    "noinline",
    "vararg",
    "dynamic",
];

/// Előző szó, amely után a szó biztosan azonosító (`var open`, `fun open`, `return open`).
const PREV_WORDS: &[&str] = &[
    "val", "var", "fun", "return", "in", "is", "as", "else", "throw",
];

/// Következő szó, amely előtt a szó azonosító (`open else …`, `open in xs`, `open by …`).
const NEXT_WORDS: &[&str] = &["else", "in", "is", "as", "by", "to", "until", "and", "or"];

/// Következő szó, amely előtt a szó módosító (`private constructor`, `open override fun`).
const DECL_WORDS: &[&str] = &[
    "fun",
    "val",
    "var",
    "class",
    "interface",
    "object",
    "constructor",
    "typealias",
    "enum",
    "data",
    "companion",
    "inner",
    "value",
    "annotation",
    "const",
    "operator",
    "init",
    "get",
    "set",
    "import",
    "package",
];

/// Előző karakter, amely után módosító nem állhat (`x.open`, `a = open`, `!open`, `xs[open]`).
const STRONG_PREV: &[u8] = b".=!&|+-*/%?[";

/// A maszkolt forrás, ha volt azonosítóként használt módosító-szó; különben `None`.
pub(crate) fn mask_modifier_identifiers(source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    while i < bytes.len() {
        if !is_ident(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_ident(bytes[i]) {
            i += 1;
        }
        let word = &source[start..i];
        if MODIFIER_WORDS.contains(&word) && used_as_identifier(bytes, start, i, word) {
            out.get_or_insert_with(|| bytes.to_vec())[start] = b'_';
        }
    }
    // Csak ASCII betűt cseréltünk ASCII `_`-ra, így érvényes UTF-8 marad.
    out.and_then(|v| String::from_utf8(v).ok())
}

/// Azonosító-karakter (a nem-ASCII bájt is, hogy egy unicode-szót ne vágjunk szét).
fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// A `start..end` szó azonosítóként áll-e (és nem módosítóként) a környezete alapján.
fn used_as_identifier(bytes: &[u8], start: usize, end: usize, word: &str) -> bool {
    let (prev_word, prev_char) = previous_token(bytes, start);
    if matches!(prev_char, Some(b'@' | b'`')) {
        return false;
    }
    if prev_word.is_some_and(|w| PREV_WORDS.contains(&w))
        || prev_char.is_some_and(|c| STRONG_PREV.contains(&c))
    {
        return true;
    }
    let mut k = end;
    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
        k += 1;
    }
    let Some(&next) = bytes.get(k) else {
        return true;
    };
    let next_word = is_ident(next).then(|| word_at(bytes, k));
    if next_word.is_some_and(|w| DECL_WORDS.contains(&w) || MODIFIER_WORDS.contains(&w)) {
        return false;
    }
    // `suspend () -> Unit`: függvénytípus-módosító.
    if next == b'(' && word == "suspend" {
        return false;
    }
    // `fun <T> open()`, `x: dynamic`.
    if matches!(prev_char, Some(b'>' | b':')) {
        return true;
    }
    match next_word {
        Some(w) => NEXT_WORDS.contains(&w),
        None => !matches!(next, b'@' | b'`'),
    }
}

/// Az előző nem-üres token: egy szó vagy egy karakter.
fn previous_token(bytes: &[u8], start: usize) -> (Option<&str>, Option<u8>) {
    let mut p = start;
    while p > 0 && bytes[p - 1].is_ascii_whitespace() {
        p -= 1;
    }
    if p == 0 {
        return (None, None);
    }
    let last = bytes[p - 1];
    if !is_ident(last) {
        return (None, Some(last));
    }
    let mut q = p;
    while q > 0 && is_ident(bytes[q - 1]) {
        q -= 1;
    }
    (std::str::from_utf8(&bytes[q..p]).ok(), None)
}

/// A `k`-n kezdődő szó.
fn word_at(bytes: &[u8], k: usize) -> &str {
    let mut m = k;
    while m < bytes.len() && is_ident(bytes[m]) {
        m += 1;
    }
    std::str::from_utf8(&bytes[k..m]).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(src: &str) -> String {
        mask_modifier_identifiers(src).unwrap_or_else(|| src.to_owned())
    }

    #[test]
    fn identifiers_are_masked_with_same_length() {
        let src = "fun a() { var open = false; open = true; x.private(); y(final = 1) }";
        let out = masked(src);
        assert_eq!(out.len(), src.len());
        assert_eq!(
            out,
            "fun a() { var _pen = false; _pen = true; x._rivate(); y(_inal = 1) }"
        );
    }

    #[test]
    fn modifiers_are_kept() {
        let src = "open class A<T> private constructor(private val x: Int) {\n  \
                   open override fun f(block: suspend () -> Unit) {}\n  \
                   @Composable\n  private fun g() {}\n  protected abstract val h: Int\n}\n\
                   inline fun <reified T> k(crossinline f: () -> Unit, vararg xs: Int) {}\n";
        assert!(mask_modifier_identifiers(src).is_none(), "{}", masked(src));
    }

    #[test]
    fn delegated_and_destructured_locals() {
        assert_eq!(
            masked("var open by remember { mutableStateOf(false) }"),
            "var _pen by remember { mutableStateOf(false) }"
        );
        assert_eq!(masked("val (public, b) = p"), "val (_ublic, b) = p");
        assert_eq!(masked("xs.forEach { open -> }"), "xs.forEach { _pen -> }");
        assert_eq!(masked("if (open) a() else b()"), "if (_pen) a() else b()");
    }
}
