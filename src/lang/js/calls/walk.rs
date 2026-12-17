//! A bejárás: hívások, `new`, dinamikus import; a kötések a deklarátoroknál töltődnek (forrásbeli sorrendben).

use std::collections::{HashMap, HashSet};

use oxc_ast::ast::{
    Argument, ArrayExpression, ArrowFunctionExpression, AssignmentExpression, AssignmentOperator,
    AssignmentTarget, BindingPattern, CallExpression, Class, ExportSpecifier, Expression, Function,
    IdentifierReference, ImportExpression, JSXElementName, JSXMemberExpression,
    JSXMemberExpressionObject, JSXOpeningElement, NewExpression, ObjectProperty, Program,
    TSClassImplements, TSInterfaceHeritage, TSType, TSTypeName, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::callee::{Binding, Callee, Scope, is_native};
use super::consts::{arrow_locals, function_locals, is_const_name, own_consts};
use super::key_name;
use super::receivers::{
    ClassFrame, Frame, TypeRef, arrow_frame, class_frame, function_frame, program_frame,
};
use crate::lang::js::analysis::PassContext;
use crate::lang::js::imports::categorize;
use crate::lang::js::methods::{Docs, MethodIndex};
use crate::lang::js::resolve::Resolver;
use crate::model::{Call, DYNAMIC_CALL, DYNAMIC_KIND};

/// Egy függvény-keret kötés-változásai: (név, előző érték).
type UndoLog = Vec<(String, Option<Binding>)>;

/// Egy köthető hívás-érték: (`<feloldás>()`, kategória, a hívott).
type BoundCall = (String, &'static str, Callee);

pub struct Walker<'s> {
    ctx: &'s PassContext<'s>,
    docs: &'s Docs<'s>,
    index: &'s MethodIndex,
    resolver: &'s Resolver,
    scope: &'s mut Scope,
    caller: String,
    container: String,
    /// A függvény-keretek névtípusai (a legbelső a végén; az alja a program).
    frames: Vec<Frame>,
    /// A körülvevő osztályok; `None`: egy nem-metódus `function`, amelyben a `this` nem az osztály.
    classes: Vec<Option<ClassFrame>>,
    /// `const X = createContext(…)` being walked: the call's start and the variable name.
    context_decl: Option<(u32, String)>,
    /// A fájl top-level `const` konstansai (olvasásuk `const_fetch` él).
    own_consts: HashSet<String>,
    /// A beágyazott függvények helyi nevei (paraméter, deklaráció): árnyékolják a konstans nevét.
    locals: Vec<HashSet<String>>,
    /// A hívott / `new`-olt azonosítók kezdőpontja: a hívás már rögzíti, nem konstans-olvasás.
    callees: HashSet<u32>,
    /// A fájlban hívott, `new`-olt vagy JSX-elemként használt nevek (az importált függvény / komponens nem érték).
    called: HashSet<String>,
    /// A rögzített konstans-olvasások (konténer, hívó, sor, név): soronként egyszer.
    reads: HashSet<(String, String, u32, String)>,
    /// Függvény-keretenként a kötések visszavonási naplója (név, előző érték): a függvény helyi kötése
    /// (`const items = f()`) nem szivárog ki a testvér-függvényekbe, a paraméter / helyi név pedig árnyékolja
    /// a külső kötést (`function g(rows) { rows.filter() }` nem a külső `rows = f()` hívása).
    undo: Vec<UndoLog>,
    /// A függvényekben létrejött kötések: a bejárás végén a template így is látja őket (ha a név szabad).
    escaped: HashMap<String, Binding>,
    pub calls: Vec<Call>,
}

impl<'s> Walker<'s> {
    pub fn new(
        ctx: &'s PassContext<'s>,
        docs: &'s Docs<'s>,
        index: &'s MethodIndex,
        resolver: &'s Resolver,
        scope: &'s mut Scope,
        top: &str,
    ) -> Self {
        Self {
            ctx,
            docs,
            index,
            resolver,
            scope,
            caller: top.to_string(),
            container: index.main.clone(),
            frames: Vec::new(),
            classes: Vec::new(),
            context_decl: None,
            own_consts: HashSet::new(),
            locals: Vec::new(),
            callees: HashSet::new(),
            called: HashSet::new(),
            reads: HashSet::new(),
            undo: Vec::new(),
            escaped: HashMap::new(),
            calls: Vec::new(),
        }
    }

    pub fn run(&mut self, program: &Program<'_>) {
        self.own_consts = own_consts(program);
        self.frames.push(program_frame(&self.scope.types, program));
        self.visit_program(program);
        self.frames.pop();
        for (name, b) in std::mem::take(&mut self.escaped) {
            self.scope.bindings.entry(name).or_insert(b);
        }
        self.drop_imported_values();
    }

    /// Belépés egy függvény-keretbe: a keret saját nevei (paraméter, helyi deklaráció) árnyékolják a külső
    /// kötést; az `{emit}` paraméter kötése (előszkennelés) marad.
    fn push_bindings(&mut self) {
        self.undo.push(Vec::new());
        let shadowed: Vec<String> = self
            .frames
            .last()
            .into_iter()
            .flat_map(|f| f.keys())
            .filter(|n| {
                self.scope
                    .bindings
                    .get(n.as_str())
                    .is_some_and(|b| b.category != "vue_emit")
            })
            .cloned()
            .collect();
        for name in shadowed {
            self.unset(&name);
        }
    }

    /// Kilépés a függvény-keretből: a benne tett kötés-változások visszavonása.
    fn pop_bindings(&mut self) {
        for (name, prev) in self.undo.pop().unwrap_or_default().into_iter().rev() {
            if let Some(b) = prev {
                self.scope.bindings.insert(name, b);
            } else {
                self.scope.bindings.remove(&name);
            }
        }
    }

    /// Egy kötés törlése (a keret végén visszaáll).
    fn unset(&mut self, name: &str) {
        let prev = self.scope.bindings.remove(name);
        if let Some(log) = self.undo.last_mut() {
            log.push((name.to_string(), prev));
        }
    }

    /// A nem `UPPER_SNAKE` importált név (`import { config } from './a'`) csak akkor konstans-olvasás, ha a fájlban
    /// sehol nincs hívva, `new`-olva vagy JSX-elemként használva (különben függvény / komponens), és ugyanazon a
    /// soron nem függvény-hivatkozásként (`[helper]`, `f(helper)`) rögzítette már a bejárás.
    fn drop_imported_values(&mut self) {
        let refs: HashSet<(Option<&str>, Option<&str>, u32, &str)> = self
            .calls
            .iter()
            .filter(|c| c.kind != "const_fetch" && c.is_reference())
            .map(|c| {
                (
                    c.container.as_deref(),
                    c.caller.as_deref(),
                    c.line,
                    c.target.as_str(),
                )
            })
            .collect();
        let drop: HashSet<usize> = self
            .calls
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.kind == "const_fetch"
                    && self.scope.import_consts.contains_key(c.target.as_str())
                    && !is_const_name(&c.target)
                    && (self.called.contains(&c.target)
                        || refs.contains(&(
                            c.container.as_deref(),
                            c.caller.as_deref(),
                            c.line,
                            c.target.as_str(),
                        )))
            })
            .map(|(at, _)| at)
            .collect();
        if drop.is_empty() {
            return;
        }
        let mut at = 0;
        self.calls.retain(|_| {
            at += 1;
            !drop.contains(&(at - 1))
        });
    }

    /// Egy modul-szintű konstans olvasása (`LIMIT` egy függvényben): a fájl saját `const`-ja (`<fájl>::LIMIT`) vagy
    /// a névvel importált konstans (az import-hívások feloldásával). Az árnyékolt név (helyi / paraméter), a
    /// hívott név és az azonos soron belüli ismétlés nem számít.
    fn record_const_read(&mut self, it: &IdentifierReference<'_>) {
        let name = it.name.as_str();
        let (resolved, category) = if self.own_consts.contains(name) {
            (format!("{}::{name}", self.index.main), "internal_helper")
        } else if let Some(b) = self.scope.import_consts.get(name) {
            (b.resolved.clone(), b.category)
        } else {
            return;
        };
        if self.callees.contains(&it.span.start) || self.locals.iter().any(|s| s.contains(name)) {
            return;
        }
        let line = self.ctx.lines.line_of(it.span.start as usize);
        let key = (
            self.container.clone(),
            self.caller.clone(),
            line,
            name.to_string(),
        );
        if !self.reads.insert(key) {
            return;
        }
        self.calls.push(
            Call::new("const_fetch", name, category)
                .at(line)
                .within(Some(self.container.clone()), Some(self.caller.clone()))
                .resolved(Some(resolved)),
        );
    }

    /// A helyi név típusa: a legbelső keret dönt, amelyben a név szerepel.
    fn var_type(&self, name: &str) -> Option<&TypeRef> {
        self.frames
            .iter()
            .rev()
            .find_map(|f| f.get(name))
            .and_then(Option::as_ref)
    }

    /// A `this` osztálya (a nem-metódus `function`-ben nincs).
    fn this_class(&self) -> Option<&ClassFrame> {
        self.classes.last()?.as_ref()
    }

    /// `x.m()` / `this.x.m()` / `this.m()` a fogadó ismert típusával: (típus, metódusnév).
    fn receiver(&self, callee: &Expression<'_>) -> Option<(TypeRef, String)> {
        let Expression::StaticMemberExpression(m) = callee.without_parentheses() else {
            return None;
        };
        let method = m.property.name.to_string();
        let ty = match strip_ts(&m.object) {
            Expression::Identifier(i) => self.var_type(i.name.as_str())?.clone(),
            Expression::ThisExpression(_) => {
                let class = self.this_class()?;
                if !class.methods.contains(&method) {
                    return None;
                }
                TypeRef {
                    name: class.name.clone()?,
                    category: "internal_helper",
                    from: None,
                }
            }
            Expression::StaticMemberExpression(inner)
                if matches!(strip_ts(&inner.object), Expression::ThisExpression(_)) =>
            {
                self.this_class()?
                    .props
                    .get(inner.property.name.as_str())?
                    .clone()?
            }
            _ => return None,
        };
        Some((ty, method))
    }

    /// A hívott kifejezés feloldása; ismert fogadó-típusnál `Típus::metódus`.
    fn callee(&self, callee: &Expression<'_>) -> Callee {
        let mut r = self.scope.resolve(callee);
        if let Some((ty, method)) = self.receiver(callee) {
            r.resolved = Some(format!("{}::{method}", ty.name));
            r.category = ty.category;
            r.from = ty.from;
        }
        r
    }

    /// Egy JSX-elem neve mint komponens-használat; a kisbetűs (`<div>`), a névtér-es (`<a:b>`) és a `this` nem az.
    /// Importált névnél a feloldás ugyanaz, mint a függvényhívásnál (`<import>::<név>`), fájlon belüli
    /// komponensnél `internal_helper`; egyébként (globális, ismeretlen) feloldatlan `component_use`.
    fn jsx_callee(&self, name: &JSXElementName<'_>) -> Option<Callee> {
        let (root, rest) = match name {
            JSXElementName::IdentifierReference(i) => {
                let nm = i.name.as_str();
                if !nm.starts_with(|c: char| c.is_ascii_uppercase()) {
                    return None;
                }
                (nm.to_string(), Vec::new())
            }
            JSXElementName::MemberExpression(m) => jsx_member_chain(m)?,
            _ => return None,
        };
        let target = std::iter::once(root.as_str())
            .chain(rest.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(".");
        let (resolved, category, from) = if rest.is_empty() && self.scope.names.contains(&root) {
            (None, "internal_helper", None)
        } else if let Some(b) = self.scope.bindings.get(&root) {
            let resolved = if rest.is_empty() {
                b.resolved.clone()
            } else {
                format!("{}.{}", b.resolved, rest.join("."))
            };
            (Some(resolved), "component_use", b.from.clone())
        } else if self.scope.local_fns.contains(&root) || self.scope.names.contains(&root) {
            (None, "internal_helper", None)
        } else {
            (None, "component_use", None)
        };
        // `<XContext.Provider>` / `<XContext.Consumer>`: the context's key (shared with `useContext(XContext)`)
        let resolved = if matches!(rest.as_slice(), [last] if last == "Provider" || last == "Consumer")
            && category == "component_use"
        {
            Some(self.context_key(&root))
        } else {
            resolved
        };
        Some(Callee {
            on: (!rest.is_empty()).then(|| root.clone()),
            target,
            resolved,
            category,
            kind: "component",
            from,
        })
    }

    /// The key of a React context: `react::context:<defining file>::<name>`, so the provider, the consumers and
    /// the `createContext` call meet in one key (an imported context is keyed by the file it comes from).
    fn context_key(&self, name: &str) -> String {
        match self.scope.bindings.get(name) {
            Some(b) if !b.resolved.ends_with(')') => format!("react::context:{}", b.resolved),
            _ => format!(
                "react::context:{}::{name}",
                self.resolver.module_path(self.ctx.path)
            ),
        }
    }

    fn src(&self, a: &Argument<'_>) -> String {
        let s = a
            .as_expression()
            .map_or_else(|| a.span(), |e| e.without_parentheses().span());
        self.docs.src_of(s.start, s.end, 60)
    }

    fn record(&mut self, start: u32, r: Callee, args: &[Argument<'_>]) {
        let mut resolved = r.resolved.clone();
        // a template expression keys by its first literal argument, a `` `a.${x}` `` template text included
        let key = match args.first() {
            Some(Argument::StringLiteral(s)) if !s.value.is_empty() => {
                Some(s.value.display().to_string())
            }
            Some(Argument::TemplateLiteral(t)) if self.scope.template => {
                let text = self.text(t.span);
                let inner = text.trim_matches('`');
                (!inner.is_empty()).then(|| inner.to_string())
            }
            _ => None,
        };
        if let Some(key) = key {
            let prefix = match r.category {
                "vue_emit" => Some(crate::lang::js::emit_prefix(self.ctx.path)),
                "i18n_helper" => Some("i18n::".to_string()),
                "route_helper" => Some("route::".to_string()),
                _ => None,
            };
            if let Some(p) = prefix {
                resolved = Some(format!("{p}{key}"));
            }
        }
        // `provide(key, v)` / `inject(key)`: one `vue::provide:<key>` edge for both sides (a string or the name of a
        // `Symbol` / `InjectionKey` constant)
        if matches!(resolved.as_deref(), Some("vue::provide" | "vue::inject"))
            && let Some(key) = match args.first() {
                Some(Argument::StringLiteral(s)) if !s.value.is_empty() => {
                    Some(s.value.display().to_string())
                }
                Some(Argument::Identifier(id)) => Some(id.name.to_string()),
                _ => None,
            }
        {
            resolved = Some(format!("vue::provide:{key}"));
        }
        // `useContext(XContext)` / `const XContext = createContext(…)`: one `react::context:<file>::<name>` key
        if r.from.as_deref() == Some("react") {
            match r.target.rsplit('.').next() {
                Some("useContext") => {
                    if let Some(Argument::Identifier(id)) = args.first() {
                        resolved = Some(self.context_key(id.name.as_str()));
                    }
                }
                Some("createContext") => {
                    if let Some((at, name)) = &self.context_decl
                        && *at == start
                    {
                        resolved = Some(self.context_key(name));
                    }
                }
                _ => {}
            }
        }
        let args = (!args.is_empty()).then(|| args.iter().take(4).map(|a| self.src(a)).collect());
        self.calls.push(
            Call::new(r.kind, r.target, r.category)
                .at(self.ctx.lines.line_of(start as usize))
                .within(Some(self.container.clone()), Some(self.caller.clone()))
                .resolved(resolved)
                .on(r.on)
                .with_args(args)
                .imported_from(r.from),
        );
    }

    /// Értékként átadott függvény (`Scope::reference`): hivatkozás-él (`handler`), nem hívás.
    fn record_ref(&mut self, e: &Expression<'_>) {
        self.record_ref_as(e, None);
    }

    /// Mint a `record_ref`; az `alias` az objektum-literál eltérő kulcsa (`{ refresh: load }`): az első (egyetlen)
    /// `args` elemben tárolódik, hogy a composable visszaadott tagja (`useX().refresh`) a belső függvényre oldódjon.
    fn record_ref_as(&mut self, e: &Expression<'_>, alias: Option<String>) {
        let e = strip_ts(e);
        let Some(r) = self.scope.reference(e) else {
            return;
        };
        let alias = alias
            .filter(|key| r.kind == "func_call" && !r.target.contains('.') && *key != r.target)
            .map(|key| vec![key]);
        self.calls.push(
            Call::new(r.kind, r.target, r.category)
                .at(self.ctx.lines.line_of(e.span().start as usize))
                .within(Some(self.container.clone()), Some(self.caller.clone()))
                .resolved(r.resolved)
                .on(r.on)
                .with_args(alias)
                .imported_from(r.from)
                .reference(),
        );
    }

    fn record_arg_refs(&mut self, args: &[Argument<'_>]) {
        for e in args.iter().filter_map(Argument::as_expression) {
            self.record_ref(e);
        }
    }

    /// Dinamikus hívás-jelölés: a cél a hívott kifejezés szövege (egy sorra vágva, ~60 karakterre rövidítve).
    fn record_dynamic(&mut self, start: u32, expr: &str) {
        self.calls.push(
            Call::new(DYNAMIC_KIND, Call::dynamic_target(expr), DYNAMIC_CALL)
                .at(self.ctx.lines.line_of(start as usize))
                .within(Some(self.container.clone()), Some(self.caller.clone())),
        );
    }

    /// A kifejezés forrásszövege, egy sorba húzva (vágás nélkül).
    fn text(&self, span: oxc_span::Span) -> String {
        self.docs.src_of(span.start, span.end, usize::MAX)
    }

    /// Egy metódusként felvett függvény belépése: a `caller` / container átáll.
    fn enter(&mut self, start: u32) -> Option<(String, String)> {
        let (name, cont) = self.index.fns.get(&start)?.clone();
        Some((
            std::mem::replace(&mut self.caller, name),
            std::mem::replace(&mut self.container, cont),
        ))
    }

    fn leave(&mut self, saved: Option<(String, String)>) {
        if let Some((caller, container)) = saved {
            self.caller = caller;
            self.container = container;
        }
    }

    /// `const x = hívás()` / `await hívás()` / destrukturálás -> kötés.
    fn bind_declarator(&mut self, d: &VariableDeclarator<'_>) {
        let Some(init) = d.init.as_ref() else {
            return;
        };
        let Some((rv, cat, r)) = self.call_value(init) else {
            return;
        };
        match &d.id {
            BindingPattern::BindingIdentifier(id) => {
                self.set(id.name.as_str(), rv, cat, r.from.clone());
            }
            BindingPattern::ObjectPattern(o) => {
                for p in &o.properties {
                    let k = key_name(&p.key);
                    let v = match &p.value {
                        BindingPattern::BindingIdentifier(id) => Some(id.name.to_string()),
                        _ => k.clone(),
                    };
                    if let (Some(k), Some(v)) = (k, v) {
                        let cat = if k == "t" { "i18n_helper" } else { r.category };
                        self.set(&v, format!("{rv}.{k}"), cat, r.from.clone());
                    }
                }
            }
            _ => {}
        }
    }

    /// `x = hívás()` értékadás: a név új kötése; `false`, ha a jobb oldal nem köthető hívás.
    fn bind_value(&mut self, name: &str, e: &Expression<'_>) -> bool {
        let Some((rv, cat, r)) = self.call_value(e) else {
            return false;
        };
        self.set(name, rv, cat, r.from);
        true
    }

    /// A köthető érték: `hívás()` / `await hívás()` egy feloldott hívottal → (`<feloldás>()`, kategória, hívott).
    /// A feloldatlan hívott (`f().map(…)`, ismeretlen függvény) nem köthető: az eredménye nem egy ismert hívásé.
    fn call_value(&self, e: &Expression<'_>) -> Option<BoundCall> {
        let mut init = e.without_parentheses();
        if let Expression::AwaitExpression(a) = init {
            init = a.argument.without_parentheses();
        }
        let Expression::CallExpression(c) = init else {
            return None;
        };
        let r = self.scope.resolve(&c.callee);
        if r.resolved.is_none() && r.category == "external_call" {
            return None;
        }
        let rv = format!("{}()", r.resolved.as_deref().unwrap_or(&r.target));
        let cat = match r.target.as_str() {
            "defineEmits" => "vue_emit",
            "defineProps" | "withDefaults" => "vue_props",
            _ => r.category,
        };
        Some((rv, cat, r))
    }

    fn set(&mut self, name: &str, resolved: String, category: &'static str, from: Option<String>) {
        let b = Binding {
            resolved,
            category,
            from,
        };
        if let Some(log) = self.undo.last_mut() {
            self.escaped.insert(name.to_string(), b.clone());
            let prev = self.scope.bindings.insert(name.to_string(), b);
            log.push((name.to_string(), prev));
        } else {
            self.scope.bindings.insert(name.to_string(), b);
        }
    }
}

/// Literál kulcs / argumentum: sztring, szám, helyettesítés nélküli sablon.
/// A szöveg-literál (string vagy helyettesítés nélküli sablon) értéke; a szám nem az.
fn literal_string(e: &Expression<'_>) -> Option<String> {
    match e.get_inner_expression() {
        Expression::StringLiteral(s) => Some(s.value.display().to_string()),
        Expression::TemplateLiteral(t) if t.is_no_substitution_template() => {
            t.quasis.first().map(|q| {
                q.value
                    .cooked
                    .as_ref()
                    .map_or_else(|| q.value.raw.to_string(), |c| c.display().to_string())
            })
        }
        _ => None,
    }
}

fn is_literal(e: &Expression<'_>) -> bool {
    let e = e.get_inner_expression();
    matches!(
        e,
        Expression::StringLiteral(_) | Expression::NumericLiteral(_)
    ) || e.is_no_substitution_template()
}

/// A `new` hívott kifejezése futásidőben dől el (`new (expr)()`, `new obj[k]()`); a név- és tag-elérés,
/// az osztály-/függvény-kifejezés és a `this` nem az.
fn is_dynamic_new_callee(callee: &Expression<'_>) -> bool {
    match callee.get_inner_expression() {
        Expression::Identifier(_)
        | Expression::StaticMemberExpression(_)
        | Expression::PrivateFieldExpression(_)
        | Expression::ThisExpression(_)
        | Expression::ClassExpression(_)
        | Expression::FunctionExpression(_) => false,
        Expression::ComputedMemberExpression(m) => !is_literal(&m.expression),
        _ => true,
    }
}

/// `<A.B.C>` -> (`A`, `["B", "C"]`); a `this.X` gyökerű név nem komponens-hivatkozás.
fn jsx_member_chain(m: &JSXMemberExpression<'_>) -> Option<(String, Vec<String>)> {
    let (root, mut parts) = match &m.object {
        JSXMemberExpressionObject::IdentifierReference(i) => (i.name.to_string(), Vec::new()),
        JSXMemberExpressionObject::MemberExpression(inner) => jsx_member_chain(inner)?,
        JSXMemberExpressionObject::ThisExpression(_) => return None,
    };
    parts.push(m.property.name.to_string());
    Some((root, parts))
}

/// Zárójel és TS non-null (`x!`) nélkül.
fn strip_ts<'b, 'a>(mut e: &'b Expression<'a>) -> &'b Expression<'a> {
    loop {
        e = e.without_parentheses();
        match e {
            Expression::TSNonNullExpression(n) => e = &n.expression,
            _ => return e,
        }
    }
}

impl<'a> Visit<'a> for Walker<'_> {
    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        let saved = self.enter(it.span.start);
        self.frames.push(function_frame(&self.scope.types, it));
        self.push_bindings();
        self.locals.push(function_locals(it));
        // a nem-metódus `function`-ben a `this` nem az osztály
        let unbinds = self
            .this_class()
            .is_some_and(|c| !c.method_fns.contains(&it.span.start));
        if unbinds {
            self.classes.push(None);
        }
        walk::walk_function(self, it, flags);
        if unbinds {
            self.classes.pop();
        }
        self.locals.pop();
        self.pop_bindings();
        self.frames.pop();
        self.leave(saved);
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        let saved = self.enter(it.span.start);
        self.frames.push(arrow_frame(&self.scope.types, it));
        self.push_bindings();
        self.locals.push(arrow_locals(it));
        walk::walk_arrow_function_expression(self, it);
        self.locals.pop();
        self.pop_bindings();
        self.frames.pop();
        self.leave(saved);
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        self.classes.push(Some(class_frame(&self.scope.types, it)));
        walk::walk_class(self, it);
        self.classes.pop();
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        self.bind_declarator(it);
        if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&it.id, &it.init)
            && let Expression::CallExpression(c) = init.without_parentheses()
        {
            self.context_decl = Some((c.span.start, id.name.to_string()));
        }
        walk::walk_variable_declarator(self, it);
        self.context_decl = None;
    }

    /// `items = []` egy `const`-on kívüli kötött néven: a régi hívás-eredmény kötése megszűnik (a jobb oldal
    /// előbb fut, a kötés csak utána változik).
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        walk::walk_assignment_expression(self, it);
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left
            && self
                .scope
                .bindings
                .get(id.name.as_str())
                .is_some_and(|b| b.resolved.contains("()"))
        {
            let keep = it.operator == AssignmentOperator::Assign
                && self.bind_value(id.name.as_str(), &it.right);
            if !keep {
                self.unset(id.name.as_str());
            }
        }
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let callee = it.callee.without_parentheses();
        if let Expression::Identifier(i) = callee {
            self.callees.insert(i.span.start);
            self.called.insert(i.name.to_string());
        }
        match callee {
            // `obj[action]()`: a kulcs futásidőben dől el (a literál kulcs, `obj['x']()`, marad a régi)
            Expression::ComputedMemberExpression(m) if !is_literal(&m.expression) => {
                let text = self.text(callee.span());
                self.record_dynamic(it.span.start, &text);
            }
            _ => {
                let r = self.callee(&it.callee);
                self.record(it.span.start, r, &it.arguments);
                // `require(expr)`: nem literál modul-név (a `require` hívás marad, mellé a jelölés)
                if matches!(callee, Expression::Identifier(i) if i.name.as_str() == "require")
                    && it
                        .arguments
                        .first()
                        .is_some_and(|a| !a.as_expression().is_some_and(is_literal))
                {
                    let text = self.text(it.span);
                    self.record_dynamic(it.span.start, &text);
                }
            }
        }
        self.record_arg_refs(&it.arguments);
        walk::walk_call_expression(self, it);
    }

    fn visit_array_expression(&mut self, it: &ArrayExpression<'a>) {
        for e in it.elements.iter().filter_map(|el| el.as_expression()) {
            self.record_ref(e);
        }
        walk::walk_array_expression(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        let alias = if it.shorthand {
            None
        } else {
            key_name(&it.key)
        };
        self.record_ref_as(&it.value, alias);
        walk::walk_object_property(self, it);
    }

    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        if let Some(r) = self.jsx_callee(&it.name) {
            self.called
                .insert(r.on.clone().unwrap_or_else(|| r.target.clone()));
            self.record(it.span.start, r, &[]);
        }
        walk::walk_jsx_opening_element(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if is_dynamic_new_callee(&it.callee) {
            // `new (expr)(...)`: az osztály futásidőben dől el
            let text = format!("new {}", self.text(it.callee.span()));
            self.record_dynamic(it.span.start, &text);
            walk::walk_new_expression(self, it);
            return;
        }
        if let Expression::Identifier(i) = it.callee.without_parentheses() {
            self.callees.insert(i.span.start);
            self.called.insert(i.name.to_string());
        }
        let mut r = self.scope.resolve(&it.callee);
        r.kind = "new";
        if r.resolved.is_none() {
            r.category = if is_native(&r.target) {
                "native_js"
            } else {
                "instantiation"
            };
        }
        self.record(it.span.start, r, &it.arguments);
        self.record_arg_refs(&it.arguments);
        walk::walk_new_expression(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.record_const_read(it);
    }

    // a típus-pozíciók (TS annotáció, `typeof X` típus, `implements`), a JSX elem-név és a `export { X }` lista
    // nem olvassák a konstanst
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}

    fn visit_ts_type_name(&mut self, _it: &TSTypeName<'a>) {}

    fn visit_ts_class_implements(&mut self, _it: &TSClassImplements<'a>) {}

    fn visit_ts_interface_heritage(&mut self, _it: &TSInterfaceHeritage<'a>) {}

    fn visit_jsx_element_name(&mut self, _it: &JSXElementName<'a>) {}

    fn visit_export_specifier(&mut self, _it: &ExportSpecifier<'a>) {}

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        // `import(expr)` nem literál forrással: dinamikus jelölés (a literál import marad a régi `<expr>` sor)
        if !is_literal(&it.source) {
            let text = self.text(it.span);
            self.record_dynamic(it.span.start, &text);
            walk::walk_import_expression(self, it);
            return;
        }
        let mut args = Vec::new();
        let span = it.source.without_parentheses().span();
        args.push(self.docs.src_of(span.start, span.end, 60));
        for o in it.options.iter() {
            let s = o.without_parentheses().span();
            args.push(self.docs.src_of(s.start, s.end, 60));
        }
        // a szöveg-literál forrás feloldva: fájl- (`module_use`) vagy csomag-használat (`package_use`), mint a statikus importnál
        let mut r = Callee::expr();
        let mut from = None;
        if let Some(spec) = literal_string(&it.source) {
            let resolved = self.resolver.resolve(&spec, self.ctx.path);
            r.target = "import".to_string();
            r.category = categorize(&spec, "import", resolved.local);
            r.resolved = Some(format!("{}::default", resolved.display));
            from = (!resolved.local).then_some(spec);
        }
        let (container, caller) = (self.container.clone(), self.caller.clone());
        self.calls.push(
            Call::new(r.kind, r.target, r.category)
                .at(self.ctx.lines.line_of(it.span.start as usize))
                .within(Some(container), Some(caller))
                .resolved(r.resolved)
                .with_args(Some(args))
                .imported_from(from),
        );
        walk::walk_import_expression(self, it);
    }
}
