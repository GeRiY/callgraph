//! PHP-attribútumok (`#[Test]`, `#[Dataset('x', limit: 3)]`): osztályokon, metódusokon / függvényeken, property-ken
//! (a promoted konstruktor-paraméterén is) és paramétereken. A szöveg szó szerinti, nincs kiértékelés; a név a
//! fájl `use`-jai és névtere szerint feloldva (`fqn`). Az `attributes` mezőt tölti.

use mago_span::HasSpan;
use mago_syntax::cst::Statement;
use mago_syntax::cst::cst::*;
use mago_syntax::cst::sequence::Sequence;

use super::FileVisitor;
use super::structure::{collect_use, ident};
use crate::lang::php::analysis::{AnalysisContext, NameResolver};
use crate::lang::php::parser::ParsedFile;
use crate::model::{AttrArg, AttrSite, Attribute, FileGraphBuilder};

/// Az `attributes` mezőt tölti (attribútum nélküli fájlnál semmit).
#[derive(Debug, Default, Clone, Copy)]
pub struct AttributesVisitor;

impl FileVisitor for AttributesVisitor {
    fn visit(
        &self,
        parsed: &ParsedFile<'_>,
        _ctx: &mut AnalysisContext,
        builder: &mut FileGraphBuilder,
    ) {
        let mut resolver = NameResolver::new(None);
        walk(parsed, &parsed.program.statements, &mut resolver, builder);
    }
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn walk(
    parsed: &ParsedFile<'_>,
    stmts: &Sequence<'_, Statement<'_>>,
    resolver: &mut NameResolver,
    b: &mut FileGraphBuilder,
) {
    for st in stmts.iter() {
        match st {
            Statement::Namespace(ns) => {
                let mut inner = NameResolver::new(ns.name.as_ref().map(ident));
                walk(parsed, ns.statements(), &mut inner, b);
            }
            Statement::Use(u) => collect_use(u, resolver, b),
            Statement::Class(c) => {
                let head = (&c.attribute_lists, c.name.value, c.span());
                class_like(parsed, resolver, head, &c.members, b);
            }
            Statement::Interface(i) => {
                let head = (&i.attribute_lists, i.name.value, i.span());
                class_like(parsed, resolver, head, &i.members, b);
            }
            Statement::Trait(t) => {
                let head = (&t.attribute_lists, t.name.value, t.span());
                class_like(parsed, resolver, head, &t.members, b);
            }
            Statement::Enum(e) => {
                let head = (&e.attribute_lists, e.name.value, e.span());
                class_like(parsed, resolver, head, &e.members, b);
            }
            Statement::Function(f) => {
                let (line, _) = parsed.lines_of(f);
                let name = lossy(f.name.value);
                site(
                    b,
                    "method",
                    None,
                    &name,
                    line,
                    None,
                    attrs(parsed, resolver, &f.attribute_lists),
                );
                params(parsed, resolver, None, &name, line, &f.parameter_list, b);
            }
            _ => {}
        }
    }
}

type Head<'a, 'arena> = (
    &'a Sequence<'arena, AttributeList<'arena>>,
    &'a [u8],
    mago_span::Span,
);

fn class_like(
    parsed: &ParsedFile<'_>,
    resolver: &NameResolver,
    (lists, name, span): Head<'_, '_>,
    members: &Sequence<'_, ClassLikeMember<'_>>,
    b: &mut FileGraphBuilder,
) {
    let class = lossy(name);
    let (line, _) = parsed.lines_of(&span);
    site(
        b,
        "class",
        None,
        &class,
        line,
        None,
        attrs(parsed, resolver, lists),
    );
    for m in members.iter() {
        match m {
            ClassLikeMember::Method(me) => {
                let (mline, _) = parsed.lines_of(me);
                let mname = lossy(me.name.value);
                let list = attrs(parsed, resolver, &me.attribute_lists);
                site(b, "method", Some(&class), &mname, mline, None, list);
                params(
                    parsed,
                    resolver,
                    Some(&class),
                    &mname,
                    mline,
                    &me.parameter_list,
                    b,
                );
                // promoted konstruktor-paraméter: property is
                for p in me.parameter_list.parameters.iter() {
                    if p.modifiers.is_empty() {
                        continue;
                    }
                    let (pline, _) = parsed.lines_of(p);
                    let list = attrs(parsed, resolver, &p.attribute_lists);
                    let pname = lossy(p.variable.name);
                    site(
                        b,
                        "property",
                        Some(&class),
                        pname.trim_start_matches('$'),
                        pline,
                        None,
                        list,
                    );
                }
            }
            ClassLikeMember::Property(p) => {
                let (lists, vars, span) = match p {
                    Property::Plain(pl) => (
                        &pl.attribute_lists,
                        pl.items
                            .iter()
                            .map(|i| match i {
                                PropertyItem::Abstract(a) => a.variable.name,
                                PropertyItem::Concrete(c) => c.variable.name,
                            })
                            .collect::<Vec<_>>(),
                        pl.span(),
                    ),
                    Property::Hooked(h) => (
                        &h.attribute_lists,
                        vec![match &h.item {
                            PropertyItem::Abstract(a) => a.variable.name,
                            PropertyItem::Concrete(c) => c.variable.name,
                        }],
                        h.span(),
                    ),
                };
                let (pline, _) = parsed.lines_of(&span);
                for v in vars {
                    let list = attrs(parsed, resolver, lists);
                    site(
                        b,
                        "property",
                        Some(&class),
                        lossy(v).trim_start_matches('$'),
                        pline,
                        None,
                        list,
                    );
                }
            }
            _ => {}
        }
    }
}

/// A paraméterek attribútumai (a tartalmazó metódus / függvény nevén és során).
fn params(
    parsed: &ParsedFile<'_>,
    resolver: &NameResolver,
    container: Option<&str>,
    name: &str,
    line: u32,
    list: &FunctionLikeParameterList<'_>,
    b: &mut FileGraphBuilder,
) {
    for p in list.parameters.iter() {
        let var = lossy(p.variable.name);
        let found = attrs(parsed, resolver, &p.attribute_lists);
        site(b, "param", container, name, line, Some(var), found);
    }
}

fn site(
    b: &mut FileGraphBuilder,
    kind: &str,
    container: Option<&str>,
    name: &str,
    line: u32,
    param: Option<String>,
    attributes: Vec<Attribute>,
) {
    if attributes.is_empty() {
        return;
    }
    b.attribute_site(AttrSite {
        kind: kind.to_string(),
        container: container.map(str::to_string),
        name: name.to_string(),
        line,
        param,
        attributes,
    });
}

fn attrs(
    parsed: &ParsedFile<'_>,
    resolver: &NameResolver,
    lists: &Sequence<'_, AttributeList<'_>>,
) -> Vec<Attribute> {
    let mut out = Vec::new();
    for l in lists.iter() {
        let span = l.span();
        let text = parsed.text(span);
        let base = parsed.line_of(span.start.offset);
        parse_list(&text, base, &|raw| resolve(resolver, raw), &mut out);
    }
    out
}

/// A név feloldása: `\A\B` → `A\B`; `A\B` az `A` importja / névtere szerint; `A` import vagy névtér + név.
fn resolve(resolver: &NameResolver, raw: &str) -> String {
    if let Some(full) = raw.strip_prefix('\\') {
        return full.to_string();
    }
    match raw.split_once('\\') {
        Some((first, rest)) => format!("{}\\{rest}", resolver.resolve_class(first)),
        None => resolver.resolve_class(raw),
    }
}

/// Vesszők mentén szétvág zárójel- és idézőjel-mélység nélkül: `(kezdő bájt, szöveg)` (a szöveg nincs vágva).
fn split_top(s: &str) -> Vec<(usize, &str)> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, 0usize);
    let mut quote: Option<char> = None;
    let mut chars = s.char_indices();
    while let Some((i, ch)) = chars.next() {
        match quote {
            Some(q) => {
                if ch == '\\' {
                    chars.next();
                } else if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '\'' | '"' => quote = Some(ch),
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    out.push((start, &s[start..i]));
                    start = i + 1;
                }
                _ => {}
            },
        }
    }
    out.push((start, &s[start..]));
    out
}

