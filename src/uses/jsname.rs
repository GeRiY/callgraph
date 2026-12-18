//! A `uses` JS / TS / Vue forrása csupasz névhez (`BarSamples`): függvény / osztály / konstans deklaráció (`def`), `import`,
//! hívás (`call`), `new`, olvasás (`read`) és komponens-tag JSX-ben / Vue template-ben (`tpl`). A tulajdonság-érintéseket
//! (`x.név`, kulcs) a `Touch` adja; ez a bejáró az azonosító-hivatkozásokat.

use std::collections::HashSet;

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::Kind;
use super::js::key_name;
use super::other::{Event, Recv};
use crate::lang::js::{LineIndex, Sfc};

/// A csupasz név érintései egy script-blokkban.
pub(super) struct Idents<'c> {
    name: &'c str,
    source: &'c str,
    lines: &'c LineIndex,
    funcs: Vec<String>,
    /// A már kezelt azonosító-hivatkozások kezdő offsetjei (hívás, `new`, JSX-tag): az olvasás nem számolja újra.
    handled: HashSet<u32>,
    pub events: Vec<Event>,
}

impl<'c> Idents<'c> {
    pub fn new(name: &'c str, source: &'c str, lines: &'c LineIndex) -> Self {
        Self {
            name,
            source,
            lines,
            funcs: Vec::new(),
            handled: HashSet::new(),
            events: Vec::new(),
        }
    }

    fn push(&mut self, kind: Kind, offset: u32, text: String) {
        self.events.push(Event {
            kind,
            line: self.lines.line_of(offset as usize),
            text,
            recv: Recv::Unknown,
        });
    }

    /// A környezet: a legbelső nevesített függvény.
    fn here(&self) -> String {
        self.funcs.last().cloned().unwrap_or_default()
    }
}

impl<'a> Visit<'a> for Idents<'_> {
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        let named = it.id.as_ref().map(|id| id.name.to_string());
        if let Some(id) = &it.id
            && id.name.as_str() == self.name
        {
            self.push(Kind::Def, id.span.start, "function".to_owned());
        }
        let pushed = named.is_some();
        self.funcs.extend(named);
        walk::walk_function(self, it, flags);
        if pushed {
            self.funcs.pop();
        }
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        if let Some(id) = &it.id
            && id.name.as_str() == self.name
        {
            self.push(Kind::Def, id.span.start, "class".to_owned());
        }
        walk::walk_class(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let mut pushed = false;
        if let BindingPattern::BindingIdentifier(id) = &it.id {
            let function = matches!(
                &it.init,
                Some(Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
            );
            if id.name.as_str() == self.name {
                let what = if function { "function" } else { "const" };
                self.push(Kind::Def, id.span.start, what.to_owned());
            }
            if function {
                self.funcs.push(id.name.to_string());
                pushed = true;
            }
        }
        walk::walk_variable_declarator(self, it);
        if pushed {
            self.funcs.pop();
        }
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        for specifier in it.specifiers.iter().flatten() {
            let local = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(s) => &s.local,
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => &s.local,
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => &s.local,
            };
            if local.name.as_str() == self.name {
                let from = it.source.value.display().to_string();
                self.push(Kind::Import, it.span.start, format!("from '{from}'"));
            }
        }
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        // `components: { Card }` / `{ Card: Card }`: komponens-regisztráció
        if !it.computed
            && key_name(&it.key).as_deref() == Some("components")
            && let Expression::ObjectExpression(object) = &it.value
        {
            for kind in &object.properties {
                let ObjectPropertyKind::ObjectProperty(p) = kind else {
                    continue;
                };
                let value = match &p.value {
                    Expression::Identifier(id) if id.name.as_str() == self.name => {
                        Some(id.span.start)
                    }
                    _ => None,
                };
                if let Some(start) = value {
                    self.handled.insert(start);
                }
                if value.is_some()
                    || (!p.computed && key_name(&p.key).as_deref() == Some(self.name))
                {
                    self.push(Kind::Register, p.span.start, "components".to_owned());
                }
            }
        }
        walk::walk_object_property(self, it);
    }
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // `app.component('Card', Card)`: komponens-regisztráció
        if let Expression::StaticMemberExpression(m) = it.callee.without_parentheses()
            && m.property.name.as_str() == "component"
        {
            let named = matches!(
                it.arguments.first().and_then(|a| a.as_expression()),
                Some(Expression::StringLiteral(s)) if s.value.display().to_string() == self.name
            );
            let value = match it.arguments.get(1).and_then(|a| a.as_expression()) {
                Some(Expression::Identifier(id)) if id.name.as_str() == self.name => {
                    Some(id.span.start)
                }
                _ => None,
            };
            if let Some(start) = value {
                self.handled.insert(start);
            }
            if named || value.is_some() {
                self.push(Kind::Register, it.span.start, "component()".to_owned());
            }
        }
        if let Expression::Identifier(id) = it.callee.without_parentheses()
            && id.name.as_str() == self.name
        {
            let here = self.here();
            self.push(Kind::Call, id.span.start, here);
            self.handled.insert(id.span.start);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if let Expression::Identifier(id) = it.callee.without_parentheses()
            && id.name.as_str() == self.name
        {
            let here = self.here();
            self.push(Kind::New, id.span.start, here);
            self.handled.insert(id.span.start);
        }
        walk::walk_new_expression(self, it);
    }

    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        let span = it.name.span();
        let tag = self
            .source
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default();
        if tag == self.name {
            self.push(Kind::Tpl, span.start, format!("<{tag}>"));
            self.handled.insert(span.start);
        }
        walk::walk_jsx_opening_element(self, it);
    }

    /// A záró tag neve nem külön érintés.
    fn visit_jsx_closing_element(&mut self, _it: &JSXClosingElement<'a>) {}

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if it.name.as_str() == self.name && !self.handled.contains(&it.span.start) {
            let here = self.here();
            self.push(Kind::Read, it.span.start, here);
        }
    }
}

/// A Vue template komponens-tagjai: `<BarSamples>` és a kebab-alak `<bar-samples>`.
pub(super) fn template_tags(text: &str, sfc: &Sfc, name: &str) -> Vec<Event> {
    let Some(block) = sfc.template() else {
        return Vec::new();
    };
    let kebab = kebab_case(name);
    let mut events = Vec::new();
    for (index, line) in text[block.start..block.end].lines().enumerate() {
        for tag in [name, kebab.as_str()] {
            let mut from = 0;
            while let Some(at) = line[from..].find(&format!("<{tag}")) {
                let end = from + at + 1 + tag.len();
                from = end;
                let boundary = line[end..]
                    .chars()
                    .next()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-'));
                if boundary {
                    events.push(Event {
                        kind: Kind::Tpl,
                        line: block.start_line + index as u32,
                        text: format!("<{tag}>"),
                        recv: Recv::Unknown,
                    });
                    break;
                }
            }
            if kebab == name {
                break;
            }
        }
    }
    events
}

/// `BarSamples` → `bar-samples`.
fn kebab_case(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kebab_case_splits_on_capitals() {
        assert_eq!(kebab_case("BarSamples"), "bar-samples");
        assert_eq!(kebab_case("draw"), "draw");
    }
}
