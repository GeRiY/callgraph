//! A `uses` JS / TS / Vue forrása (oxc AST): egy tulajdonság-név érintései fájlonként `Event`-ekként.
//!
//! Két menet: az első (`Collect`) a deklarációkat (osztály-mező, interfész-tag, `defineProps`, tipizált objektum-kulcs)
//! és a fájlon belüli típus-információt gyűjti (annotált változó / paraméter, `new T()`, `ref<T>()`, a `defineProps`
//! prop-jai, a mezők típusa); a második (`Touch`) az érintéseket (írás, olvasás, hívás, kulcs), a fogadó típusát az
//! első menet adataiból feloldva. A `.vue` template-kifejezései ugyanezen a bejárón mennek át (`tpl`; a `v-model` írás).
//! A típus-feloldás fájlon belüli és lapos (a név minden kötése ugyanaz a típus, különben ismeretlen).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::SourceType;
use oxc_syntax::scope::ScopeFlags;

use super::Kind;
use super::jsname::{self, Idents};
use super::other::{Event, Recv};
use super::text::snippet;
use crate::lang::js::{
    ExprKind, LineIndex, Sfc, parse_program, parse_recovering, source_type_for,
    template_expressions,
};

/// A gyűjteményt módosító metódusok: `o.x.push(…)` az `x` írása.
const MUTATORS: [&str; 12] = [
    "push", "pop", "shift", "unshift", "splice", "sort", "reverse", "fill", "set", "add", "delete",
    "clear",
];
/// A típust átvivő burkolók: `ref<Order>()`, `reactive<Order>()`, `useForm<Order>()`.
const WRAPPERS: [&str; 5] = [
    "ref",
    "reactive",
    "shallowRef",
    "shallowReactive",
    "useForm",
];

/// A fájl típus-információja.
#[derive(Default)]
struct Types {
    /// Változó- / paraméter-név → típus (`None`: egymásnak ellentmondó kötések).
    vars: HashMap<String, Option<String>>,
    /// A `defineProps` eredményét tartó változó (`props`).
    props_var: Option<String>,
    /// A prop-ok típusa.
    props: HashMap<String, String>,
    /// `(tulajdonos, tag)` → a tag típusa.
    members: HashMap<(String, String), String>,
}

/// Az első menet eredménye.
#[derive(Default)]
struct Acc {
    types: Types,
    events: Vec<Event>,
    /// A tipizált objektum-literál kulcsai (a deklaráció már `def`): a tulajdonság kezdő offsetje.
    typed_keys: HashSet<u32>,
    /// `defineProps<Props>()` típus-hivatkozás neve.
    props_ref: Option<String>,
}

fn bind(map: &mut HashMap<String, Option<String>>, name: &str, ty: String) {
    match map.get(name) {
        Some(Some(old)) if *old == ty => {}
        Some(_) => {
            map.insert(name.to_owned(), None);
        }
        None => {
            map.insert(name.to_owned(), Some(ty));
        }
    }
}

pub(super) fn key_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.to_string()),
        PropertyKey::StringLiteral(s) => Some(s.value.display().to_string()),
        _ => None,
    }
}

/// A típus neve: `Order`, `ns.Order`, `Order[]` / `Array<Order>` (`Order[]`), `Ref<Order>`, `Order | null` (`Order`).
fn type_name(ty: &TSType<'_>) -> Option<String> {
    match ty {
        TSType::TSTypeReference(r) => {
            let name = match &r.type_name {
                TSTypeName::IdentifierReference(i) => i.name.to_string(),
                TSTypeName::QualifiedName(q) => q.right.name.to_string(),
                TSTypeName::ThisExpression(_) => return None,
            };
            let inner = r.type_arguments.as_ref().and_then(|a| a.params.first());
            match (name.as_str(), inner) {
                ("Array" | "ReadonlyArray", Some(t)) => type_name(t).map(|n| format!("{n}[]")),
                ("Ref" | "Readonly" | "Partial" | "Required" | "ShallowRef", Some(t)) => {
                    type_name(t)
                }
                _ => Some(name.clone()),
            }
        }
        TSType::TSArrayType(a) => type_name(&a.element_type).map(|n| format!("{n}[]")),
        TSType::TSParenthesizedType(p) => type_name(&p.type_annotation),
        TSType::TSUnionType(u) => {
            let mut rest = u
                .types
                .iter()
                .filter(|t| !matches!(t, TSType::TSNullKeyword(_) | TSType::TSUndefinedKeyword(_)));
            match (rest.next(), rest.next()) {
                (Some(only), None) => type_name(only),
                _ => None,
            }
        }
        _ => None,
    }
}

