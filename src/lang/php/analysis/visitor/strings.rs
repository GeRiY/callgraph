//! String-literálok (`strings`) összegyűjtése.

use mago_syntax::{cst, walker};

use super::FileVisitor;
use crate::lang::php::analysis::AnalysisContext;
use crate::lang::php::parser::ParsedFile;
use crate::model::{FileGraphBuilder, StringLit};

#[derive(Debug, Default, Clone, Copy)]
pub struct StringsVisitor;

#[derive(Default)]
struct State {
    container: Option<String>,
    caller: Option<String>,
    snapshots: Vec<(Option<String>, Option<String>)>,
    strings: Vec<StringLit>,
    closure_depth: usize,
}

struct Collector<'a> {
    parsed: &'a ParsedFile<'a>,
}

impl<'a, 'arena> walker::Walker<'a, 'arena, State> for Collector<'a> {
    fn walk_in_instantiation(&self, node: &cst::Instantiation<'arena>, state: &mut State) {
        if matches!(node.class, cst::Expression::AnonymousClass(_)) {
            state.container = None;
            state.caller = None;
        }
    }

    fn walk_in_class(&self, node: &cst::Class<'arena>, state: &mut State) {
        enter_container(state, String::from_utf8_lossy(node.name.value).into_owned());
    }
    fn walk_out_class(&self, _: &cst::Class<'arena>, state: &mut State) {
        restore(state);
    }
    fn walk_in_interface(&self, node: &cst::Interface<'arena>, state: &mut State) {
        enter_container(state, String::from_utf8_lossy(node.name.value).into_owned());
    }
    fn walk_out_interface(&self, _: &cst::Interface<'arena>, state: &mut State) {
        restore(state);
    }
    fn walk_in_trait(&self, node: &cst::Trait<'arena>, state: &mut State) {
        enter_container(state, String::from_utf8_lossy(node.name.value).into_owned());
    }
    fn walk_out_trait(&self, _: &cst::Trait<'arena>, state: &mut State) {
        restore(state);
    }
    fn walk_in_enum(&self, node: &cst::Enum<'arena>, state: &mut State) {
        enter_container(state, String::from_utf8_lossy(node.name.value).into_owned());
    }
    fn walk_out_enum(&self, _: &cst::Enum<'arena>, state: &mut State) {
        restore(state);
    }
    fn walk_in_anonymous_class(&self, _: &cst::AnonymousClass<'arena>, state: &mut State) {
        enter_container(state, "<anonymous>".into());
    }
    fn walk_out_anonymous_class(&self, _: &cst::AnonymousClass<'arena>, state: &mut State) {
        restore(state);
        state.container = None;
        state.caller = None;
    }
    fn walk_in_method(&self, node: &cst::Method<'arena>, state: &mut State) {
        state
            .snapshots
            .push((state.container.clone(), state.caller.take()));
        let name = String::from_utf8_lossy(node.name.value);
        state.caller = Some(if state.container.as_deref() == Some("<anonymous>") {
            caller_name(&name, state.closure_depth)
        } else {
            name.into_owned()
        });
    }
    fn walk_out_method(&self, _: &cst::Method<'arena>, state: &mut State) {
        restore(state);
    }
    fn walk_in_function(&self, node: &cst::Function<'arena>, state: &mut State) {
        state
            .snapshots
            .push((state.container.clone(), state.caller.take()));
        state.caller = Some(String::from_utf8_lossy(node.name.value).into_owned());
    }
    fn walk_out_function(&self, _: &cst::Function<'arena>, state: &mut State) {
        restore(state);
    }
    fn walk_in_closure(&self, _: &cst::Closure<'arena>, state: &mut State) {
        state
            .snapshots
            .push((state.container.clone(), state.caller.clone()));
        state.closure_depth += 1;
        if state.container.as_deref() == Some("<anonymous>")
            && let Some(caller) = state.caller.clone()
            && !caller.contains(".<closure>")
        {
            state.caller = Some(caller_name(&caller, state.closure_depth));
        }
    }
    fn walk_out_closure(&self, _: &cst::Closure<'arena>, state: &mut State) {
        state.closure_depth = state.closure_depth.saturating_sub(1);
        restore(state);
    }
    fn walk_in_arrow_function(&self, _: &cst::ArrowFunction<'arena>, state: &mut State) {
        state
            .snapshots
            .push((state.container.clone(), state.caller.clone()));
        state.closure_depth += 1;
        if state.container.as_deref() == Some("<anonymous>")
            && let Some(caller) = state.caller.clone()
            && !caller.contains(".<closure>")
        {
            state.caller = Some(caller_name(&caller, state.closure_depth));
        }
    }
    fn walk_out_arrow_function(&self, _: &cst::ArrowFunction<'arena>, state: &mut State) {
        state.closure_depth = state.closure_depth.saturating_sub(1);
        restore(state);
    }
    fn walk_in_literal_string(&self, node: &cst::LiteralString<'arena>, state: &mut State) {
        add(self.parsed, node.value.or(Some(node.raw)), node, state);
    }
    fn walk_in_document_string(&self, node: &cst::DocumentString<'arena>, state: &mut State) {
        let mut value = Vec::new();
        for part in &node.parts {
            if let cst::StringPart::Literal(part) = part {
                value.extend_from_slice(part.value.unwrap_or(part.raw));
            }
        }
        add(self.parsed, Some(&value), node, state);
        bare_keys(self.parsed, node.parts.iter(), state);
    }
    /// Az interpolált `"Rendelés: $id {$x}"`: a nyers forrásszöveg az idézőjelek nélkül (a `$id` és a `{$x}` úgy,
    /// ahogy le van írva, így `--strings 'Rendelés: $id'` is megtalálja); a változók nélküli alakra is illeszt a kereső.
    fn walk_in_interpolated_string(
        &self,
        node: &cst::InterpolatedString<'arena>,
        state: &mut State,
    ) {
        let raw = self.parsed.text_of(node).and_then(|text| {
            let quoted =
                text.len() >= 2 && matches!(text[0], b'"' | b'`') && text.last() == text.first();
            quoted.then(|| &text[1..text.len() - 1])
        });
        if let Some(raw) = raw {
            add(self.parsed, Some(raw), node, state);
        } else {
            // nem idézőjeles forrás (nem várt alak): a literál részek összefűzve, mint korábban
            let mut value: Vec<u8> = Vec::new();
            for part in &node.parts {
                if let cst::StringPart::Literal(part) = part {
                    value.extend_from_slice(part.value.unwrap_or(part.raw));
                }
            }
            add(self.parsed, Some(&value), node, state);
        }
        bare_keys(self.parsed, node.parts.iter(), state);
    }
    /// A `<?php ?>` körüli (nyers) HTML: a látható szövegek a PHP-fájl valódi sorszámával.
    fn walk_in_inline(&self, node: &cst::Inline<'arena>, state: &mut State) {
        if !node.kind.is_text() {
            return;
        }
        let text = String::from_utf8_lossy(node.value);
        let first = self.parsed.line_of(node.span.start.offset);
        for t in crate::lang::html::scanner::scan(&text).texts {
            if t.value.chars().count() < 3 {
                continue;
            }
            let newlines = text
                .get(..t.start)
                .map_or(0, |head| head.bytes().filter(|&b| b == b'\n').count());
            push_kind(state, t.value, first + newlines as u32, true);
        }
    }
}

