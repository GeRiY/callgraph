//! Kérés → modell adatfolyam (`flows`), metóduson belüli def-use: a kérés-kulcsok (`$request->input('x')`,
//! `->validated('x')`, `$request->x`, `request('x')`, `Arr::get($data, 'x')` …) és a helyi változókon át vezető láncok
//! nyelői a tulajdonság-írás (`$order->status = …`) és az ORM-tömbkulcs (`create([...])`, `fill`, `update`, …).
//!
//! Hamis biztos él helyett `maybe`: feltételes ág / ciklus, újra értékadott változó, átalakított érték. `extract` és
//! változó-változó esetén a metódus változói nem követhetők. Csak kérés-forrású tény keletkezik (kis index).

use std::collections::{HashMap, HashSet};

use mago_span::HasSpan;
use mago_syntax::cst::cst::*;
use mago_syntax::walker::{Walker, walk_program};

use super::FileVisitor;
use crate::lang::php::analysis::AnalysisContext;
use crate::lang::php::parser::ParsedFile;
use crate::model::{FileGraphBuilder, FlowFact, FlowSource};

/// A forrás-kifejezés legfeljebb ennyi karakter.
const MAX_TEXT: usize = 48;
/// Ezek a metódusok tömbkulcsot írnak a modellbe; az `*OrCreate` párnál a második argumentum.
const ARRAY_SINKS: [&str; 10] = [
    "create",
    "createQuietly",
    "forceCreate",
    "fill",
    "forceFill",
    "update",
    "updateQuietly",
    "updateOrCreate",
    "firstOrCreate",
    "firstOrNew",
];
/// Függvények, amelyek eredménye még a bemenet (átalakítva): `maybe` él.
const WRAPPERS: [&str; 16] = [
    "trim",
    "rtrim",
    "ltrim",
    "strtolower",
    "strtoupper",
    "ucfirst",
    "ucwords",
    "intval",
    "floatval",
    "boolval",
    "strval",
    "bcrypt",
    "strip_tags",
    "json_encode",
    "abs",
    "round",
];
/// Ezek a láncolt metódusok az értéket nem cserélik le.
const KEEPING: [&str; 9] = [
    "trim",
    "value",
    "toString",
    "lower",
    "upper",
    "toInteger",
    "toBoolean",
    "toDate",
    "squish",
];

/// A `flows` mezőt tölti.
#[derive(Debug, Default, Clone, Copy)]
pub struct FlowVisitor;

impl FileVisitor for FlowVisitor {
    fn visit(
        &self,
        parsed: &ParsedFile<'_>,
        _ctx: &mut AnalysisContext,
        builder: &mut FileGraphBuilder,
    ) {
        let mut state = State {
            parsed,
            containers: Vec::new(),
            scope: Scope {
                caller: "__top__".into(),
                ..Scope::default()
            },
            outer: Vec::new(),
            branch: 0,
            facts: Vec::new(),
        };
        walk_program(&Collector, parsed.program, &mut state);
        if state.facts.is_empty() {
            return;
        }
        // a fogadó-típusok csak akkor kellenek (második bejárás), ha van ismeretlen fogadójú tény
        let types = if state.facts.iter().any(|(_, at)| at.is_some()) {
            super::calls::receiver_types(parsed)
        } else {
            HashMap::new()
        };
        for (mut fact, at) in state.facts {
            if let Some(at) = at {
                fact.ty = types.get(&at).cloned();
            }
            builder.flow(fact);
        }
    }
}

/// Egy kérés-kulcsból származó érték.
#[derive(Debug, Clone)]
struct Src {
    key: String,
    text: String,
    line: u32,
    maybe: bool,
}

/// A kérés-adat egésze (`validated()`, `all()`, `safe()`).
#[derive(Debug, Clone)]
struct All {
    form: Option<String>,
    validated: bool,
    except: Vec<String>,
    text: String,
    line: u32,
    maybe: bool,
}

/// Egy tömb-érték: ismert kulcsok, az egész kérés-adat, és a nem kérésből felülírt kulcsok.
#[derive(Debug, Clone, Default)]
struct Arr {
    keys: Vec<(String, Src)>,
    all: Option<All>,
    over: Vec<String>,
}

impl Arr {
    fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.all.is_none() && self.over.is_empty()
    }

    fn drop_key(&mut self, key: &str) {
        self.keys.retain(|(k, _)| k != key);
        if let Some(all) = &mut self.all
            && !all.except.iter().any(|k| k == key)
        {
            all.except.push(key.to_owned());
        }
    }

    /// `array_merge(self, later)`: a későbbi kulcs nyer.
    fn merge(&mut self, later: Arr) {
        for key in &later.over {
            self.drop_key(key);
            self.over.push(key.clone());
        }
        for (key, src) in later.keys {
            self.keys.retain(|(k, _)| *k != key);
            self.keys.push((key, src));
        }
        if later.all.is_some() {
            self.all = later.all;
        }
    }

    fn pick(&self, key: &str, text: Option<(String, u32)>) -> Option<Src> {
        if let Some((_, src)) = self.keys.iter().find(|(k, _)| k == key) {
            return Some(src.clone());
        }
        let all = self.all.as_ref()?;
        if all.except.iter().any(|k| k == key) {
            return None;
        }
        let (text, line) = text.unwrap_or_else(|| (format!("{}['{key}']", all.text), all.line));
        Some(Src {
            key: key.to_owned(),
            text,
            line,
            maybe: all.maybe,
        })
    }
}