/// Egy `#[A, B(x, n: 1)]` lista attribútumai; `base_line` a lista első sora.
fn parse_list(
    text: &str,
    base_line: u32,
    resolve: &dyn Fn(&str) -> String,
    out: &mut Vec<Attribute>,
) {
    let inner = text.trim();
    let inner = inner.strip_prefix("#[").unwrap_or(inner);
    let inner = inner.strip_suffix(']').unwrap_or(inner);
    let shift = inner.as_ptr() as usize - text.as_ptr() as usize;
    for (offset, piece) in split_top(inner) {
        let item = piece.trim();
        if item.is_empty() {
            continue;
        }
        let lead = piece.len() - piece.trim_start().len();
        let at = (shift + offset + lead).min(text.len());
        let line = base_line + text[..at].matches('\n').count() as u32;
        let end = item
            .find(|c: char| c == '(' || c.is_whitespace())
            .unwrap_or(item.len());
        let name = &item[..end];
        let rest = item[end..].trim();
        let args = match (rest.strip_prefix('('), rest.ends_with(')')) {
            (Some(body), true) => split_top(&body[..body.len() - 1])
                .into_iter()
                .map(|(_, a)| a.trim())
                .filter(|a| !a.is_empty())
                .map(arg)
                .collect(),
            _ => Vec::new(),
        };
        out.push(Attribute {
            name: name.to_string(),
            fqn: resolve(name),
            args,
            line,
        });
    }
}

