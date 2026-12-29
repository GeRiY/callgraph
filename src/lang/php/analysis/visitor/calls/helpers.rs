use super::state::State;
use crate::lang::php::{
    analysis::{
        NameResolver,
        docblock::{class_type, doc_comment_before, element_class, var_tags},
        type_tracker::TypeTracker,
    },
    eloquent::{ARG_LINK, MANY_MARK},
    parser::ParsedFile,
    printer::{Printer, lossy, strip_expr as strip},
};
use crate::model::Call;
use mago_span::HasSpan;
use mago_syntax::cst::Call as AstCall;
use mago_syntax::cst::*;
use std::collections::{HashMap, HashSet};

pub(super) struct Collector<'p, 'a> {
    pub(super) parsed: &'p ParsedFile<'a>,
}

impl Collector<'_, '_> {
    pub(super) fn push(&self, s: &mut State, n: &impl HasSpan, k: &str, t: String) -> usize {
        let in_loop = s.in_loop(n.span().start.offset);
        s.calls.push(Call {
            in_loop,
            handler: None,
            from: None,
            container: s.container.clone(),
            caller: Some(s.caller.clone().unwrap_or_else(|| "__top__".into())),
            line: self.parsed.lines_of(n).0,
            end_line: None,
            kind: k.into(),
            target: t,
            resolved: None,
            on: None,
            category: String::new(),
            args: None,
        });
        s.calls.len() - 1
    }

    /// `X::class` (`method == None`) vagy `[X::class, 'm']` (`X::m`): osztály- / hívható-hivatkozás, nem hívás
    /// (`handler`): a `--grep`, a `locate` és a hívó-lista látja, a `(ref)` jelöli.
    pub(super) fn class_ref(
        &self,
        s: &mut State,
        n: &impl HasSpan,
        class: &str,
        method: Option<&str>,
    ) {
        if ["self", "static", "parent"]
            .iter()
            .any(|own| class.eq_ignore_ascii_case(own))
        {
            return;
        }
        let shown = class.trim_start_matches('\\');
        let resolved = s.resolver.resolve_class(class);
        let (target, resolved) = match method {
            Some(m) => (format!("{shown}::{m}"), format!("{resolved}::{m}")),
            None => (shown.to_string(), resolved),
        };
        let x = self.push(s, n, "class_ref", target);
        s.calls[x].resolved = Some(resolved);
        s.calls[x].handler = Some(true);
    }

