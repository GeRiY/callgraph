//! `constants`: top-level `UPPER_SNAKE` const, TS enum-tagok és a Vue emitek (`emit:<név>`).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use oxc_ast::ast::*;
use oxc_span::GetSpan;
use regex::Regex;

use super::analysis::{JsAnalysis, JsPass, PassContext};
use super::props::{container_name, key_name, macro_calls, options_object, src_of};
use crate::model::Constant;

static CALL_SIGNATURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\(\s*\w+\s*:\s*['"]([\w:.-]+)['"]"#).unwrap());
static NAMED_TUPLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)(?:^|[{;,])\s*['"]?([\w:.-]+)['"]?\s*:\s*\["#).unwrap());
static UPPER_SNAKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9_]+$").unwrap());

/// Függvény-, osztály-érték vagy függvény- / getter-tagú objektum: hívható, nem olvasott érték.
fn is_callable_value(e: &Expression<'_>) -> bool {
    let function_like = |e: &Expression<'_>| {
        matches!(
            e.get_inner_expression(),
            Expression::FunctionExpression(_)
                | Expression::ArrowFunctionExpression(_)
                | Expression::ClassExpression(_)
        )
    };
    match e.get_inner_expression() {
        Expression::ObjectExpression(o) => o.properties.iter().any(|p| {
            matches!(p, ObjectPropertyKind::ObjectProperty(p)
                if p.method
                    || matches!(p.kind, PropertyKind::Get | PropertyKind::Set)
                    || function_like(&p.value))
        }),
        other => function_like(other),
    }
}

/// Literál-szerű érték: szöveg / szám / logikai / `null` / sablon, tömb, objektum, `as const` / `satisfies`
/// burkolóval, `Object.freeze(<literál>)`, vagy literálok egy- / kétoperandusú kifejezése.
fn is_literalish(e: &Expression<'_>) -> bool {
    match e.get_inner_expression() {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::TemplateLiteral(_)
        | Expression::ArrayExpression(_)
        | Expression::ObjectExpression(_) => true,
        Expression::UnaryExpression(u) => is_literalish(&u.argument),
        Expression::BinaryExpression(b) => is_literalish(&b.left) && is_literalish(&b.right),
        Expression::CallExpression(c) => {
            matches!(c.callee.get_inner_expression(), Expression::StaticMemberExpression(m)
                if m.property.name.as_str() == "freeze"
                    && matches!(m.object.get_inner_expression(), Expression::Identifier(o) if o.name.as_str() == "Object"))
                && c.arguments
                    .first()
                    .and_then(Argument::as_expression)
                    .is_some_and(|a| is_literalish(a) && !is_callable_value(a))
        }
        _ => false,
    }
}

/// Konstans-e a deklaráció: az `UPPER_SNAKE` név mindig (kivéve a hívható értéket), a többi név csak `const`
/// literál-szerű értékkel. A definíció-lista és a használat-keresés (`const_fetch`) közös szabálya.
pub(super) fn is_constant_decl(name: &str, init: Option<&Expression<'_>>, is_const: bool) -> bool {
    if init.is_some_and(is_callable_value) {
        return false;
    }
    UPPER_SNAKE.is_match(name) || (is_const && init.is_some_and(is_literalish))
}

/// A `const` / `enum` / `defineEmits` / Options `emits:` gyűjtője.
pub struct ConstantsPass;

impl JsPass for ConstantsPass {
    fn run(&self, ctx: &PassContext<'_>, program: &Program<'_>, out: &mut JsAnalysis) {
        let container = container_name(ctx);
        for stmt in &program.body {
            let decl = match stmt {
                Statement::ExportDeclaration(e) => Some(&e.declaration),
                other => other.as_declaration(),
            };
            if let Some(decl) = decl {
                declaration(ctx, &container, decl, out);
            }
        }
        if let Some(options) = options_object(program) {
            for prop in &options.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = prop
                    && key_name(&p.key) == Some("emits")
                {
                    let names = emit_names(&p.value);
                    let line = ctx.lines.line_of(p.value.span().start as usize);
                    push_emits(&container, line, names, out);
                }
            }
        }
        for call in macro_calls(program, "defineEmits") {
            let arg = match call.arguments.first() {
                Some(Argument::SpreadElement(_)) | None => None,
                Some(a) => Some(a.to_expression()),
            };
            let type_src = call
                .type_arguments
                .as_ref()
                .map(|t| src_text(ctx.source, t.span));
            let mut names = arg.map(|e| emit_names(e)).unwrap_or_default();
            if let Some(src) = &type_src {
                names.extend(type_emit_names(src));
            }
            // típus-paraméteres alaknál (`defineEmits<{…}>()`) nincs argumentum: a hívás sora
            let line = arg.map_or_else(
                || ctx.lines.line_of(call.span.start as usize),
                |e| ctx.lines.line_of(e.span().start as usize),
            );
            push_emits(&container, line, names, out);
        }
        for call in macro_calls(program, "defineModel") {
            push_model(ctx, &container, call, out);
        }
        // `defineExpose({ a, b })` / Options `expose: ['a']`: what a parent reaches through a template ref
        let mut exposed = BTreeSet::new();
        for call in macro_calls(program, "defineExpose") {
            if let Some(Argument::ObjectExpression(obj)) = call.arguments.first() {
                exposed.extend(object_keys(obj));
            }
        }
        if !exposed.is_empty() {
            let line = ctx.lines.line_of(
                macro_calls(program, "defineExpose")
                    .first()
                    .map_or(0, |c| c.span.start as usize),
            );
            push_kind(&container, "expose", line, exposed, out);
        }
    }
}