/// A `"$row[status]"` csupasz kulcsa (a parser `Identifier::Local`-ként adja): kereshető literál.
fn bare_keys<'p, 'arena: 'p>(
    parsed: &ParsedFile<'_>,
    parts: impl Iterator<Item = &'p cst::StringPart<'arena>>,
    state: &mut State,
) {
    for part in parts {
        let cst::StringPart::Expression(expr) = part else {
            continue;
        };
        if let cst::Expression::ArrayAccess(access) = expr
            && let cst::Expression::Identifier(cst::Identifier::Local(key)) = access.index
        {
            add(parsed, Some(key.value), access.index, state);
        }
    }
}

fn enter_container(state: &mut State, name: String) {
    state
        .snapshots
        .push((state.container.take(), state.caller.take()));
    state.container = Some(name);
}

fn restore(state: &mut State) {
    if let Some((container, caller)) = state.snapshots.pop() {
        if state.container.is_some() {
            state.container = container;
        }
        state.caller = caller;
    }
}

fn add(
    parsed: &ParsedFile<'_>,
    value: Option<&[u8]>,
    node: &impl mago_span::HasSpan,
    state: &mut State,
) {
    let Some(value) = value else { return };
    let value = String::from_utf8_lossy(value).into_owned();
    // a rövid literálok zaj; a két betűs azonosító-szerű kulcs (`'id'`, `'no'`) viszont kereshető marad
    let short_key = value.len() == 2
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if value.chars().count() < 3 && !short_key {
        return;
    }
    push(state, value, parsed.lines_of(node).0);
}