#[derive(Debug, Clone)]
enum Val {
    One(Src),
    Arr(Arr),
}

impl Val {
    fn doubt(&mut self) {
        match self {
            Val::One(src) => src.maybe = true,
            Val::Arr(arr) => {
                for (_, src) in &mut arr.keys {
                    src.maybe = true;
                }
                if let Some(all) = &mut arr.all {
                    all.maybe = true;
                }
            }
        }
    }
}

/// Egy metódus / függvény / closure változói.
#[derive(Debug, Clone, Default)]
struct Scope {
    caller: String,
    env: HashMap<String, Val>,
    /// A kérés-objektumot tartó változók (`$`-ral) → a FormRequest neve.
    requests: HashMap<String, Option<String>>,
    /// `$request`, ami nem a HTTP-kérés.
    foreign: HashSet<String>,
    /// `extract` / változó-változó: a változók nem követhetők.
    poisoned: bool,
}

struct State<'p, 'a> {
    parsed: &'p ParsedFile<'a>,
    containers: Vec<String>,
    scope: Scope,
    outer: Vec<Scope>,
    /// A nyitott feltételes ágak / ciklusok száma.
    branch: u32,
    /// A tény és a fogadó-típus kulcsa (ha a típust még fel kell oldani).
    facts: Vec<(FlowFact, Option<u32>)>,
}

/// A nyelő leírása.
struct Sink {
    on: String,
    ty: Option<String>,
    at: Option<u32>,
    via: String,
    line: u32,
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn short(name: &str) -> &str {
    name.trim_start_matches('?')
        .rsplit('\\')
        .next()
        .unwrap_or(name)
}

fn bare<'x, 'y>(e: &'x Expression<'y>) -> &'x Expression<'y> {
    e.unparenthesized()
}

fn literal(e: &Expression<'_>) -> Option<String> {
    match bare(e) {
        Expression::Literal(Literal::String(s)) => s.value.map(lossy),
        _ => None,
    }
}

fn nth<'x, 'y>(list: &'x ArgumentList<'y>, index: usize) -> Option<&'x Expression<'y>> {
    list.arguments.iter().nth(index).map(|a| match a {
        Argument::Positional(x) => x.value,
        Argument::Named(x) => x.value,
    })
}

fn selector(member: &ClassLikeMemberSelector<'_>) -> Option<String> {
    match member {
        ClassLikeMemberSelector::Identifier(m) => Some(lossy(m.value)),
        _ => None,
    }
}

/// Az argumentumokban felsorolt kulcsok (`only('a', 'b')`, `only(['a', 'b'])`); `None`, ha nem mind literál.
fn keys_of(list: &ArgumentList<'_>) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for index in 0..list.arguments.len() {
        let arg = nth(list, index)?;
        let elements = match bare(arg) {
            Expression::Array(a) => &a.elements,
            Expression::LegacyArray(a) => &a.elements,
            _ => {
                out.push(literal(arg)?);
                continue;
            }
        };
        for element in elements.iter() {
            let ArrayElement::Value(v) = element else {
                return None;
            };
            out.push(literal(v.value)?);
        }
    }
    Some(out)
}

/// `DB::table('x')->where(..)`: a lánc táblája.
fn table_of(e: &Expression<'_>) -> Option<String> {
    match bare(e) {
        Expression::Call(Call::StaticMethod(c)) => {
            let db = matches!(bare(c.class), Expression::Identifier(i) if short(&lossy(i.value())) == "DB");
            (db && selector(&c.method).as_deref() == Some("table"))
                .then(|| nth(&c.argument_list, 0).and_then(literal))
                .flatten()
        }
        Expression::Call(Call::Method(c)) => table_of(c.object),
        _ => None,
    }
}

impl State<'_, '_> {
    fn text(&self, node: &impl HasSpan) -> String {
        let text = self.parsed.text(node.span());
        let mut text = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace(" ->", "->");
        if text.chars().count() > MAX_TEXT {
            text = text.chars().take(MAX_TEXT).collect::<String>() + "…";
        }
        text
    }

    fn line(&self, node: &impl HasSpan) -> u32 {
        self.parsed.lines_of(node).0
    }

    /// A kérés-objektum-e a kifejezés; `Some(form)`.
    fn request(&self, e: &Expression<'_>) -> Option<Option<String>> {
        match bare(e) {
            Expression::Variable(Variable::Direct(v)) => {
                let name = lossy(v.name);
                if let Some(form) = self.scope.requests.get(&name) {
                    return Some(form.clone());
                }
                (name == "$request" && !self.scope.foreign.contains(&name)).then_some(None)
            }
            Expression::Access(Access::Property(p)) => {
                let this = matches!(bare(p.object), Expression::Variable(Variable::Direct(v)) if v.name == b"$this");
                (this && selector(&p.property).as_deref() == Some("request")).then_some(None)
            }
            Expression::Call(Call::Function(c)) => {
                let helper = matches!(bare(c.function), Expression::Identifier(i) if short(&lossy(i.value())) == "request");
                (helper && c.argument_list.arguments.is_empty()).then_some(None)
            }
            _ => None,
        }
    }