/// `expose:<name>` constants: `defineExpose` keys.
fn push_kind(
    container: &str,
    kind: &str,
    line: u32,
    names: BTreeSet<String>,
    out: &mut JsAnalysis,
) {
    for name in names {
        out.builder.constant(Constant {
            js: true,
            container: Some(container.to_string()),
            kind: kind.into(),
            name: format!("{kind}:{name}"),
            line,
            value: None,
            visibility: None,
            caller: None,
            doc: None,
        });
    }
}

fn src_text(source: &str, span: oxc_span::Span) -> String {
    source
        .get(span.start as usize..span.end as usize)
        .unwrap_or("")
        .to_string()
}

/// A tömb / objektum alakú emit-lista nevei.
fn emit_names(expr: &Expression<'_>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    match expr {
        Expression::ArrayExpression(arr) => {
            for el in &arr.elements {
                if let ArrayExpressionElement::StringLiteral(s) = el
                    && let Some(v) = s.value.as_str()
                {
                    names.insert(v.to_string());
                }
            }
        }
        Expression::ObjectExpression(obj) => names = object_keys(obj),
        _ => {}
    }
    names
}

/// The static keys (`a`, `'b'`) of an object literal; a shorthand `{ a }` counts.
fn object_keys(obj: &ObjectExpression<'_>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for p in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = p
            && let Some(k) = key_name(&p.key)
        {
            names.insert(k.to_string());
        }
    }
    names
}

/// A TS típus-paraméter forrásából: hívás-szignatúra `(e: 'x'` és `'x': [` alak.
fn type_emit_names(src: &str) -> BTreeSet<String> {
    let calls = CALL_SIGNATURE.captures_iter(src);
    let tuples = NAMED_TUPLE.captures_iter(src);
    calls.chain(tuples).map(|c| c[1].to_string()).collect()
}