    /// `[X::class, 'method']`: a hívható-tömb metódus-hivatkozás (`X::method`).
    pub(super) fn callable_pair<'x, 'y: 'x>(
        &self,
        s: &mut State,
        n: &impl HasSpan,
        elements: impl Iterator<Item = &'x ArrayElement<'y>>,
    ) {
        let items: Vec<_> = elements.collect();
        let [ArrayElement::Value(first), ArrayElement::Value(second)] = items.as_slice() else {
            return;
        };
        let (Expression::Access(Access::ClassConstant(c)), Expression::Literal(Literal::String(m))) =
            (strip(first.value), strip(second.value))
        else {
            return;
        };
        let is_class =
            matches!(&c.constant, ClassLikeConstantSelector::Identifier(k) if k.value == b"class");
        let method = m.value.map(lossy).filter(|m| !m.is_empty());
        if let (true, Some(class), Some(method)) = (is_class, self.class(c.class), method) {
            self.class_ref(s, n, &class, Some(&method));
        }
    }

    /// `Route::get('/x', X::class)`: az invokálható controller `X::__invoke` hivatkozás.
    pub(super) fn invokable_route(
        &self,
        s: &mut State,
        n: &StaticMethodCall<'_>,
        class: &str,
        method: &str,
    ) {
        if class.trim_start_matches('\\').rsplit('\\').next() != Some("Route") {
            return;
        }
        let position = match method.to_ascii_lowercase().as_str() {
            "get" | "post" | "put" | "patch" | "delete" | "options" | "any" => 1,
            "match" => 2,
            _ => return,
        };
        let Some(Argument::Positional(arg)) = n.argument_list.arguments.iter().nth(position) else {
            return;
        };
        if let Expression::Access(Access::ClassConstant(c)) = strip(arg.value)
            && matches!(&c.constant, ClassLikeConstantSelector::Identifier(k) if k.value == b"class")
            && let Some(class) = self.class(c.class)
        {
            self.class_ref(s, arg.value, &class, Some("__invoke"));
        }
    }

    pub(super) fn args(&self, l: &ArgumentList<'_>) -> Option<Vec<String>> {
        if l.arguments.is_empty() {
            return None;
        }
        let mut p = Printer::new(self.parsed);
        Some(
            l.arguments
                .iter()
                .map(|a| {
                    p.indent = 0;
                    let e = match a {
                        Argument::Positional(x) => x.value,
                        Argument::Named(x) => x.value,
                    };
                    let s = p.expr(e);
                    if s.chars().count() > 60 {
                        format!("{}…", s.chars().take(60).collect::<String>())
                    } else {
                        s
                    }
                })
                .collect(),
        )
    }

    pub(super) fn class(&self, e: &Expression<'_>) -> Option<String> {
        match strip(e) {
            // a vezető `\` marad: a feloldásnál a teljesen minősített név globális (`resolve_class`)
            Expression::Identifier(i) => Some(lossy(i.value())),
            Expression::Self_(x) | Expression::Static(x) | Expression::Parent(x) => {
                Some(self.parsed.text(x.span()))
            }
            _ => None,
        }
    }

    fn receiver_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        match strip(e) {
            Expression::Variable(Variable::Direct(v)) => s.tracker.type_of(&lossy(v.name)),
            Expression::Access(Access::Property(p)) => {
                let Expression::Variable(Variable::Direct(v)) = strip(p.object) else {
                    return None;
                };
                let ClassLikeMemberSelector::Identifier(i) = &p.property else {
                    return None;
                };
                let name = lossy(i.value);
                if v.name != b"$this" {
                    // `$x->book`: az `$x` típusa `@property`-vel deklarálja
                    return self.doc_property_type(s, p.object, &name);
                }
                s.tracker
                    .type_of(&format!("this->{name}"))
                    .or_else(|| s.tracker.type_of(name.trim_start_matches('$')))
            }
            // `app(Foo::class)->bar()`, `resolve(Foo::class)->bar()`: a konténerből kért példány
            Expression::Call(_) => self
                .container_type(s, e)
                .or_else(|| self.this_call_type(s, e))
                .or_else(|| self.builtin_return_type(s, e))
                .or_else(|| self.element_call_type(s, e)),
            // `(new Foo())->bar()`, `new Foo()->bar()`: a példányosított osztály, mint a `$x = new Foo` változóé
            Expression::Instantiation(i) => {
                self.class(i.class).map(|c| s.resolver.resolve_class(&c))
            }
            _ => None,
        }
    }

    /// A jól ismert Laravel homlokzatok / építők beépített visszatérési típusa: az `Http` homlokzat építő-hívásai
    /// (`Http::timeout(10)`, `Http::withHeaders([...])`) és a `PendingRequest` építő-metódusai a `PendingRequest`-et adják,
    /// így a lánc végi `->post($url)` a `PendingRequest::post`-ra oldódik (a kérés-ige, nem a válasz metódusa).
    pub(super) fn builtin_return_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        match strip(e) {
            Expression::Call(AstCall::StaticMethod(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                (self.is_facade(s, c.class, HTTP_FACADE) && is_pending_builder(&lossy(m.value)))
                    .then(|| PENDING_REQUEST.to_owned())
            }
            Expression::Call(AstCall::Method(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let ty = self.receiver_type(s, c.object)?;
                (ty.trim_start_matches('\\') == PENDING_REQUEST
                    && is_pending_builder(&lossy(m.value)))
                .then(|| PENDING_REQUEST.to_owned())
            }
            _ => None,
        }
    }

    /// A láncolt hívás fogadójának késleltetett típusa: a lánc kezdete `Ns\X::make`, utána a metódusnevek
    /// (`Ns\X::make>id>ga`). A visszatérési típusokat az index oldja fel (a deklaráló fájl lehet másik).
    pub(super) fn chain_ref(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        // `Auth::user()`, `auth()->user()`, `$request->user()`: a felhasználó-modell (az index oldja fel)
        if self.is_auth_user(s, e) {
            return Some(crate::model::AUTH_USER_ROOT.to_owned());
        }
        match strip(e) {
            Expression::Call(AstCall::StaticMethod(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let class = self.class(c.class)?;
                let link = self.chain_link(s, lossy(m.value), &c.argument_list);
                Some(format!("{}::{link}", s.resolver.resolve_class(&class)))
            }
            Expression::Call(AstCall::Method(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let name = lossy(m.value);
                let link = self.chain_link(s, name, &c.argument_list);
                if !self.hinted_builder(s, c.object)
                    && let Some(ty) = self.receiver_type(s, c.object)
                {
                    return Some(format!("{ty}::{link}"));
                }
                if matches!(strip(c.object), Expression::Variable(Variable::Direct(v)) if v.name == b"$this")
                {
                    return Some(format!("{}::{link}", s.resolver.resolve_class("self")));
                }
                let base = self.chain_ref(s, c.object)?;
                Some(format!("{base}>{link}"))
            }
            // `$item->product->isInStock()`: a fogadó egy típusos modell reláció-property-je
            Expression::Access(Access::Property(_)) => self.relation_chain(s, e, '.'),
            // `$m = $this->effects->mailer; $m->send()`: a változó a property késleltetett lánc-típusát hordozza
            Expression::Variable(Variable::Direct(v)) => {
                let name = lossy(v.name);
                s.relation_vars
                    .get(&name)
                    .or_else(|| s.return_vars.get(&name))
                    .cloned()
            }
            // `create_user()->m()`: a függvény deklarált visszatérési típusa (a jelöltek sorrendben)
            Expression::Call(AstCall::Function(f)) => {
                let Expression::Identifier(i) = strip(f.function) else {
                    return None;
                };
                Some(format!(
                    "@fn::{}",
                    self.function_candidates(s, &lossy(i.value())).join(",")
                ))
            }
            _ => None,
        }
    }

    /// A lánc egy szeme: a metódusnév, `~`-gel, ha az argumentumai miatt nem egy modellt ad: `find` tömbbel vagy
    /// nem bizonyítottan skalár értékkel (`find($ids)`), illetve `factory(3)`.
    pub(super) fn chain_link(&self, s: &State, name: String, args: &ArgumentList<'_>) -> String {
        let lower = name.to_ascii_lowercase();
        let many = match lower.as_str() {
            "factory" | "random" | "pop" | "shift" => !args.arguments.is_empty(),
            _ if lower.starts_with("find") => !args.arguments.iter().next().is_some_and(|arg| {
                let value = match arg {
                    Argument::Positional(x) if x.ellipsis.is_none() => x.value,
                    Argument::Named(x) => x.value,
                    Argument::Positional(_) => return false,
                };
                match strip(value) {
                    Expression::Literal(Literal::Integer(_) | Literal::String(_)) => true,
                    Expression::UnaryPrefix(u) => {
                        let cast = self.parsed.text(u.operator.span()).to_ascii_lowercase();
                        cast.starts_with("(int") || cast.starts_with("(string")
                    }
                    Expression::Variable(Variable::Direct(v)) => s.scalars.contains(&lossy(v.name)),
                    _ => false,
                }
            }),
            _ => false,
        };
        let mut link = if many {
            format!("{name}{MANY_MARK}")
        } else {
            name
        };
        // `make(Song::class)`: a `class-string<T>` sablonhoz az argumentum osztálya is kell
        let classes: Vec<String> = args
            .arguments
            .iter()
            .enumerate()
            .filter_map(|(at, arg)| {
                let Argument::Positional(x) = arg else {
                    return None;
                };
                let Expression::Access(Access::ClassConstant(c)) = strip(x.value) else {
                    return None;
                };
                let ClassLikeConstantSelector::Identifier(k) = &c.constant else {
                    return None;
                };
                let Expression::Identifier(i) = strip(c.class) else {
                    return None;
                };
                (k.value == b"class").then(|| {
                    let class = s.resolver.resolve_class(&lossy(i.value()));
                    format!("{at}={}", class.trim_start_matches('\\'))
                })
            })
            .collect();
        if !classes.is_empty() {
            link = format!("{link}>{ARG_LINK}{}", classes.join(","));
        }
        link
    }

    /// A reláció-property (`$order->customer`, `$item->product`, `$this->order->customer`) késleltetett lánc-típusa:
    /// `Ns\Order::.customer` — a `.név` láncszem a modell egy-az-egyhez relációjának célmodellje, a `*név` (`mark`)
    /// a többes reláció eleme (`foreach ($order->orderItems as $item)`). A kezdet egy típusos kifejezés, `$this`
    /// (a saját osztály), vagy egy reláción át típusos változó (`State::relation_vars`). Hogy a property valóban
    /// reláció-e, az index dönti el (a modell másik fájlban lehet): ha nem az, a lánc feloldatlan marad.
    pub(super) fn relation_chain(
        &self,
        s: &State,
        e: &Expression<'_>,
        mark: char,
    ) -> Option<String> {
        let Expression::Access(Access::Property(p)) = strip(e) else {
            return None;
        };
        let ClassLikeMemberSelector::Identifier(i) = &p.property else {
            return None;
        };
        let name = lossy(i.value);
        if let Some(ty) = self.receiver_type(s, p.object) {
            return Some(format!("{}::{mark}{name}", ty.trim_start_matches('\\')));
        }
        if self.is_auth_user(s, p.object) {
            // `Auth::user()->account`: a felhasználó-modell relációja
            return Some(format!("{}>{mark}{name}", crate::model::AUTH_USER_ROOT));
        }
        match strip(p.object) {
            Expression::Variable(Variable::Direct(v)) if v.name == b"$this" => {
                s.container.as_ref()?;
                Some(format!(
                    "{}::{mark}{name}",
                    s.resolver.resolve_class("self")
                ))
            }
            Expression::Variable(Variable::Direct(v)) => {
                let var = lossy(v.name);
                let base = s
                    .relation_vars
                    .get(&var)
                    .or_else(|| s.return_vars.get(&var))?;
                Some(format!("{base}>{mark}{name}"))
            }
            Expression::Access(Access::Property(_)) => {
                let base = self.relation_chain(s, p.object, '.')?;
                Some(format!("{base}>{mark}{name}"))
            }
            _ => None,
        }
    }

    /// `foreach ($order->orderItems as $item)`: ha az `$item` típusa másból nem derül ki, a reláció eleme
    /// (`Ns\Order::*orderItems`) — késleltetett lánc-típusként a `State::relation_vars`-ban.
    pub(super) fn foreach_relation_var(&self, s: &mut State, n: &Foreach<'_>) {
        let value = match &n.target {
            ForeachTarget::Value(t) => t.value,
            ForeachTarget::KeyValue(t) => t.value,
        };
        let Expression::Variable(Variable::Direct(v)) = strip(value) else {
            return;
        };
        let name = lossy(v.name);
        s.relation_vars.remove(&name);
        s.return_vars.remove(&name);
        if s.tracker.type_of(&name).is_some() {
            return;
        }
        if let Some(chain) = self.relation_chain(s, n.expression, '*') {
            s.relation_vars.insert(name, chain);
        }
    }

    /// A feloldatlan, kifejezésen hívott metódus (`X::make()->id()`) fogadója: az `on` a késleltetett lánc-típus.
    /// A függvényből vagy visszatérési láncot hordozó változóból induló lánc a `from`-ba kerül (`new_source`).
    pub(super) fn defer_chain(&self, s: &mut State, at: usize, object: &Expression<'_>) {
        // a kifejezésen hívott metódus, vagy a lánc-típust hordozó változón (`$m = $this->effects->mailer`) hívott
        let chained_var = matches!(strip(object), Expression::Variable(Variable::Direct(v))
            if s.relation_vars.contains_key(&lossy(v.name)) || s.return_vars.contains_key(&lossy(v.name)));
        if s.calls[at].resolved.is_some()
            || (s.calls[at].on.as_deref() != Some("<expr>") && !chained_var)
        {
            return;
        }
        if let Some(chain) = self.chain_ref(s, object) {
            let chain = Some(crate::model::Call::chain_on(&chain));
            if self.new_source(s, object) {
                s.calls[at].from = chain;
            } else {
                s.calls[at].on = chain;
            }
        }
    }

    /// Egy függvénynév lehetséges teljes nevei a PHP feloldási sorrendjében: `use function` → aktuális névtér →
    /// globális.
    fn function_candidates(&self, s: &State, name: &str) -> Vec<String> {
        if let Some(global) = name.strip_prefix('\\') {
            return vec![global.to_owned()];
        }
        if name.contains('\\') {
            let full = s.resolver.resolve_class(name);
            return vec![full.trim_start_matches('\\').to_owned()];
        }
        if let Some(full) = s.fn_imports.get(&name.to_ascii_lowercase()) {
            return vec![full.clone()];
        }
        match s.resolver.namespace() {
            Some(namespace) if !namespace.is_empty() => {
                vec![format!("{namespace}\\{name}"), name.to_owned()]
            }
            _ => vec![name.to_owned()],
        }
    }

    /// A Laravel-konténerből kért példány típusa: `app(Foo::class)`, `resolve(Foo::class)`,
    /// `app()->make(Foo::class)`, `$this->app->make(Foo::class)`, `App::make(Foo::class)` (a homlokzat teljes
    /// nevével is). Csak az `X::class` első argumentum számít (a további argumentumok nem); a sztring (`app('foo')`)
    /// egy kötés neve, nem osztály — abból nincs típus. Az `X` az importok és a névtér szerint oldódik fel.
    pub(super) fn container_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        let args = match strip(e) {
            Expression::Call(AstCall::Function(f)) => {
                let Expression::Identifier(i) = strip(f.function) else {
                    return None;
                };
                let name = lossy(i.value());
                let name = name.trim_start_matches('\\');
                if !(name.eq_ignore_ascii_case("app") || name.eq_ignore_ascii_case("resolve")) {
                    return None;
                }
                &f.argument_list
            }
            Expression::Call(AstCall::Method(m)) => {
                let ClassLikeMemberSelector::Identifier(name) = &m.method else {
                    return None;
                };
                if !name.value.eq_ignore_ascii_case(b"make") || !self.is_container(m.object) {
                    return None;
                }
                &m.argument_list
            }
            Expression::Call(AstCall::StaticMethod(c)) => {
                let ClassLikeMemberSelector::Identifier(name) = &c.method else {
                    return None;
                };
                if !name.value.eq_ignore_ascii_case(b"make") || !self.is_app_facade(s, c.class) {
                    return None;
                }
                &c.argument_list
            }
            _ => return None,
        };
        let value = match args.arguments.iter().next()? {
            Argument::Positional(x) if x.ellipsis.is_none() => x.value,
            Argument::Named(x) => x.value,
            Argument::Positional(_) => return None,
        };
        let Expression::Access(Access::ClassConstant(c)) = strip(value) else {
            return None;
        };
        let ClassLikeConstantSelector::Identifier(k) = &c.constant else {
            return None;
        };
        if !k.value.eq_ignore_ascii_case(b"class") {
            return None;
        }
        self.class(c.class).map(|x| s.resolver.resolve_class(&x))
    }

    /// A konténer maga: `app()` (argumentum nélkül) vagy `$this->app`.
    fn is_container(&self, e: &Expression<'_>) -> bool {
        match strip(e) {
            Expression::Access(Access::Property(p)) => {
                matches!(strip(p.object), Expression::Variable(Variable::Direct(v)) if v.name == b"$this")
                    && matches!(&p.property, ClassLikeMemberSelector::Identifier(i) if matches!(i.value, b"app" | b"container" | b"laravel"))
            }
            // a hagyományos konténer-változó (`$app = require 'bootstrap/app.php'; $app->make(Kernel::class)`)
            Expression::Variable(Variable::Direct(v)) => matches!(v.name, b"$app" | b"$container"),
            Expression::Call(AstCall::Function(f)) => {
                f.argument_list.arguments.is_empty()
                    && matches!(strip(f.function), Expression::Identifier(i) if lossy(i.value()).trim_start_matches('\\').eq_ignore_ascii_case("app"))
            }
            _ => false,
        }
    }

    /// Az `App` homlokzat: `Illuminate\Support\Facades\App` (importtal vagy teljes névvel), vagy import nélkül a
    /// globális `App` álnév.
    fn is_app_facade(&self, s: &State, class: &Expression<'_>) -> bool {
        self.is_facade(s, class, "Illuminate\\Support\\Facades\\App")
    }

    /// A bejelentkezett felhasználó kifejezése-e: `Auth::user()` / `Request::user()` (homlokzat), `auth()->user()`,
    /// `request()->user()`, `$request->user()` (a `$request` nevű vagy `…Request` típusú változó).
    pub(super) fn is_auth_user(&self, s: &State, e: &Expression<'_>) -> bool {
        match strip(e) {
            Expression::Call(AstCall::StaticMethod(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return false;
                };
                lossy(m.value).eq_ignore_ascii_case("user")
                    && (self.is_facade(s, c.class, AUTH_FACADE)
                        || self.is_facade(s, c.class, REQUEST_FACADE))
            }
            Expression::Call(AstCall::Method(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return false;
                };
                if !lossy(m.value).eq_ignore_ascii_case("user") {
                    return false;
                }
                match strip(c.object) {
                    Expression::Call(AstCall::Function(f)) => {
                        let Expression::Identifier(i) = strip(f.function) else {
                            return false;
                        };
                        let name = lossy(i.value());
                        let name = name.trim_start_matches('\\');
                        name.eq_ignore_ascii_case("auth") || name.eq_ignore_ascii_case("request")
                    }
                    Expression::Variable(Variable::Direct(v)) => {
                        v.name == b"$request"
                            || self
                                .receiver_type(s, c.object)
                                .is_some_and(|ty| ty.ends_with("Request"))
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// A `full` nevű homlokzat (teljes névvel, importtal, vagy import nélkül a globális álnévvel: `Http`, `\Http`).
    fn is_facade(&self, s: &State, class: &Expression<'_>, full: &str) -> bool {
        let Some(raw) = self.class(class) else {
            return false;
        };
        let short = full.rsplit('\\').next().unwrap_or(full);
        raw.eq_ignore_ascii_case(full)
            || s.resolver.resolve_class(&raw).eq_ignore_ascii_case(full)
            || (raw.trim_start_matches('\\') == short && !s.imports.contains(short))
    }

    /// A kifejezés értékének típusa: a Laravel-konténer `app(Foo::class)` alakja (`container_type`), a saját
    /// `$this->m()` deklarált típusa, illetve a `new` / statikus gyökerű lánc, amíg minden láncszeme igazolja a
    /// gyökér-osztályt (`chain_type`).
    pub(super) fn typed_expr(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        self.container_type(s, e)
            .or_else(|| self.this_call_type(s, e))
            .or_else(|| self.builtin_return_type(s, e))
            .or_else(|| {
                // a deklarálható láncot nem a tábla típusozza: az index dönt (`value_state`)
                self.chain_type(s, e)
                    .filter(|_| self.declarable_chain(s, e).is_none())
            })
            .or_else(|| self.element_call_type(s, e))
    }

    pub(super) fn set_receiver_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        self.receiver_type(s, e)
    }

    /// A paraméterek típusa: a natív osztály-hint (a promotált paraméter `this->` property-ként is), a hint nélkülieké
    /// a `@param` docblock (`doc_at`: a deklaráció kezdő offsetje; closure-nél nincs).
    pub(super) fn type_params(
        &self,
        s: &mut State,
        list: &FunctionLikeParameterList<'_>,
        doc_at: Option<u32>,
    ) {
        for p in list.parameters.iter() {
            if let Some(h) = &p.hint {
                let raw_text = self.parsed.text(h.span());
                let raw = raw_text.trim().trim_start_matches('?');
                if raw.eq_ignore_ascii_case("int") || raw.eq_ignore_ascii_case("string") {
                    s.scalars.insert(lossy(p.variable.name));
                } else {
                    s.scalars.remove(&lossy(p.variable.name));
                }
                if !raw.contains(['|', '&']) && !is_builtin(raw) {
                    let ty = s.resolver.resolve_class(raw);
                    let name = lossy(p.variable.name);
                    s.tracker.set(name.clone(), ty.clone());
                    if p.is_promoted_property() {
                        s.tracker.set(format!("this->{name}"), ty.clone());
                        s.tracker
                            .set(format!("this->{}", name.trim_start_matches('$')), ty);
                    }
                }
            }
        }
        // a natív típus nélküli paraméterek: `@param Book $book`
        if let Some(start) = doc_at {
            self.doc_param_types(s, list, start);
        }
    }

    /// Closure / nyíl-függvény belépésekor: a paraméterek elfedik a külső azonos nevű változók típusát (a kilépéskor
    /// `unshadow_params` állítja vissza), majd a paraméterek saját típusa felveszi.
    pub(super) fn shadow_params(&self, s: &mut State, list: &FunctionLikeParameterList<'_>) {
        let mut saved = Vec::new();
        for p in list.parameters.iter() {
            let name = lossy(p.variable.name);
            saved.push((name.clone(), s.tracker.type_of(&name)));
            s.tracker.remove(&name);
            // a paraméter a reláción át típusos külső változót is elfedi
            s.relation_vars.remove(&name);
            s.elem_vars.remove(&name);
            s.return_vars.remove(&name);
            s.assigned.insert(name.clone());
        }
        s.shadowed.push(saved);
        self.type_params(s, list, None);
    }

    pub(super) fn unshadow_params(&self, s: &mut State) {
        for (name, ty) in s.shadowed.pop().unwrap_or_default() {
            match ty {
                Some(ty) => s.tracker.set(name, ty),
                None => s.tracker.remove(&name),
            }
        }
    }

    pub(super) fn collect_properties(
        &self,
        members: &Sequence<'_, ClassLikeMember<'_>>,
        s: &mut State,
    ) {
        for m in members.iter() {
            let Property::Plain(p) = (match m {
                ClassLikeMember::Property(p) => p,
                _ => continue,
            }) else {
                continue;
            };
            // natív hint: az osztálya (a skalár / unió / metszet nem ad típust)
            let native = p.hint.as_ref().and_then(|h| {
                let raw = self.parsed.text(h.span());
                let raw = raw.trim().trim_start_matches('?');
                (!raw.contains(['|', '&']) && !is_builtin(raw))
                    .then(|| s.resolver.resolve_class(raw))
            });
            // `@var Foo` / `@var Foo[]` a property docblockjából
            let doc = doc_comment_before(self.parsed, p.span().start.offset)
                .map(|raw| var_tags(&raw))
                .unwrap_or_default();
            for item in p.items.iter() {
                let v = match item {
                    PropertyItem::Abstract(i) => &i.variable,
                    PropertyItem::Concrete(i) => &i.variable,
                };
                let name = lossy(v.name);
                let bare = name.trim_start_matches('$').to_string();
                let tags = || {
                    doc.iter()
                        .filter(|(_, var)| var.as_deref().is_none_or(|var| var == name))
                };
                // a `@var` típus csak natív hint nélkül számít
                let ty = native.clone().or_else(|| {
                    tags()
                        .filter(|_| p.hint.is_none())
                        .find_map(|(ty, _)| class_type(ty))
                        .map(|ty| s.resolver.resolve_class(&ty))
                });
                if let Some(ty) = ty {
                    s.tracker.set(format!("this->{name}"), ty.clone());
                    s.tracker.set(format!("this->{bare}"), ty);
                }
                // iterálható típus: az elem osztálya a `this->név[]` kulcson (`foreach ($this->items as $i)`)
                if let Some(element) = tags().find_map(|(ty, _)| element_class(ty)) {
                    let element = s.resolver.resolve_class(&element);
                    s.tracker.set(format!("this->{bare}[]"), element);
                }
            }
        }
    }

    /// A fájl névtere és importjai: (feloldó, az importált osztály-álnevek, a `use function` importok).
    pub(super) fn source_resolver(
        &self,
    ) -> (NameResolver, HashSet<String>, HashMap<String, String>) {
        let mut r = NameResolver::default();
        let mut i = HashSet::new();
        let mut functions = HashMap::new();
        for l in self.parsed.text(self.parsed.program.span()).lines() {
            let l = l.trim();
            let l = l.strip_prefix("<?php").map_or(l, str::trim_start);
            let l = l.trim_end_matches("?>").trim_end().trim_end_matches(';');
            if let Some(x) = l.strip_prefix("namespace ") {
                r = NameResolver::new(Some(x.trim_end_matches('{').trim().into()))
            } else if let Some(x) = l.strip_prefix("use ") {
                let (function, x) = match x.strip_prefix("function ") {
                    Some(rest) => (true, rest),
                    None => (false, x),
                };
                if x.starts_with("const ") {
                    continue;
                }
                for x in x.split(',') {
                    let mut p = x.split_ascii_whitespace();
                    let f = p.next().unwrap_or("").trim_start_matches('\\');
                    if f.is_empty() {
                        continue;
                    }
                    let a = if p.next() == Some("as") {
                        p.next().unwrap_or("")
                    } else {
                        f.rsplit('\\').next().unwrap_or(f)
                    };
                    if function {
                        functions.insert(a.to_ascii_lowercase(), f.to_owned());
                    } else {
                        r.add_import(a, f);
                        i.insert(a.into());
                    }
                }
            }
        }
        (r, i, functions)
    }
}

/// Beépített (nem osztály) típusnév: nem ad receiver-típust.
/// A `Http` homlokzat teljes neve.
const HTTP_FACADE: &str = "Illuminate\\Support\\Facades\\Http";
/// A bejelentkezett felhasználó homlokzatai (`Auth::user()`, `Request::user()`).
const AUTH_FACADE: &str = "Illuminate\\Support\\Facades\\Auth";
const REQUEST_FACADE: &str = "Illuminate\\Support\\Facades\\Request";

/// A Laravel HTTP-kliens kérés-építője.
const PENDING_REQUEST: &str = "Illuminate\\Http\\Client\\PendingRequest";

/// A `PendingRequest` építő-metódusai (kisbetűvel): önmagát adják vissza, a lánc folytatódik.
const PENDING_BUILDERS: &[&str] = &[
    "timeout",
    "connecttimeout",
    "retry",
    "withheaders",
    "withheader",
    "withtoken",
    "withbasicauth",
    "withdigestauth",
    "withoptions",
    "withquerystring",
    "withqueryparameters",
    "asform",
    "asjson",
    "asmultipart",
    "acceptjson",
    "accept",
    "withbody",
    "attach",
    "withuseragent",
    "withoutverifying",
    "baseurl",
    "throw",
    "throwif",
    "withmiddleware",
    "sink",
    "contenttype",
    "beforesending",
    "withcookies",
    "maxredirects",
    "withoutredirecting",
    "dd",
    "dump",
];

fn is_pending_builder(method: &str) -> bool {
    PENDING_BUILDERS.contains(&method.to_ascii_lowercase().as_str())
}

fn is_builtin(raw: &str) -> bool {
    matches!(
        raw.to_ascii_lowercase().as_str(),
        "array"
            | "callable"
            | "bool"
            | "float"
            | "int"
            | "iterable"
            | "mixed"
            | "null"
            | "object"
            | "string"
            | "void"
    )
}