/// `new Order()` / `ref<Order>()` / `useForm<Order>({…})` típusa.
fn init_type(e: &Expression<'_>) -> Option<String> {
    match e.without_parentheses() {
        Expression::NewExpression(n) => match n.callee.without_parentheses() {
            Expression::Identifier(i) => Some(i.name.to_string()),
            _ => None,
        },
        Expression::CallExpression(c) => match c.callee.without_parentheses() {
            Expression::Identifier(i) if WRAPPERS.contains(&i.name.as_str()) => c
                .type_arguments
                .as_ref()
                .and_then(|a| a.params.first())
                .and_then(type_name),
            _ => None,
        },
        _ => None,
    }
}

/// `defineProps(…)` vagy `withDefaults(defineProps(…), …)` hívás-e.
fn is_props_call(e: &Expression<'_>) -> bool {
    let Expression::CallExpression(c) = e.without_parentheses() else {
        return false;
    };
    match c.callee.without_parentheses() {
        Expression::Identifier(i) if i.name.as_str() == "defineProps" => true,
        Expression::Identifier(i) if i.name.as_str() == "withDefaults" => c
            .arguments
            .first()
            .and_then(|a| a.as_expression())
            .is_some_and(is_props_call),
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 1. menet: deklarációk és típusok
// ---------------------------------------------------------------------------------------------------------------------

struct Collect<'c> {
    name: &'c str,
    /// A komponens neve (a fájl neve): a `defineProps` tulajdonosa.
    component: &'c str,
    lines: &'c LineIndex,
    acc: &'c mut Acc,
    /// `Osztály.x` kérésnél az osztály neve: a hozzá tartozó objektum-konstans / import a saját típusa.
    owner: Option<&'c str>,
}

impl Collect<'_> {
    fn def(&mut self, owner: &str, offset: u32, what: &str) {
        self.acc.events.push(Event {
            kind: Kind::Def,
            line: self.lines.line_of(offset as usize),
            text: format!("{owner} {what}"),
            recv: Recv::Type(owner.to_owned()),
        });
    }

    /// Interfész / típus-literál tagjai; `props`: a `defineProps` típus-paramétere.
    fn signatures(&mut self, owner: &str, members: &[TSSignature<'_>], props: bool) {
        for member in members {
            let (key, span, ty, what) = match member {
                TSSignature::TSPropertySignature(p) => (
                    &p.key,
                    p.span.start,
                    p.type_annotation
                        .as_ref()
                        .and_then(|a| type_name(&a.type_annotation)),
                    "field",
                ),
                TSSignature::TSMethodSignature(p) => (&p.key, p.span.start, None, "method"),
                _ => continue,
            };
            let Some(key) = key_name(key) else {
                continue;
            };
            if let Some(ty) = ty {
                if props {
                    self.acc.types.props.insert(key.clone(), ty.clone());
                }
                self.acc
                    .types
                    .members
                    .insert((owner.to_owned(), key.clone()), ty);
            }
            if key == self.name {
                self.def(owner, span, if props { "prop" } else { what });
            }
        }
    }

    fn class_members(&mut self, owner: &str, body: &[ClassElement<'_>]) {
        for element in body {
            match element {
                ClassElement::PropertyDefinition(p) => {
                    let Some(key) = key_name(&p.key) else {
                        continue;
                    };
                    if let Some(a) = &p.type_annotation
                        && let Some(ty) = type_name(&a.type_annotation)
                    {
                        self.acc
                            .types
                            .members
                            .insert((owner.to_owned(), key.clone()), ty);
                    }
                    if key == self.name {
                        self.def(owner, p.span.start, "field");
                    }
                }
                ClassElement::MethodDefinition(m) => {
                    if m.kind == MethodDefinitionKind::Constructor {
                        for param in &m.value.params.items {
                            let BindingPattern::BindingIdentifier(id) = &param.pattern else {
                                continue;
                            };
                            if param.accessibility.is_none() && !param.readonly {
                                continue;
                            }
                            if let Some(a) = &param.type_annotation
                                && let Some(ty) = type_name(&a.type_annotation)
                            {
                                self.acc
                                    .types
                                    .members
                                    .insert((owner.to_owned(), id.name.to_string()), ty);
                            }
                            if id.name.as_str() == self.name {
                                self.def(owner, param.span.start, "field");
                            }
                        }
                    } else if key_name(&m.key).as_deref() == Some(self.name) {
                        self.def(owner, m.span.start, "method");
                    }
                }
                _ => {}
            }
        }
    }
}

impl<'a> Visit<'a> for Collect<'_> {
    fn visit_class(&mut self, it: &Class<'a>) {
        if let Some(id) = &it.id {
            self.class_members(id.name.as_str(), &it.body.body);
        }
        walk::walk_class(self, it);
    }

    fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
        self.signatures(it.id.name.as_str(), &it.body.body, false);
        walk::walk_ts_interface_declaration(self, it);
    }

    fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
        if let TSType::TSTypeLiteral(lit) = &it.type_annotation {
            self.signatures(it.id.name.as_str(), &lit.members, false);
        }
        walk::walk_ts_type_alias_declaration(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &it.pattern
            && let Some(a) = &it.type_annotation
            && let Some(ty) = type_name(&a.type_annotation)
        {
            bind(&mut self.acc.types.vars, id.name.as_str(), ty);
        }
        walk::walk_formal_parameter(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        // `import { theme } from './theme'`: az importált objektum-konstans ugyanaz a típus
        if let Some(owner) = self.owner {
            for specifier in it.specifiers.iter().flatten() {
                let local = match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(s) => &s.local,
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => &s.local,
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => &s.local,
                };
                if local.name.as_str() == owner {
                    bind(&mut self.acc.types.vars, owner, owner.to_owned());
                }
            }
        }
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let annotated = it
            .type_annotation
            .as_ref()
            .and_then(|a| type_name(&a.type_annotation));
        if let BindingPattern::BindingIdentifier(id) = &it.id {
            let init = it.init.as_ref();
            if init.is_some_and(is_props_call) {
                self.acc.types.props_var = Some(id.name.to_string());
            } else if let Some(ty) = annotated.clone().or_else(|| init.and_then(init_type)) {
                bind(&mut self.acc.types.vars, id.name.as_str(), ty);
            } else if self.owner == Some(id.name.as_str())
                && matches!(init, Some(Expression::ObjectExpression(_)))
            {
                // `const theme = { … }`: az objektum-konstans saját típusa (a `theme.x` fogadójáé)
                bind(
                    &mut self.acc.types.vars,
                    id.name.as_str(),
                    id.name.to_string(),
                );
            }
        }
        // `const o: Order = { status: … }`: a kulcsok az `Order` deklarációi
        if let (Some(owner), Some(Expression::ObjectExpression(obj))) = (&annotated, &it.init) {
            for property in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(p) = property else {
                    continue;
                };
                if !p.computed && key_name(&p.key).as_deref() == Some(self.name) {
                    self.acc.typed_keys.insert(p.span.start);
                    let owner = owner.clone();
                    self.def(&owner, p.span.start, "key");
                }
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::Identifier(id) = &it.callee
            && id.name.as_str() == "defineProps"
            && let Some(arg) = it.type_arguments.as_ref().and_then(|a| a.params.first())
        {
            match arg {
                TSType::TSTypeLiteral(lit) => {
                    let component = self.component.to_owned();
                    self.signatures(&component, &lit.members, true);
                }
                TSType::TSTypeReference(_) => self.acc.props_ref = type_name(arg),
                _ => {}
            }
        }
        walk::walk_call_expression(self, it);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 2. menet: érintések
// ---------------------------------------------------------------------------------------------------------------------

struct Touch<'c> {
    name: &'c str,
    types: &'c Types,
    typed_keys: &'c HashSet<u32>,
    lines: &'c LineIndex,
    /// A template-kifejezés változói (`v-for` alias): név → típus.
    locals: &'c HashMap<String, Option<String>>,
    /// Template-kifejezésben vagyunk: az olvasás `tpl`, a környezet a kifejezés szövege.
    template: Option<&'c str>,
    classes: Vec<String>,
    funcs: Vec<String>,
    /// Az már kezelt tulajdonság-nevek kezdő offsetjei (írás / hívás): az olvasás nem számolja újra.
    handled: HashSet<u32>,
    events: Vec<Event>,
}

impl<'c> Touch<'c> {
    fn new(
        name: &'c str,
        types: &'c Types,
        typed_keys: &'c HashSet<u32>,
        lines: &'c LineIndex,
        locals: &'c HashMap<String, Option<String>>,
    ) -> Self {
        Self {
            name,
            types,
            typed_keys,
            lines,
            locals,
            template: None,
            classes: Vec::new(),
            funcs: Vec::new(),
            handled: HashSet::new(),
            events: Vec::new(),
        }
    }

    /// `Osztály::függvény` + a művelet.
    fn text(&self, op: &str) -> String {
        if let Some(exp) = self.template {
            return if op.is_empty() {
                snippet(exp)
            } else {
                op.to_owned()
            };
        }
        let class = self.classes.last().filter(|c| !c.is_empty());
        let mut label = match (class, self.funcs.last()) {
            (Some(c), Some(f)) => format!("{c}::{f}"),
            (None, Some(f)) => f.clone(),
            (Some(c), None) => c.clone(),
            (None, None) => String::new(),
        };
        if !op.is_empty() {
            if !label.is_empty() {
                label.push(' ');
            }
            label.push_str(op);
        }
        label
    }

    fn push(&mut self, kind: Kind, offset: u32, op: &str, recv: Recv) {
        let kind = match kind {
            Kind::Read | Kind::Call if self.template.is_some() => Kind::Tpl,
            other => other,
        };
        let text = self.text(op);
        self.events.push(Event {
            kind,
            line: self.lines.line_of(offset as usize),
            text,
            recv,
        });
    }

    fn ident_type(&self, name: &str) -> Option<String> {
        if let Some(local) = self.locals.get(name) {
            return local.clone();
        }
        match self.types.vars.get(name) {
            Some(var) => var.clone(),
            None => self.types.props.get(name).cloned(),
        }
    }

    fn type_of(&self, e: &Expression<'_>) -> Option<String> {
        match e.without_parentheses() {
            Expression::ThisExpression(_) => self.classes.last().filter(|c| !c.is_empty()).cloned(),
            Expression::Identifier(id) => self.ident_type(id.name.as_str()),
            Expression::StaticMemberExpression(m) => {
                let prop = m.property.name.as_str();
                if let Expression::Identifier(id) = m.object.without_parentheses()
                    && self.types.props_var.as_deref() == Some(id.name.as_str())
                {
                    return self.types.props.get(prop).cloned();
                }
                let owner = self.type_of(&m.object)?;
                match self.types.members.get(&(owner.clone(), prop.to_owned())) {
                    Some(found) => Some(found.clone()),
                    // `order.value` (`ref<Order>()`): a burkoló típusa a tartalmazotté
                    None if prop == "value" => Some(owner),
                    None => None,
                }
            }
            Expression::TSNonNullExpression(n) => self.type_of(&n.expression),
            Expression::TSAsExpression(a) => {
                type_name(&a.type_annotation).or_else(|| self.type_of(&a.expression))
            }
            e @ Expression::NewExpression(_) => init_type(e),
            _ => None,
        }
    }

    fn recv_of(&self, e: &Expression<'_>) -> Recv {
        self.type_of(e).map_or(Recv::Unknown, Recv::Type)
    }

    fn is_name(&self, literal: &StringLiteral<'_>) -> bool {
        literal.value.display().to_string() == self.name
    }

    /// `const { x } = o` / `({ x }: Order) =>`: a kulcs olvasás.
    fn destructure(&mut self, pattern: &BindingPattern<'_>, recv: &Recv) {
        let BindingPattern::ObjectPattern(object) = pattern else {
            return;
        };
        for property in &object.properties {
            if !property.computed && key_name(&property.key).as_deref() == Some(self.name) {
                self.push(Kind::Read, property.span.start, "", recv.clone());
            }
        }
    }
}

impl<'a> Visit<'a> for Touch<'_> {
    fn visit_class(&mut self, it: &Class<'a>) {
        self.classes.push(
            it.id
                .as_ref()
                .map(|id| id.name.to_string())
                .unwrap_or_default(),
        );
        walk::walk_class(self, it);
        self.classes.pop();
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        let named = it.id.as_ref().map(|id| id.name.to_string());
        let pushed = named.is_some();
        self.funcs.extend(named);
        walk::walk_function(self, it, flags);
        if pushed {
            self.funcs.pop();
        }
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        let named = key_name(&it.key);
        let pushed = named.is_some();
        self.funcs.extend(named);
        walk::walk_method_definition(self, it);
        if pushed {
            self.funcs.pop();
        }
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let annotated = it
            .type_annotation
            .as_ref()
            .and_then(|a| type_name(&a.type_annotation));
        let recv = match (&it.init, annotated) {
            (Some(init), None) => self.recv_of(init),
            (_, Some(ty)) => Recv::Type(ty),
            (None, None) => Recv::Unknown,
        };
        self.destructure(&it.id, &recv);
        let named = match (&it.id, &it.init) {
            (
                BindingPattern::BindingIdentifier(id),
                Some(Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)),
            ) => Some(id.name.to_string()),
            _ => None,
        };
        let pushed = named.is_some();
        self.funcs.extend(named);
        walk::walk_variable_declarator(self, it);
        if pushed {
            self.funcs.pop();
        }
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        if let Some(a) = &it.type_annotation
            && let Some(ty) = type_name(&a.type_annotation)
        {
            self.destructure(&it.pattern, &Recv::Type(ty));
        }
        walk::walk_formal_parameter(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let AssignmentTarget::StaticMemberExpression(m) = &it.left
            && m.property.name.as_str() == self.name
        {
            let recv = self.recv_of(&m.object);
            self.push(
                Kind::Write,
                m.property.span.start,
                it.operator.as_str(),
                recv,
            );
            self.handled.insert(m.property.span.start);
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::StaticMemberExpression(m) = &it.argument
            && m.property.name.as_str() == self.name
        {
            let recv = self.recv_of(&m.object);
            self.push(
                Kind::Write,
                m.property.span.start,
                it.operator.as_str(),
                recv,
            );
            self.handled.insert(m.property.span.start);
        }
        walk::walk_update_expression(self, it);
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if it.operator == UnaryOperator::Delete
            && let Expression::StaticMemberExpression(m) = it.argument.without_parentheses()
            && m.property.name.as_str() == self.name
        {
            let recv = self.recv_of(&m.object);
            self.push(Kind::Write, m.property.span.start, "delete", recv);
            self.handled.insert(m.property.span.start);
        }
        walk::walk_unary_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(m) = it.callee.without_parentheses() {
            let method = m.property.name.as_str();
            if method == self.name {
                let recv = self.recv_of(&m.object);
                self.push(Kind::Call, m.property.span.start, "", recv);
                self.handled.insert(m.property.span.start);
            } else if MUTATORS.contains(&method)
                && let Expression::StaticMemberExpression(inner) = m.object.without_parentheses()
                && inner.property.name.as_str() == self.name
            {
                let recv = self.recv_of(&inner.object);
                self.push(Kind::Write, inner.property.span.start, method, recv);
                self.handled.insert(inner.property.span.start);
            }
        }
        for argument in &it.arguments {
            if let Some(Expression::StringLiteral(s)) = argument.as_expression()
                && self.is_name(s)
            {
                self.push(Kind::Key, s.span.start, "", Recv::Unknown);
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if it.property.name.as_str() == self.name && !self.handled.contains(&it.property.span.start)
        {
            let recv = self.recv_of(&it.object);
            self.push(Kind::Read, it.property.span.start, "", recv);
        }
        walk::walk_static_member_expression(self, it);
    }

    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.expression
            && self.is_name(s)
        {
            let recv = self.recv_of(&it.object);
            self.push(Kind::Key, s.span.start, "", recv);
        }
        walk::walk_computed_member_expression(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if !it.computed
            && key_name(&it.key).as_deref() == Some(self.name)
            && !self.typed_keys.contains(&it.span.start)
        {
            self.push(Kind::Key, it.span.start, "", Recv::Unknown);
        }
        walk::walk_object_property(self, it);
    }

    fn visit_array_expression(&mut self, it: &ArrayExpression<'a>) {
        for element in &it.elements {
            if let ArrayExpressionElement::StringLiteral(s) = element
                && self.is_name(s)
            {
                self.push(Kind::Key, s.span.start, "", Recv::Unknown);
            }
        }
        walk::walk_array_expression(self, it);
    }
}

/// A `'x'` lekérdezés: minden string-literál (az import-források nélkül).
struct Literals<'c> {
    name: &'c str,
    lines: &'c LineIndex,
    events: Vec<Event>,
}

impl<'a> Visit<'a> for Literals<'_> {
    fn visit_import_declaration(&mut self, _it: &ImportDeclaration<'a>) {}

    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        if it.value.display().to_string() == self.name {
            self.events.push(Event {
                kind: Kind::Key,
                line: self.lines.line_of(it.span.start as usize),
                text: String::new(),
                recv: Recv::Unknown,
            });
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// fájl-szint
// ---------------------------------------------------------------------------------------------------------------------

/// Egy elemzendő forrás: a szöveg, az első sorának sora a fájlban és a forrás-típus.
struct Block<'t> {
    source: &'t str,
    base_line: u32,
    source_type: SourceType,
}

/// A template-kifejezés lefuttatása; `None`, ha nem parsolható.
fn with_program<R>(source: &str, f: impl FnOnce(&Program<'_>) -> R) -> Option<R> {
    let allocator = Allocator::default();
    let parsed = parse_program(&allocator, source, SourceType::ts());
    if parsed.fatal || !parsed.errors.is_empty() {
        return None;
    }
    Some(f(&parsed.program))
}

/// A `v-for` bal oldala: az első alias neve (`item in xs`, `(item, i) of xs`) és a jobb oldal.
fn split_for(exp: &str) -> Option<(String, &str)> {
    let at = exp.find(" in ").or_else(|| exp.find(" of "))?;
    let alias = exp[..at]
        .trim()
        .trim_start_matches('(')
        .split(',')
        .next()?
        .trim()
        .trim_end_matches(')')
        .trim();
    let valid = !alias.is_empty() && alias.chars().all(|c| c.is_alphanumeric() || c == '_');
    valid.then(|| (alias.to_owned(), exp[at + 4..].trim()))
}

/// A `.vue` template érintései.
fn scan_template(text: &str, sfc: &Sfc, name: &str, acc: &Acc) -> Vec<Event> {
    let mut events = Vec::new();
    let mut locals: HashMap<String, Option<String>> = HashMap::new();
    for expr in template_expressions(text, sfc) {
        let (source, alias) = if expr.kind == ExprKind::For {
            match split_for(&expr.exp) {
                Some((alias, right)) => (right.to_owned(), Some(alias)),
                None => continue,
            }
        } else {
            (expr.exp.clone(), None)
        };
        let wrap = |s: &str| format!("({s}\n);");
        let mut sources = vec![wrap(&source)];
        if expr.kind == ExprKind::Handler {
            sources.push(source.clone());
        }
        let mut element_type: Option<String> = None;
        let mut found = None;
        for candidate in &sources {
            found = with_program(candidate, |program| {
                let lines = LineIndex::with_base(candidate, expr.line);
                let mut touch = Touch::new(name, &acc.types, &acc.typed_keys, &lines, &locals);
                touch.template = Some(&expr.exp);
                // `v-model="form.x"`: a kötött tulajdonság írás is
                if expr.kind == ExprKind::Model
                    && let Some(Statement::ExpressionStatement(s)) = program.body.first()
                    && let Expression::StaticMemberExpression(m) =
                        s.expression.without_parentheses()
                    && m.property.name.as_str() == name
                {
                    let recv = touch.recv_of(&m.object);
                    touch.push(Kind::Write, m.property.span.start, "v-model", recv);
                    touch.handled.insert(m.property.span.start);
                }
                if alias.is_some()
                    && let Some(Statement::ExpressionStatement(s)) = program.body.first()
                {
                    element_type = touch
                        .type_of(&s.expression)
                        .and_then(|t| t.strip_suffix("[]").map(str::to_owned));
                }
                touch.visit_program(program);
                touch.events
            });
            if found.is_some() {
                break;
            }
        }
        events.extend(found.unwrap_or_default());
        if let Some(alias) = alias {
            match element_type {
                Some(ty) => bind(&mut locals, &alias, ty),
                None => {
                    locals.insert(alias, None);
                }
            }
        }
    }
    events
}

/// A fájl érintései a `name` névre (`quoted`: csak a string-literálok).
pub(super) fn scan(
    path: &Path,
    text: &str,
    name: &str,
    quoted: bool,
    owner: Option<&str>,
    bare: bool,
) -> Vec<Event> {
    let vue = path.extension().and_then(|e| e.to_str()) == Some("vue");
    let sfc = vue.then(|| Sfc::parse(text));
    let blocks: Vec<Block<'_>> = match &sfc {
        Some(sfc) => sfc
            .scripts()
            .map(|b| Block {
                source: &text[b.start..b.end],
                base_line: b.start_line,
                source_type: source_type_for(path, b.lang.as_deref()),
            })
            .collect(),
        None => vec![Block {
            source: text,
            base_line: 1,
            source_type: source_type_for(path, None),
        }],
    };
    let mut events = Vec::new();
    if quoted {
        for block in &blocks {
            let allocator = Allocator::default();
            let parsed = parse_recovering(&allocator, block.source, block.source_type);
            if parsed.fatal {
                continue;
            }
            let lines = LineIndex::with_base(block.source, block.base_line);
            let mut visitor = Literals {
                name,
                lines: &lines,
                events: Vec::new(),
            };
            visitor.visit_program(&parsed.program);
            events.extend(visitor.events);
        }
        return events;
    }
    let component = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // 1. menet: deklarációk és típusok (az összes script-blokkból)
    let mut acc = Acc::default();
    for block in &blocks {
        let allocator = Allocator::default();
        let parsed = parse_recovering(&allocator, block.source, block.source_type);
        if parsed.fatal {
            continue;
        }
        let lines = LineIndex::with_base(block.source, block.base_line);
        let mut collect = Collect {
            name,
            owner,
            component: &component,
            lines: &lines,
            acc: &mut acc,
        };
        collect.visit_program(&parsed.program);
    }
    // `defineProps<Props>()`: a `Props` tagjainak típusa a prop-ok típusa
    if let Some(props) = acc.props_ref.clone() {
        let found: Vec<(String, String)> = acc
            .types
            .members
            .iter()
            .filter(|((owner, _), _)| *owner == props)
            .map(|((_, member), ty)| (member.clone(), ty.clone()))
            .collect();
        acc.types.props.extend(found);
    }
    events.extend(std::mem::take(&mut acc.events));
    // 2. menet: az érintések
    let no_locals = HashMap::new();
    for block in &blocks {
        let allocator = Allocator::default();
        let parsed = parse_recovering(&allocator, block.source, block.source_type);
        if parsed.fatal {
            continue;
        }
        let lines = LineIndex::with_base(block.source, block.base_line);
        let mut touch = Touch::new(name, &acc.types, &acc.typed_keys, &lines, &no_locals);
        touch.visit_program(&parsed.program);
        events.extend(touch.events);
        if bare {
            let mut idents = Idents::new(name, block.source, &lines);
            idents.visit_program(&parsed.program);
            events.extend(idents.events);
        }
    }
    if let Some(sfc) = &sfc {
        events.extend(scan_template(text, sfc, name, &acc));
        if bare {
            events.extend(jsname::template_tags(text, sfc, name));
            // a `BarSamples.vue` maga a komponens deklarációja
            if component == name {
                events.push(Event {
                    kind: Kind::Def,
                    line: 1,
                    text: "component".to_owned(),
                    recv: Recv::Unknown,
                });
            }
        }
    }
    // a regisztráció sora ne legyen még `key` / `read` is
    let registered: HashSet<u32> = events
        .iter()
        .filter(|e| e.kind == Kind::Register)
        .map(|e| e.line)
        .collect();
    events.retain(|e| !(matches!(e.kind, Kind::Key | Kind::Read) && registered.contains(&e.line)));
    events
}