/// A `defineModel<T>('név', {…})` → `model:<név>` konstans (név nélkül `modelValue`), értéke a típus.
fn push_model(
    ctx: &PassContext<'_>,
    container: &str,
    call: &CallExpression<'_>,
    out: &mut JsAnalysis,
) {
    let (name, options) = match call.arguments.first() {
        Some(Argument::StringLiteral(s)) => match s.value.as_str() {
            Some(name) => (name.to_string(), call.arguments.get(1)),
            None => return,
        },
        Some(Argument::SpreadElement(_)) => return,
        first => ("modelValue".to_string(), first),
    };
    let required = matches!(options, Some(Argument::ObjectExpression(o)) if o.properties.iter().any(|p| {
        matches!(p, ObjectPropertyKind::ObjectProperty(p)
            if key_name(&p.key) == Some("required")
                && matches!(&p.value, Expression::BooleanLiteral(b) if b.value))
    }));
    let ty = call
        .type_arguments
        .as_ref()
        .and_then(|t| t.params.first())
        .map(|t| src_of(ctx.source, t.span(), 40))
        .unwrap_or_else(|| "mixed".into());
    out.builder.constant(Constant {
        js: true,
        container: Some(container.to_string()),
        kind: "model".into(),
        name: format!("model:{name}"),
        line: ctx.lines.line_of(call.span.start as usize),
        value: Some(if required {
            format!("{ty} [required]")
        } else {
            ty
        }),
        visibility: None,
        caller: None,
        doc: None,
    });
}

fn push_emits(container: &str, line: u32, names: BTreeSet<String>, out: &mut JsAnalysis) {
    for name in names {
        out.builder.constant(Constant {
            js: true,
            container: Some(container.to_string()),
            kind: "emit".into(),
            name: format!("emit:{name}"),
            line,
            value: None,
            visibility: None,
            caller: None,
            doc: None,
        });
    }
}

fn declaration(
    ctx: &PassContext<'_>,
    container: &str,
    decl: &Declaration<'_>,
    out: &mut JsAnalysis,
) {
    match decl {
        Declaration::VariableDeclaration(v) => {
            for d in &v.declarations {
                let BindingPattern::BindingIdentifier(id) = &d.id else {
                    continue;
                };
                if let Some(init) = &d.init
                    && is_constant_decl(
                        &id.name,
                        Some(init),
                        v.kind == VariableDeclarationKind::Const,
                    )
                {
                    let value = Some(src_of(ctx.source, init.span(), 80));
                    push(ctx, container, "const", &id.name, d.span.start, value, out);
                }
            }
        }
        Declaration::TSEnumDeclaration(e) => {
            for m in &e.body.members {
                let key = match &m.id {
                    TSEnumMemberName::Identifier(i) => i.name.as_str(),
                    TSEnumMemberName::String(s) => match s.value.as_str() {
                        Some(v) => v,
                        None => continue,
                    },
                    _ => continue,
                };
                let value = m
                    .initializer
                    .as_ref()
                    .map(|i| src_of(ctx.source, i.span(), 80));
                let name = format!("{}.{key}", e.id.name);
                push(ctx, container, "enum_case", &name, m.span.start, value, out);
            }
        }
        _ => {}
    }
}

fn push(
    ctx: &PassContext<'_>,
    container: &str,
    kind: &str,
    name: &str,
    offset: u32,
    value: Option<String>,
    out: &mut JsAnalysis,
) {
    out.builder.constant(Constant {
        js: true,
        container: Some(container.to_string()),
        kind: kind.into(),
        name: name.to_string(),
        line: ctx.lines.line_of(offset as usize),
        value,
        visibility: None,
        caller: None,
        doc: None,
    });
}

#[cfg(test)]
mod tests {
    use super::type_emit_names;

    #[test]
    fn typed_emits_single_line_tuple_form() {
        let n = type_emit_names("<{ login: []; save: [id: number] }>");
        assert_eq!(n.into_iter().collect::<Vec<_>>(), ["login", "save"]);
        let n = type_emit_names("<{ 'a:b': [], c: [x: string], }>");
        assert_eq!(n.into_iter().collect::<Vec<_>>(), ["a:b", "c"]);
    }
}