/// Egy argumentum: `név: érték` (a `::` nem név-elválasztó) vagy sima érték.
fn arg(piece: &str) -> AttrArg {
    let ident_len = piece
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(piece.len());
    if ident_len > 0 && !piece.starts_with(|c: char| c.is_ascii_digit()) {
        let rest = piece[ident_len..].trim_start();
        if let Some(value) = rest.strip_prefix(':').filter(|_| !rest.starts_with("::")) {
            return AttrArg {
                name: Some(piece[..ident_len].to_string()),
                value: value.trim().to_string(),
            };
        }
    }
    AttrArg {
        name: None,
        value: piece.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use crate::lang::php::PhpBackend;
    use crate::model::{FileGraph, is_test_attribute};

    const SRC: &str = "<?php\nnamespace App\\Tests;\nuse Kaly\\Attributes\\Test;\nuse Kaly\\Attributes\\Dataset;\n#[\\Attribute] final class Marker {}\n#[Group('booking'), Covers(AppointmentService::class)]\nfinal class AppointmentTest {\n    #[Inject] private AppointmentService $service;\n    #[Test]\n    #[Dataset('appointments', limit: 3)]\n    public function cancellation(#[FromContainer] AppointmentService $service, #[Env('TZ')] string $tz = 'UTC'): void {}\n}\n";

    fn graph(src: &str) -> FileGraph {
        PhpBackend::with_defaults()
            .analyze_source("tests/AppointmentTest.php", src.as_bytes())
            .graph
    }

    fn class_line(g: &FileGraph, name: &str) -> u32 {
        g.containers.iter().find(|c| c.name == name).unwrap().line
    }

    #[test]
    fn collects_class_method_property_and_parameter_attributes() {
        let g = graph(SRC);
        let marker = g.attributes_of("class", None, "Marker", class_line(&g, "Marker"));
        assert_eq!(
            (marker[0].name.as_str(), marker[0].fqn.as_str()),
            ("\\Attribute", "Attribute")
        );
        // csoportos lista, `::class` argumentum, névtér szerinti feloldás (nincs import)
        let class = g.attributes_of(
            "class",
            None,
            "AppointmentTest",
            class_line(&g, "AppointmentTest"),
        );
        assert_eq!(class.len(), 2);
        assert_eq!(class[0].fqn, "App\\Tests\\Group");
        assert_eq!(class[1].args[0].value, "AppointmentService::class");
        assert_eq!(class[1].line, 6);
        // property
        let line = g
            .properties
            .iter()
            .find(|p| p.name == "service")
            .unwrap()
            .line;
        let prop = g.attributes_of("property", Some("AppointmentTest"), "service", line);
        assert_eq!(prop[0].fqn, "App\\Tests\\Inject");
        // metódus: importált nevek, név szerinti argumentum
        let method = g.methods.iter().find(|m| m.name == "cancellation").unwrap();
        let attrs = g.attributes_of(
            "method",
            Some("AppointmentTest"),
            "cancellation",
            method.line,
        );
        assert_eq!(attrs.len(), 2);
        assert!(is_test_attribute(&attrs[0]));
        assert_eq!(attrs[0].fqn, "Kaly\\Attributes\\Test");
        assert_eq!(attrs[1].fqn, "Kaly\\Attributes\\Dataset");
        assert_eq!(attrs[1].args[0].name, None);
        assert_eq!(attrs[1].args[0].value, "'appointments'");
        assert_eq!(attrs[1].args[1].name.as_deref(), Some("limit"));
        assert_eq!(attrs[1].args[1].value, "3");
        // paraméterek
        let params = g.param_attributes_of(Some("AppointmentTest"), "cancellation", method.line);
        assert_eq!(params.len(), 2);
        assert_eq!(params[0].param, "$service");
        assert_eq!(params[1].attributes[0].args[0].value, "'TZ'");
    }

    #[test]
    fn promoted_property_and_plain_function_attributes() {
        let src = "<?php\nuse A\\Col;\nclass P {\n  public function __construct(#[Col('x')] private int $id) {}\n}\n#[Col] function f() {}\n";
        let g = graph(src);
        let line = g.properties.iter().find(|p| p.name == "id").unwrap().line;
        assert_eq!(
            g.attributes_of("property", Some("P"), "id", line)[0].fqn,
            "A\\Col"
        );
        let line = g.methods.iter().find(|m| m.name == "f").unwrap().line;
        assert_eq!(g.attributes_of("method", None, "f", line)[0].name, "Col");
    }

    #[test]
    fn a_file_without_attributes_has_no_sites() {
        assert!(
            graph("<?php\nclass A { public function f() {} }\n")
                .attributes
                .is_empty()
        );
    }
}