    fn one(&self, key: String, at: &impl HasSpan) -> Option<Val> {
        Some(Val::One(Src {
            key,
            text: self.text(at),
            line: self.line(at),
            maybe: false,
        }))
    }

    fn whole(&self, form: Option<String>, validated: bool, at: &impl HasSpan) -> Arr {
        Arr {
            all: Some(All {
                form,
                validated,
                except: Vec::new(),
                text: self.text(at),
                line: self.line(at),
                maybe: false,
            }),
            ..Arr::default()
        }
    }

    /// `…->validate([literál szabályok])` visszatérése: szabályonként a felső szintű kulcs (`a.b`, `a.*` → `a`); ha a
    /// tömb nem olvasható ki, a validált egész.
    fn validated_rules(
        &self,
        form: Option<String>,
        name: &str,
        rules: Option<&Expression<'_>>,
        at: &impl HasSpan,
    ) -> Arr {
        let elements: Option<Vec<&ArrayElement<'_>>> = match rules.map(bare) {
            Some(Expression::Array(a)) => Some(a.elements.iter().collect()),
            Some(Expression::LegacyArray(a)) => Some(a.elements.iter().collect()),
            _ => None,
        };
        let keys: Option<Vec<(String, u32)>> = elements.and_then(|elements| {
            elements
                .into_iter()
                .map(|element| match element {
                    ArrayElement::KeyValue(e) => Some((literal(e.key)?, self.line(e.key))),
                    _ => None,
                })
                .collect()
        });
        let Some(keys) = keys else {
            return self.whole(form, true, at);
        };
        let call = self.text(at);
        let head = call
            .find(name)
            .map_or(call.as_str(), |i| &call[..i + name.len()]);
        let mut arr = Arr::default();
        for (rule, line) in keys {
            let key = rule.split('.').next().unwrap_or_default().to_owned();
            if arr.keys.iter().any(|(known, _)| *known == key) {
                continue;
            }
            let src = Src {
                key: key.clone(),
                text: format!("{head}()['{key}']"),
                line,
                maybe: false,
            };
            arr.keys.push((key, src));
        }
        arr
    }
    /// `$request->név(args)`.
    fn request_call(
        &self,
        form: Option<String>,
        name: &str,
        args: &ArgumentList<'_>,
        at: &impl HasSpan,
    ) -> Option<Val> {
        let first = nth(args, 0);
        match name {
            "input" | "get" | "validated" | "string" | "str" | "integer" | "boolean" | "float"
            | "date" | "enum" | "array" | "query" | "post" | "file" => match first {
                Some(arg) => self.one(literal(arg)?, at),
                None => matches!(name, "input" | "validated" | "query" | "post")
                    .then(|| Val::Arr(self.whole(form, name == "validated", at))),
            },
            "all" if first.is_none() => Some(Val::Arr(self.whole(form, false, at))),
            "validate" | "validateWithBag" => {
                let rules = nth(args, usize::from(name == "validateWithBag"));
                Some(Val::Arr(self.validated_rules(form, name, rules, at)))
            }
            "safe" => Some(Val::Arr(self.whole(form, true, at))),
            "only" => {
                let keys = keys_of(args)?;
                // kulcsonkénti szöveg, mint a validált adatnál (`Request::only()['owner']`)
                let call = self.text(at);
                let head = call
                    .find("only(")
                    .map_or(call.as_str(), |i| &call[..i + "only".len()]);
                let mut arr = Arr::default();
                for key in keys {
                    let src = Src {
                        key: key.clone(),
                        text: format!("{head}()['{key}']"),
                        line: self.line(at),
                        maybe: false,
                    };
                    arr.keys.push((key, src));
                }
                Some(Val::Arr(arr))
            }
            "except" => {
                let mut arr = self.whole(form, false, at);
                if let Some(all) = &mut arr.all {
                    all.except = keys_of(args)?;
                }
                Some(Val::Arr(arr))
            }
            _ => None,
        }
    }

    /// Metódushívás egy kérés-tömbön (`$safe->only(..)`, `$request->safe()->except(..)`).
    fn arr_call(
        &self,
        mut arr: Arr,
        name: &str,
        args: &ArgumentList<'_>,
        at: &impl HasSpan,
    ) -> Option<Val> {
        match name {
            "all" | "toArray" => Some(Val::Arr(arr)),
            "only" => {
                let mut out = Arr::default();
                for key in keys_of(args)? {
                    if let Some(src) = arr.pick(&key, Some((self.text(at), self.line(at)))) {
                        out.keys.push((key, src));
                    }
                }
                Some(Val::Arr(out))
            }
            "except" => {
                for key in keys_of(args)? {
                    arr.drop_key(&key);
                }
                Some(Val::Arr(arr))
            }
            "merge" => {
                if let Some(Val::Arr(later)) = nth(args, 0).and_then(|a| self.classify(a)) {
                    arr.merge(later);
                }
                Some(Val::Arr(arr))
            }
            "input" | "get" | "string" | "str" | "integer" | "boolean" | "date" | "enum" => {
                let key = nth(args, 0).and_then(literal)?;
                arr.pick(&key, Some((self.text(at), self.line(at))))
                    .map(Val::One)
            }
            _ => None,
        }
    }

    /// Egy átalakító hívás első kérés-eredetű argumentuma, `maybe` jellel.
    fn wrapped(&self, args: &ArgumentList<'_>, at: &impl HasSpan) -> Option<Val> {
        (0..args.arguments.len()).find_map(|i| match self.classify(nth(args, i)?)? {
            Val::One(src) => Some(Val::One(Src {
                text: self.text(at),
                maybe: true,
                ..src
            })),
            Val::Arr(_) => None,
        })
    }

    fn elements(&self, elements: &[&ArrayElement<'_>]) -> Arr {
        let mut arr = Arr::default();
        for element in elements {
            match element {
                ArrayElement::KeyValue(e) => {
                    let Some(key) = literal(e.key) else {
                        continue;
                    };
                    match self.classify(e.value) {
                        Some(Val::One(src)) => {
                            arr.keys.retain(|(k, _)| *k != key);
                            arr.keys.push((key, src));
                        }
                        _ => {
                            arr.drop_key(&key);
                            arr.over.push(key);
                        }
                    }
                }
                ArrayElement::Variadic(e) => {
                    if let Some(Val::Arr(later)) = self.classify(e.value) {
                        arr.merge(later);
                    }
                }
                _ => {}
            }
        }
        arr
    }

    /// A kifejezés kérés-eredete (`None`: nem követhető / nem kérésből jön).
    fn classify(&self, e: &Expression<'_>) -> Option<Val> {
        let e = bare(e);
        match e {
            Expression::Variable(Variable::Direct(v)) => {
                self.scope.env.get(&lossy(v.name)).cloned()
            }
            Expression::Access(Access::Property(p)) => {
                let name = selector(&p.property)?;
                if self.request(p.object).is_some() {
                    return self.one(name, e);
                }
                match self.classify(p.object)? {
                    Val::Arr(arr) => arr
                        .pick(&name, Some((self.text(e), self.line(e))))
                        .map(Val::One),
                    Val::One(_) => None,
                }
            }
            Expression::ArrayAccess(a) => {
                let key = literal(a.index)?;
                if self.request(a.array).is_some() {
                    return self.one(key, e);
                }
                match self.classify(a.array)? {
                    Val::Arr(arr) => arr.pick(&key, None).map(Val::One),
                    Val::One(_) => None,
                }
            }
            Expression::Array(a) => {
                let arr = self.elements(&a.elements.iter().collect::<Vec<_>>());
                (!arr.is_empty()).then_some(Val::Arr(arr))
            }
            Expression::LegacyArray(a) => {
                let arr = self.elements(&a.elements.iter().collect::<Vec<_>>());
                (!arr.is_empty()).then_some(Val::Arr(arr))
            }
            Expression::UnaryPrefix(u) => {
                if matches!(u.operator, UnaryPrefixOperator::Not(_)) {
                    None
                } else {
                    self.classify(u.operand)
                }
            }
            Expression::Binary(b) => match b.operator {
                BinaryOperator::NullCoalesce(_) => {
                    let mut val = self.classify(b.lhs).or_else(|| self.classify(b.rhs))?;
                    val.doubt();
                    Some(val)
                }
                BinaryOperator::Addition(_) => {
                    // `a + b`: a bal oldal kulcsa nyer
                    match (self.classify(b.lhs), self.classify(b.rhs)) {
                        (Some(Val::Arr(left)), Some(Val::Arr(mut right))) => {
                            right.merge(left);
                            Some(Val::Arr(right))
                        }
                        (Some(one @ Val::Arr(_)), _) | (_, Some(one @ Val::Arr(_))) => Some(one),
                        _ => None,
                    }
                }
                _ => None,
            },
            Expression::Conditional(c) => {
                let then = c.then.and_then(|then| self.classify(then));
                let mut val = then.or_else(|| self.classify(c.r#else))?;
                val.doubt();
                Some(val)
            }
            Expression::Call(Call::Function(c)) => {
                let Expression::Identifier(i) = bare(c.function) else {
                    return None;
                };
                let name = lossy(i.value());
                match short(&name) {
                    "request" => self.one(nth(&c.argument_list, 0).and_then(literal)?, e),
                    "data_get" => self.array_get(&c.argument_list, e),
                    "array_merge" => {
                        let mut arr = Arr::default();
                        for index in 0..c.argument_list.arguments.len() {
                            if let Some(Val::Arr(later)) =
                                nth(&c.argument_list, index).and_then(|a| self.classify(a))
                            {
                                arr.merge(later);
                            }
                        }
                        (!arr.is_empty()).then_some(Val::Arr(arr))
                    }
                    wrapper if WRAPPERS.contains(&wrapper) => self.wrapped(&c.argument_list, e),
                    _ => None,
                }
            }
            Expression::Call(Call::StaticMethod(c)) => {
                let Expression::Identifier(i) = bare(c.class) else {
                    return None;
                };
                let class = lossy(i.value());
                let name = selector(&c.method)?;
                match short(&class) {
                    "Arr" if name == "get" => self.array_get(&c.argument_list, e),
                    "Request" => self.request_call(None, &name, &c.argument_list, e),
                    "Str" | "Carbon" | "Hash" => self.wrapped(&c.argument_list, e),
                    _ => None,
                }
            }
            Expression::Call(Call::Method(c)) => {
                self.method_value(c.object, &c.method, &c.argument_list, e)
            }
            Expression::Call(Call::NullSafeMethod(c)) => {
                self.method_value(c.object, &c.method, &c.argument_list, e)
            }
            _ => None,
        }
    }

    fn method_value(
        &self,
        object: &Expression<'_>,
        method: &ClassLikeMemberSelector<'_>,
        args: &ArgumentList<'_>,
        at: &Expression<'_>,
    ) -> Option<Val> {
        let name = selector(method)?;
        if let Some(form) = self.request(object) {
            return self.request_call(form, &name, args, at);
        }
        match self.classify(object)? {
            Val::Arr(arr) => self.arr_call(arr, &name, args, at),
            Val::One(mut src) => {
                src.text = self.text(at);
                src.maybe |= !KEEPING.contains(&name.as_str());
                Some(Val::One(src))
            }
        }
    }

    fn array_get(&self, args: &ArgumentList<'_>, at: &Expression<'_>) -> Option<Val> {
        let key = nth(args, 1).and_then(literal)?;
        match self.classify(nth(args, 0)?)? {
            Val::Arr(arr) => arr
                .pick(&key, Some((self.text(at), self.line(at))))
                .map(Val::One),
            Val::One(_) => None,
        }
    }

    fn push(&mut self, sink: &Sink, src: FlowSource, prop: &str, from: (&str, u32), maybe: bool) {
        let fact = FlowFact {
            container: self.containers.last().cloned(),
            caller: self.scope.caller.clone(),
            line: from.1,
            text: from.0.to_owned(),
            to: sink.line,
            src,
            on: sink.on.clone(),
            ty: sink.ty.clone(),
            via: sink.via.clone(),
            prop: prop.to_owned(),
            maybe: maybe || self.branch > 0,
        };
        self.facts.push((fact, sink.at));
    }

    /// Egy érték a nyelőbe: tulajdonságnál (`prop`) egy kulcs, tömb-nyelőnél kulcsonként (vagy az egész).
    fn emit(&mut self, sink: &Sink, val: Val, prop: Option<&str>) {
        match (val, prop) {
            (Val::One(src), Some(prop)) => {
                let key = FlowSource::Key(src.key);
                self.push(sink, key, prop, (&src.text, src.line), src.maybe);
            }
            (Val::Arr(arr), Some(prop)) => {
                if let Some(all) = arr.all {
                    let source = FlowSource::All {
                        form: all.form,
                        validated: all.validated,
                        except: all.except,
                    };
                    self.push(sink, source, prop, (&all.text, all.line), all.maybe);
                }
            }
            (Val::Arr(arr), None) => {
                for (key, src) in arr.keys {
                    let source = FlowSource::Key(src.key);
                    self.push(sink, source, &key, (&src.text, src.line), src.maybe);
                }
                if let Some(all) = arr.all {
                    let source = FlowSource::All {
                        form: all.form,
                        validated: all.validated,
                        except: all.except,
                    };
                    self.push(sink, source, "", (&all.text, all.line), all.maybe);
                }
            }
            (Val::One(_), None) => {}
        }
    }

    /// `$x->név([...])`.
    fn method_sink(
        &mut self,
        object: &Expression<'_>,
        method: &ClassLikeMemberSelector<'_>,
        args: &ArgumentList<'_>,
    ) {
        let Some(name) = selector(method) else {
            return;
        };
        if !ARRAY_SINKS.contains(&name.as_str()) || self.request(object).is_some() {
            return;
        }
        let Some(val) = self.sink_argument(&name, args) else {
            return;
        };
        let on = match bare(object) {
            Expression::Variable(Variable::Direct(v)) => lossy(v.name),
            Expression::Access(Access::Property(p)) => self.text(p),
            Expression::Call(Call::Method(c)) => {
                format!("{}()", selector(&c.method).unwrap_or_default())
            }
            _ => "…".to_owned(),
        };
        let table = table_of(object);
        let this = on == "$this";
        let ty = match &table {
            Some(table) => Some(format!("table:{table}")),
            None if this => self.containers.last().cloned(),
            None => None,
        };
        let at = (table.is_none() && !this).then(|| method.span().start.offset);
        let sink = Sink {
            on,
            ty,
            at,
            via: name,
            line: self.line(method),
        };
        self.emit(&sink, val, None);
    }

    fn sink_argument(&self, name: &str, args: &ArgumentList<'_>) -> Option<Val> {
        let index = usize::from(matches!(
            name,
            "updateOrCreate" | "firstOrCreate" | "firstOrNew"
        ));
        match self.classify(nth(args, index)?)? {
            Val::One(_) => None,
            arr => Some(arr),
        }
    }

    fn enter(&mut self, caller: Option<String>, params: &[&FunctionLikeParameter<'_>]) {
        let mut scope = match &caller {
            Some(caller) => Scope {
                caller: caller.clone(),
                ..Scope::default()
            },
            // closure / nyíl-függvény: a külső változók látszanak
            None => self.scope.clone(),
        };
        for param in params {
            let name = lossy(param.variable.name);
            let hint = param
                .hint
                .as_ref()
                .map(|hint| self.parsed.text(hint.span()));
            let class = hint.as_deref().map(short);
            scope.env.remove(&name);
            scope.requests.remove(&name);
            let request = match (name.as_str(), class) {
                ("$request", None) | (_, Some("Request")) => Some(None),
                ("$request", Some(class)) if class.ends_with("Request") => {
                    Some(Some(class.to_owned()))
                }
                _ => None,
            };
            match request {
                Some(form) => {
                    scope.foreign.remove(&name);
                    scope.requests.insert(name, form);
                }
                None if name == "$request" => {
                    scope.foreign.insert(name);
                }
                None => {}
            }
        }
        self.outer.push(std::mem::replace(&mut self.scope, scope));
    }

    fn leave(&mut self) {
        if let Some(scope) = self.outer.pop() {
            self.scope = scope;
        }
    }

    fn assign(&mut self, name: String, rhs: &Expression<'_>) {
        if let Some(form) = self.request(rhs) {
            self.scope.foreign.remove(&name);
            self.scope.env.remove(&name);
            self.scope.requests.insert(name, form);
            return;
        }
        // a csak nem-kérés értékekből álló tömb nem követendő
        let val = self
            .classify(rhs)
            .filter(|val| !matches!(val, Val::Arr(a) if a.keys.is_empty() && a.all.is_none()));
        self.scope.requests.remove(&name);
        if name == "$request" {
            self.scope.foreign.insert(name.clone());
        }
        if self.scope.poisoned {
            return;
        }
        let previous = self.scope.env.remove(&name);
        match val {
            Some(mut val) => {
                if previous.is_some() || self.branch > 0 {
                    val.doubt();
                }
                self.scope.env.insert(name, val);
            }
            None => {
                // ágban felülírva: a kérés-érték megmarad, de bizonytalan
                if let Some(mut previous) = previous.filter(|_| self.branch > 0) {
                    previous.doubt();
                    self.scope.env.insert(name, previous);
                }
            }
        }
    }

    /// `$data['kulcs'] = …`.
    fn assign_key(&mut self, name: &str, key: &str, rhs: &Expression<'_>) {
        let val = self.classify(rhs);
        let branch = self.branch > 0;
        let Some(Val::Arr(arr)) = self.scope.env.get_mut(name) else {
            return;
        };
        match val {
            Some(Val::One(mut src)) => {
                src.maybe |= branch;
                arr.keys.retain(|(k, _)| k != key);
                arr.keys.push((key.to_owned(), src));
            }
            _ if branch => {
                if let Some(val) = self.scope.env.get_mut(name) {
                    val.doubt();
                }
            }
            _ => arr.drop_key(key),
        }
    }

    fn property_write(&mut self, access: &PropertyAccess<'_>, rhs: &Expression<'_>) {
        let Some(prop) = selector(&access.property) else {
            return;
        };
        if self.request(access.object).is_some() {
            return;
        }
        let Some(val) = self.classify(rhs) else {
            return;
        };
        let on = self.text(access.object);
        let this = on == "$this";
        let sink = Sink {
            on,
            ty: this.then(|| self.containers.last().cloned()).flatten(),
            at: (!this).then(|| access.span().start.offset),
            via: String::new(),
            line: self.line(access),
        };
        self.emit(&sink, val, Some(&prop));
    }
}

struct Collector;

impl<'ast, 'arena, 'p, 'a> Walker<'ast, 'arena, State<'p, 'a>> for Collector {
    fn walk_in_class(&self, n: &'ast Class<'arena>, s: &mut State<'p, 'a>) {
        s.containers.push(lossy(n.name.value));
    }
    fn walk_out_class(&self, _: &'ast Class<'arena>, s: &mut State<'p, 'a>) {
        s.containers.pop();
    }
    fn walk_in_trait(&self, n: &'ast Trait<'arena>, s: &mut State<'p, 'a>) {
        s.containers.push(lossy(n.name.value));
    }
    fn walk_out_trait(&self, _: &'ast Trait<'arena>, s: &mut State<'p, 'a>) {
        s.containers.pop();
    }
    fn walk_in_anonymous_class(&self, _: &'ast AnonymousClass<'arena>, s: &mut State<'p, 'a>) {
        s.containers.push("<anonymous>".into());
    }
    fn walk_out_anonymous_class(&self, _: &'ast AnonymousClass<'arena>, s: &mut State<'p, 'a>) {
        s.containers.pop();
    }

    fn walk_in_method(&self, n: &'ast Method<'arena>, s: &mut State<'p, 'a>) {
        let params: Vec<_> = n.parameter_list.parameters.iter().collect();
        s.enter(Some(lossy(n.name.value)), &params);
    }
    fn walk_out_method(&self, _: &'ast Method<'arena>, s: &mut State<'p, 'a>) {
        s.leave();
    }
    fn walk_in_function(&self, n: &'ast Function<'arena>, s: &mut State<'p, 'a>) {
        let params: Vec<_> = n.parameter_list.parameters.iter().collect();
        s.enter(Some(lossy(n.name.value)), &params);
    }
    fn walk_out_function(&self, _: &'ast Function<'arena>, s: &mut State<'p, 'a>) {
        s.leave();
    }
    fn walk_in_closure(&self, n: &'ast Closure<'arena>, s: &mut State<'p, 'a>) {
        let params: Vec<_> = n.parameter_list.parameters.iter().collect();
        s.enter(None, &params);
    }
    fn walk_out_closure(&self, _: &'ast Closure<'arena>, s: &mut State<'p, 'a>) {
        s.leave();
    }
    fn walk_in_arrow_function(&self, n: &'ast ArrowFunction<'arena>, s: &mut State<'p, 'a>) {
        let params: Vec<_> = n.parameter_list.parameters.iter().collect();
        s.enter(None, &params);
    }
    fn walk_out_arrow_function(&self, _: &'ast ArrowFunction<'arena>, s: &mut State<'p, 'a>) {
        s.leave();
    }

    fn walk_in_if(&self, _: &'ast If<'arena>, s: &mut State<'p, 'a>) {
        s.branch += 1;
    }
    fn walk_out_if(&self, _: &'ast If<'arena>, s: &mut State<'p, 'a>) {
        s.branch -= 1;
    }
    fn walk_in_foreach(&self, _: &'ast Foreach<'arena>, s: &mut State<'p, 'a>) {
        s.branch += 1;
    }
    fn walk_out_foreach(&self, _: &'ast Foreach<'arena>, s: &mut State<'p, 'a>) {
        s.branch -= 1;
    }
    fn walk_in_for(&self, _: &'ast For<'arena>, s: &mut State<'p, 'a>) {
        s.branch += 1;
    }
    fn walk_out_for(&self, _: &'ast For<'arena>, s: &mut State<'p, 'a>) {
        s.branch -= 1;
    }
    fn walk_in_while(&self, _: &'ast While<'arena>, s: &mut State<'p, 'a>) {
        s.branch += 1;
    }
    fn walk_out_while(&self, _: &'ast While<'arena>, s: &mut State<'p, 'a>) {
        s.branch -= 1;
    }
    fn walk_in_switch(&self, _: &'ast Switch<'arena>, s: &mut State<'p, 'a>) {
        s.branch += 1;
    }
    fn walk_out_switch(&self, _: &'ast Switch<'arena>, s: &mut State<'p, 'a>) {
        s.branch -= 1;
    }
    fn walk_in_match(&self, _: &'ast Match<'arena>, s: &mut State<'p, 'a>) {
        s.branch += 1;
    }
    fn walk_out_match(&self, _: &'ast Match<'arena>, s: &mut State<'p, 'a>) {
        s.branch -= 1;
    }
    fn walk_in_try_catch_clause(&self, _: &'ast TryCatchClause<'arena>, s: &mut State<'p, 'a>) {
        s.branch += 1;
    }
    fn walk_out_try_catch_clause(&self, _: &'ast TryCatchClause<'arena>, s: &mut State<'p, 'a>) {
        s.branch -= 1;
    }

    fn walk_in_assignment(&self, n: &'ast Assignment<'arena>, s: &mut State<'p, 'a>) {
        if !n.operator.is_assign() {
            return;
        }
        match bare(n.lhs) {
            Expression::Variable(Variable::Direct(v)) => s.assign(lossy(v.name), n.rhs),
            Expression::Variable(_) => {
                s.scope.poisoned = true;
                s.scope.env.clear();
            }
            Expression::ArrayAccess(a) => {
                if let (Expression::Variable(Variable::Direct(v)), Some(key)) =
                    (bare(a.array), literal(a.index))
                {
                    s.assign_key(&lossy(v.name), &key, n.rhs);
                }
            }
            Expression::Access(Access::Property(access)) => s.property_write(access, n.rhs),
            _ => {}
        }
    }

    fn walk_in_unset(&self, n: &'ast Unset<'arena>, s: &mut State<'p, 'a>) {
        for value in n.values.iter() {
            if let Expression::ArrayAccess(a) = bare(value)
                && let Expression::Variable(Variable::Direct(v)) = bare(a.array)
                && let Some(key) = literal(a.index)
                && s.branch == 0
                && let Some(Val::Arr(arr)) = s.scope.env.get_mut(&lossy(v.name))
            {
                arr.drop_key(&key);
            }
        }
    }

    fn walk_in_function_call(&self, n: &'ast FunctionCall<'arena>, s: &mut State<'p, 'a>) {
        if matches!(bare(n.function), Expression::Identifier(i) if short(&lossy(i.value())) == "extract")
        {
            s.scope.poisoned = true;
            s.scope.env.clear();
        }
    }

    fn walk_in_method_call(&self, n: &'ast MethodCall<'arena>, s: &mut State<'p, 'a>) {
        s.method_sink(n.object, &n.method, &n.argument_list);
    }
    fn walk_in_null_safe_method_call(
        &self,
        n: &'ast NullSafeMethodCall<'arena>,
        s: &mut State<'p, 'a>,
    ) {
        s.method_sink(n.object, &n.method, &n.argument_list);
    }
    fn walk_in_static_method_call(&self, n: &'ast StaticMethodCall<'arena>, s: &mut State<'p, 'a>) {
        let Some(name) = selector(&n.method) else {
            return;
        };
        if !ARRAY_SINKS.contains(&name.as_str()) {
            return;
        }
        let class = match bare(n.class) {
            Expression::Identifier(i) => Some(short(&lossy(i.value())).to_owned()),
            Expression::Self_(_) | Expression::Static(_) => s.containers.last().cloned(),
            _ => None,
        };
        let Some(class) = class else {
            return;
        };
        let Some(val) = s.sink_argument(&name, &n.argument_list) else {
            return;
        };
        let sink = Sink {
            on: class.clone(),
            ty: Some(class),
            at: None,
            via: name,
            line: s.line(&n.method),
        };
        s.emit(&sink, val, None);
    }
}

#[cfg(test)]
mod tests {
    use crate::lang::php::PhpBackend;
    use crate::model::{FlowFact, FlowSource};

    fn facts(body: &str) -> Vec<FlowFact> {
        let source = format!(
            "<?php\nclass C {{\n public function f(StoreOrderRequest $request, Order $order) {{\n{body}\n }}\n}}\n"
        );
        PhpBackend::with_defaults()
            .analyze_source("C.php", source.as_bytes())
            .graph
            .flows
    }

    /// `(kulcs|*, cél, maybe)`.
    fn edges(body: &str) -> Vec<(String, String, bool)> {
        facts(body)
            .into_iter()
            .map(|f| {
                let key = match f.src {
                    FlowSource::Key(key) => key,
                    FlowSource::All { .. } => "*".to_owned(),
                };
                (key, f.prop, f.maybe)
            })
            .collect()
    }

    fn edge(key: &str, prop: &str, maybe: bool) -> (String, String, bool) {
        (key.to_owned(), prop.to_owned(), maybe)
    }

    #[test]
    fn every_source_form_reaches_a_property() {
        for source in [
            "$request->input('s')",
            "$request->get('s')",
            "$request->validated('s')",
            "$request->string('s')",
            "$request->integer('s')",
            "$request->s",
            "$request['s']",
            "request('s')",
            "request()->s",
            "request()->input('s')",
            "Arr::get($request->validated(), 's')",
            "(int) $request->s",
            "$request->validated()['s']",
            "$request->safe()->s",
        ] {
            let found = edges(&format!("$order->status = {source};"));
            assert_eq!(found, vec![edge("s", "status", false)], "{source}");
        }
    }

    #[test]
    fn array_sinks_map_keys_to_columns() {
        assert_eq!(
            edges("Order::create(['title' => $request->name, 'x' => 1]);"),
            vec![edge("name", "title", false)]
        );
        for call in [
            "Order::create($request->only(['a', 'b']));",
            "$order->fill($request->only('a', 'b'));",
            "$order->update($request->safe()->only(['a', 'b']));",
            "Order::updateOrCreate(['id' => 1], $request->only(['a', 'b']));",
            "$order->forceFill($request->only(['a', 'b']));",
        ] {
            assert_eq!(
                edges(call),
                vec![edge("a", "a", false), edge("b", "b", false)],
                "{call}"
            );
        }
        let all = facts("Order::create($request->validated());");
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].ty.as_deref(), Some("Order"));
        assert_eq!(all[0].prop, "");
        assert_eq!(
            all[0].src,
            FlowSource::All {
                form: Some("StoreOrderRequest".into()),
                validated: true,
                except: Vec::new()
            }
        );
    }

    #[test]
    fn alias_chains_keep_the_source_line_and_merge_overrides() {
        let found = facts("$s = $request->input('status');\n$t = $s;\n$order->status = $t;");
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].line, found[0].to), (4, 6));
        assert_eq!(found[0].text, "$request->input('status')");
        assert!(!found[0].maybe);
        assert!(found[0].ty.as_deref().is_some_and(|t| t.ends_with("Order")));
        let data = facts(
            "$data = $request->validated();\n$data['user_id'] = 1;\nOrder::create(array_merge($data, ['status' => 'new']));",
        );
        let FlowSource::All { except, .. } = &data[0].src else {
            panic!("{data:?}");
        };
        assert_eq!(except, &["user_id".to_owned(), "status".to_owned()]);
    }

    #[test]
    fn branches_reassignment_and_transforms_are_maybe() {
        for body in [
            "if ($request->x) { $order->status = $request->status; }",
            "$s = 'open';\nif ($c) { $s = $request->status; }\n$order->status = $s;",
            "$s = $request->status;\nif ($c) { $s = 'closed'; }\n$order->status = $s;",
            "$order->status = $request->status ?? 'open';",
            "$order->status = Hash::make($request->status);",
            "foreach ($rows as $r) { $order->status = $request->status; }",
        ] {
            assert_eq!(edges(body), vec![edge("status", "status", true)], "{body}");
        }
    }

    #[test]
    fn untraceable_and_non_request_values_give_nothing() {
        for body in [
            "$order->status = 'open';",
            "$order->status = $other->status;",
            "extract($request->all());\n$s = $request->s;\n$order->status = $s;",
            "Order::create(compact('status'));",
            "$$name = $request->s;\n$order->status = $x;",
            "$s = $request->s;\n$s = 'x';\n$order->status = $s;",
            "$order->status = User::find($request->id);",
            "$client->post($request->all());",
            "$request = new Client();\n$order->status = $request->status;",
        ] {
            assert_eq!(edges(body), Vec::new(), "{body}");
        }
    }
}