/// Egy (már szűrt) érték felvétele a megadott sorral; 120 karakternél csonkít.
fn push(state: &mut State, value: String, line: u32) {
    push_kind(state, value, line, false);
}

/// Mint a `push`; `inline`: a `<?php ?>` körüli HTML szövege.
fn push_kind(state: &mut State, value: String, line: u32, inline: bool) {
    let truncated = value.chars().count() > 120;
    let mut value: String = value.chars().take(120).collect();
    if truncated {
        value.push('…');
    }
    state.strings.push(StringLit {
        inline,
        container: state.container.clone(),
        caller: Some(state.caller.as_deref().unwrap_or("__top__").to_string()),
        line,
        value,
        end_line: None,
    });
}

fn caller_name(base: &str, depth: usize) -> String {
    if depth == 0 {
        base.to_string()
    } else {
        format!("{base}.<closure>{depth}")
    }
}

impl FileVisitor for StringsVisitor {
    fn visit(
        &self,
        parsed: &ParsedFile<'_>,
        _ctx: &mut AnalysisContext,
        builder: &mut FileGraphBuilder,
    ) {
        let mut state = State::default();
        let collector = Collector { parsed };
        walker::walk_program(&collector, parsed.program, &mut state);
        for string in state.strings {
            builder.string(string);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::lang::php::PhpBackend;
    use crate::model::{FileGraph, StringLit};

    fn graph(src: &str) -> FileGraph {
        PhpBackend::with_defaults()
            .analyze_source("v.php", src.as_bytes())
            .graph
    }

    fn find<'g>(g: &'g FileGraph, value: &str) -> Option<&'g StringLit> {
        g.strings.iter().find(|s| s.value == value)
    }

    #[test]
    fn interpolated_string_literal_parts_are_one_value() {
        let g = graph("<?php\n\n$a = \"Order $id not found\";\n$b = \"Állapot: {$x->y}\";\n");
        // a tárolt érték a nyers forrás az idézőjelek nélkül: a változók a helyükön maradnak
        let a = find(&g, "Order $id not found").expect("interpolated");
        assert_eq!(a.line, 3);
        assert_eq!(a.caller.as_deref(), Some("__top__"));
        assert_eq!(find(&g, "Állapot: {$x->y}").expect("braced").line, 4);
    }

    #[test]
    fn bare_array_key_in_interpolation_is_a_string() {
        let g = graph(
            "<?php\nfunction f($row) {\n  return \"Rendelés: $row[status] és $row[id]\";\n}\n",
        );
        let s = find(&g, "status").expect("bare key");
        assert_eq!((s.line, s.caller.as_deref()), (3, Some("f")));
        assert!(find(&g, "id").is_some());
    }

    #[test]
    fn inline_html_text_gets_php_file_lines() {
        let g = graph(
            "<h1>Rendelések</h1>\n<?php foreach ($rows as $row): ?>\n<tr>\n  <td title=\"Cím szöveg\">Szállítási cím</td>\n</tr>\n<?php endforeach; ?>\n",
        );
        assert_eq!(find(&g, "Rendelések").expect("h1").line, 1);
        assert_eq!(find(&g, "Cím szöveg").expect("attr").line, 4);
        let s = find(&g, "Szállítási cím").expect("td");
        assert_eq!((s.line, s.caller.as_deref()), (4, Some("__top__")));
    }

    #[test]
    fn inline_html_fragment_cut_by_echo_tag_does_not_panic() {
        // a nyitó tag a `<?=` előtt megszakad, a vége nem zárt
        let g = graph(
            "<table>\n<td class=\"x\"><?= $a ?></td>\n<p>Látható szöveg</p>\n<td class=\"nincs lezárva <?= $b ?>\n<span title=\"cím",
        );
        assert_eq!(find(&g, "Látható szöveg").expect("text").line, 3);
    }

    #[test]
    fn inline_html_inside_a_function_uses_its_name() {
        let g = graph("<?php\nfunction view() {\n?>\n<p>Függvényen belül</p>\n<?php\n}\n");
        let s = find(&g, "Függvényen belül").expect("text");
        assert_eq!((s.line, s.caller.as_deref()), (4, Some("view")));
    }
}
