//! Ciklusok (N+1): a `foreach` / `for` / `while` / `do` törzse és a kollekció-callbackek (`each`, `map`, `filter`,
//! `reduce`, `transform`…, `array_map`) closure-törzse ciklus-keret — az ebben álló hívás `in_loop` jelölést kap
//! (a fejléc, pl. a `foreach` forrás-kifejezése nem: az egyszer fut).
//!
//! A keret ismeri a ciklusváltozót és a forrást, ha az látható lekérdezés (`Customer::with('orders')->get()`, vagy
//! ilyen értéket tartó helyi változó). Ebből két reláció-jelölt keletkezik a ciklus-tényben (`LoopFact::lazy`):
//! - tulajdonság-alak: `$order->customer->name` — lusta betöltés, ha a forrás nem töltötte elő (`with('customer')`,
//!   `load(..)`); csak látható lekérdezés-forrásnál, mert máshol az előtöltés nem látszik;
//! - metódus-alak: `$customer->orders()->count()` — a reláció-lekérdezés az előtöltéstől függetlenül fut.
//!
//! Hogy a név valóban reláció-e, azt a fájl magában nem tudja: a hívásgráf a modell reláció-metódusához köti
//! (`algo::graph`), a `flow` formátum `?`-lel írja ki.

use super::{
    helpers::Collector,
    state::{LoopFrame, QueryInfo, State},
};
use crate::lang::php::analysis::type_tracker::TypeTracker;
use crate::lang::php::printer::{lossy, strip_expr as strip};
use crate::model::{Call, LazyRead, LoopFact};
use mago_span::{HasSpan, Span};
use mago_syntax::cst::Call as AstCall;
use mago_syntax::cst::*;

/// A kollekció-callbackek (kisbetűvel): a closure-argumentum elemenként fut.
const CALLBACK_METHODS: &[&str] = &[
    "each",
    "eachspread",
    "eachbyid",
    "map",
    "mapspread",
    "mapwithkeys",
    "maptogroups",
    "flatmap",
    "filter",
    "reject",
    "reduce",
    "transform",
    "partition",
    "sortby",
    "sortbydesc",
    "groupby",
    "keyby",
    "every",
];

/// A tömb-függvények: (név, a callback elem-paraméterének sorszáma, a bejárt tömb argumentumának sorszáma).
const CALLBACK_FUNCTIONS: &[(&str, usize, usize)] = &[
    ("array_map", 0, 1),
    ("array_filter", 0, 0),
    ("array_walk", 0, 0),
    ("array_reduce", 1, 0),
];

/// A lekérdezést lezáró, modelleket adó metódusok: a ciklus eleme ilyenkor a gyökér-osztály példánya.
const FETCHERS: &[&str] = &[
    "all",
    "get",
    "cursor",
    "lazy",
    "lazybyid",
    "paginate",
    "simplepaginate",
    "cursorpaginate",
    "findmany",
];

/// Jól ismert homlokzatok / segédosztályok, amelyek statikus hívása nem modell-lekérdezés.
const NOT_QUERIES: &[&str] = &[
    "Arr",
    "Cache",
    "Collection",
    "Config",
    "File",
    "Http",
    "Request",
    "Route",
    "Session",
    "Storage",
    "Str",
];

/// A reláció-lekérdezés folytatásai: `$customer->orders()->count()`, `->orders()->where(..)`.
const QUERY_CHAIN: &[&str] = &[
    "avg",
    "count",
    "create",
    "delete",
    "doesntexist",
    "exists",
    "find",
    "first",
    "firstorfail",
    "get",
    "latest",
    "max",
    "min",
    "oldest",
    "orderby",
    "paginate",
    "pluck",
    "sum",
    "update",
    "value",
    "where",
    "wherein",
    "with",
];

/// A tulajdonság utáni tag, amely értéket (dátumot, enumot) jelez, nem relációt: `->created->format()`,
/// `->status->value`.
const VALUE_MEMBERS: &[&str] = &[
    "value",
    "label",
    "format",
    "diffforhumans",
    "todatestring",
    "todatetimestring",
    "toiso8601string",
    "timestamp",
    "ispast",
    "isfuture",
    "istoday",
];

/// Attribútum-szerű név (dátum, kulcs, JSON-oszlop): nem reláció-jelölt.
fn attribute_like(name: &str) -> bool {
    name.ends_with("_at")
        || name.ends_with("_on")
        || name.ends_with("_date")
        || name.ends_with("_id")
        || matches!(
            name,
            "id" | "pivot"
                | "attributes"
                | "relations"
                | "original"
                | "date"
                | "status"
                | "type"
                | "state"
                | "meta"
                | "metadata"
                | "data"
                | "settings"
                | "options"
                | "payload"
                | "config"
        )
}

/// Nem reláció-metódus alakú név (`getItems()`, `toArray()`): a metódus-alakú jelöltből kimarad.
fn accessor_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["get", "to", "as", "is", "has", "new", "make", "find"]
        .iter()
        .any(|prefix| lower.starts_with(prefix) && lower.len() > prefix.len())
        || matches!(lower.as_str(), "all" | "collect" | "query" | "fresh")
}

/// Az idézőjeles szövegek a kiírt argumentumból, relációnévre vágva (`'orders.items'` → `orders`,
/// `'customer:id,name'` → `customer`).
fn quoted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\'' && c != '"' {
            continue;
        }
        let literal: String = chars.by_ref().take_while(|&x| x != c).collect();
        let name = literal.split(['.', ':']).next().unwrap_or("").trim();
        if !name.is_empty() {
            out.push(name.to_owned());
        }
    }
    out
}

/// Egy megnyitandó ciklus-keret adatai.
struct NewLoop<'k> {
    /// A keretet nyitó node (a kilépés ehhez párosít).
    owner: Span,
    /// A kiírt sortartomány (a `foreach` egésze, callbacknél a closure).
    range: Span,
    /// A törzs: csak az ebben álló hívás fut iterációnként.
    body: Span,
    kind: &'k str,
    source: Option<String>,
    var: Option<String>,
    query: Option<QueryInfo>,
}

impl Collector<'_, '_> {
    fn open_loop(&self, s: &mut State, new: NewLoop<'_>) {
        let (line, end_line) = self.parsed.lines_of(&new.range);
        s.loops.push(LoopFact {
            container: s.container.clone(),
            caller: Some(s.caller.clone().unwrap_or_else(|| "__top__".into())),
            line,
            end_line,
            kind: new.kind.to_owned(),
            source: new.source,
            lazy: Vec::new(),
        });
        s.loop_frames.push(LoopFrame {
            owner: (new.owner.start.offset, new.owner.end.offset),
            body: (new.body.start.offset, new.body.end.offset),
            var: new.var,
            query: new.query,
            fact: s.loops.len() - 1,
        });
    }

    /// A node által nyitott keretek lezárása (egy hívás több callbackje több keret).
    pub(super) fn close_loops(&self, s: &mut State, owner: Span) {
        let key = (owner.start.offset, owner.end.offset);
        while s.loop_frames.last().is_some_and(|frame| frame.owner == key) {
            s.loop_frames.pop();
        }
    }

    /// A kifejezés szövege egy sorban, röviden.
    fn short_text(&self, e: &Expression<'_>) -> String {
        Call::dynamic_target(&self.parsed.text(e.span()))
    }

    /// `for` / `while` / `do`: ciklusváltozó és forrás nélkül.
    pub(super) fn enter_plain_loop(&self, s: &mut State, owner: Span, body: Span, kind: &str) {
        self.open_loop(
            s,
            NewLoop {
                owner,
                range: owner,
                body,
                kind,
                source: None,
                var: None,
                query: None,
            },
        );
    }

    pub(super) fn enter_foreach(&self, s: &mut State, n: &Foreach<'_>) {
        // `foreach ($order->items as $item)` egy külső ciklusban: a forrás maga is lusta betöltés lehet
        self.lazy_property(s, n.expression, None);
        let value = match &n.target {
            ForeachTarget::Value(t) => t.value,
            ForeachTarget::KeyValue(t) => t.value,
        };
        let var = match strip(value) {
            Expression::Variable(Variable::Direct(v)) => Some(lossy(v.name)),
            _ => None,
        };
        let query = self.query_info(s, n.expression);
        // a ciklusváltozó típusa a lekérdezés gyökér-modellje, ha a docblock / property nem adta meg
        if let (Some(var), Some(class)) = (&var, query.as_ref().and_then(|q| q.class.as_deref()))
            && class.split('\\').any(|segment| segment == "Models")
            && s.tracker.type_of(var).is_none()
        {
            s.tracker.set(var.clone(), class.to_owned());
        }
        let source = self.short_text(n.expression);
        self.open_loop(
            s,
            NewLoop {
                owner: n.span(),
                range: n.span(),
                body: n.body.span(),
                kind: "foreach",
                source: Some(source),
                var,
                query,
            },
        );
    }

    /// `$items->each(function ($item) { … })`: a closure-argumentumok törzse ciklus.
    pub(super) fn enter_method_callback(&self, s: &mut State, n: &MethodCall<'_>) {
        let ClassLikeMemberSelector::Identifier(m) = &n.method else {
            return;
        };
        let name = lossy(m.value);
        let lower = name.to_ascii_lowercase();
        if !CALLBACK_METHODS.contains(&lower.as_str()) {
            return;
        }
        // `reduce(fn ($carry, $item) => …)`: az elem a második paraméter
        let var_at = usize::from(lower == "reduce");
        let query = self.query_info(s, n.object);
        let source = self.short_text(n.object);
        self.callback_frames(
            s,
            n.span(),
            &n.argument_list,
            (name.as_str(), var_at),
            (Some(source), query),
        );
    }

    /// `array_map(fn ($x) => …, $items)` és társai.
    pub(super) fn enter_function_callback(&self, s: &mut State, n: &FunctionCall<'_>) {
        let Expression::Identifier(i) = strip(n.function) else {
            return;
        };
        let name = lossy(i.value())
            .trim_start_matches('\\')
            .to_ascii_lowercase();
        let Some(&(_, var_at, source_at)) = CALLBACK_FUNCTIONS
            .iter()
            .find(|(function, _, _)| *function == name)
        else {
            return;
        };
        let source = n
            .argument_list
            .arguments
            .iter()
            .nth(source_at)
            .map(|arg| match arg {
                Argument::Positional(x) => x.value,
                Argument::Named(x) => x.value,
            });
        let query = source.and_then(|e| self.query_info(s, e));
        let text = source.map(|e| self.short_text(e));
        self.callback_frames(
            s,
            n.span(),
            &n.argument_list,
            (name.as_str(), var_at),
            (text, query),
        );
    }

    /// Az argumentumok closure / nyíl-függvény törzsei keretként; `how` = (a ciklus fajtája, az elem-paraméter
    /// sorszáma), `from` = (a forrás szövege, a forrás-lekérdezés).
    fn callback_frames(
        &self,
        s: &mut State,
        owner: Span,
        args: &ArgumentList<'_>,
        how: (&str, usize),
        from: (Option<String>, Option<QueryInfo>),
    ) {
        for arg in args.arguments.iter() {
            let value = match arg {
                Argument::Positional(x) => x.value,
                Argument::Named(x) => x.value,
            };
            let (body, params) = match strip(value) {
                Expression::Closure(c) => (c.body.span(), &c.parameter_list),
                Expression::ArrowFunction(a) => (a.expression.span(), &a.parameter_list),
                _ => continue,
            };
            let var = params
                .parameters
                .iter()
                .nth(how.1)
                .map(|p| lossy(p.variable.name));
            self.open_loop(
                s,
                NewLoop {
                    owner,
                    range: value.span(),
                    body,
                    kind: how.0,
                    source: from.0.clone(),
                    var,
                    query: from.1.clone(),
                },
            );
        }
    }

    /// A kifejezés lekérdezés-lánc-e: statikus hívásból (`Order::latest()->get()`) vagy lekérdezést tartó helyi
    /// változóból (`$orders`, `$orders->filter(..)`) indul. A gyökér-osztály csak akkor ismert elem-típus, ha a
    /// láncot modelleket adó metódus zárja (`get`, `all`…).
    pub(super) fn query_info(&self, s: &State, e: &Expression<'_>) -> Option<QueryInfo> {
        let mut info = QueryInfo::default();
        let mut current = strip(e);
        // a lánc legkülső (utolsó) metódusa
        let mut last: Option<String> = None;
        loop {
            match current {
                Expression::Call(AstCall::Method(c)) => {
                    let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                        return None;
                    };
                    let name = lossy(m.value).to_ascii_lowercase();
                    self.note_eager(&mut info, &name, &c.argument_list);
                    if last.is_none() {
                        last = Some(name);
                    }
                    current = strip(c.object);
                }
                Expression::Call(AstCall::StaticMethod(c)) => {
                    let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                        return None;
                    };
                    let name = lossy(m.value).to_ascii_lowercase();
                    self.note_eager(&mut info, &name, &c.argument_list);
                    let class = self.class(c.class)?;
                    let resolved = s.resolver.resolve_class(&class);
                    let short = resolved.rsplit('\\').next().unwrap_or("");
                    let model = resolved.split('\\').any(|segment| segment == "Models");
                    let fetched = FETCHERS.contains(&last.unwrap_or(name).as_str());
                    if NOT_QUERIES.contains(&short) || !(model || fetched) {
                        return None;
                    }
                    if fetched {
                        info.class = Some(resolved);
                    }
                    return Some(info);
                }
                Expression::Variable(Variable::Direct(v)) => {
                    let known = s.query_vars.get(&lossy(v.name))?;
                    info.class = known.class.clone();
                    info.eager.extend(known.eager.iter().cloned());
                    info.eager_all |= known.eager_all;
                    return Some(info);
                }
                _ => return None,
            }
        }
    }

    /// `with(..)` / `load(..)` / `loadMissing(..)`: az előre betöltött relációk; nem literál argumentumnál bármi.
    fn note_eager(&self, info: &mut QueryInfo, method: &str, args: &ArgumentList<'_>) {
        if !matches!(method, "with" | "load" | "loadmissing") {
            return;
        }
        for text in self.args(args).unwrap_or_default() {
            let names = quoted(&text);
            // változó, kifejezés vagy levágott (hosszú) argumentum: nem tudni, mi van előtöltve
            if names.is_empty() || text.contains('…') {
                info.eager_all = true;
            }
            info.eager.extend(names);
        }
    }

    /// `$orders = Order::latest()->get();`: a változó lekérdezés eredményét tartja (más értékadás törli).
    pub(super) fn note_query_var(&self, s: &mut State, n: &Assignment<'_>) {
        let Expression::Variable(Variable::Direct(v)) = strip(n.lhs) else {
            return;
        };
        let name = lossy(v.name);
        let info = if n.operator.is_assign() {
            self.query_info(s, n.rhs)
        } else {
            None
        };
        match info {
            Some(info) => {
                s.query_vars.insert(name, info);
            }
            None => {
                s.query_vars.remove(&name);
            }
        }
    }

    /// `$orders->load('customer')`: a változó eredménye innentől előtöltött.
    pub(super) fn note_load(&self, s: &mut State, n: &MethodCall<'_>) {
        let ClassLikeMemberSelector::Identifier(m) = &n.method else {
            return;
        };
        let method = lossy(m.value).to_ascii_lowercase();
        if !matches!(method.as_str(), "load" | "loadmissing") {
            return;
        }
        let Expression::Variable(Variable::Direct(v)) = strip(n.object) else {
            return;
        };
        let var = lossy(v.name);
        let Some(mut info) = s.query_vars.remove(&var) else {
            return;
        };
        self.note_eager(&mut info, &method, &n.argument_list);
        s.query_vars.insert(var, info);
    }

    /// A ciklusváltozó legbelső kerete, amelynek törzsében az offset áll.
    fn frame_of<'s>(&self, s: &'s State, var: &str, at: u32) -> Option<&'s LoopFrame> {
        s.loop_frames.iter().rev().find(|frame| {
            frame.var.as_deref() == Some(var) && frame.body.0 <= at && at < frame.body.1
        })
    }

    fn push_lazy(&self, s: &mut State, fact: usize, read: LazyRead) {
        let lazy = &mut s.loops[fact].lazy;
        let seen = lazy
            .iter()
            .any(|old| old.line == read.line && old.name == read.name && old.call == read.call);
        if !seen {
            lazy.push(read);
        }
    }

    /// Tulajdonság-alak: az `e` a `$var->rel`, amelyet tovább olvasnak (`->name`, `->count()`, `foreach`). Csak
    /// látható lekérdezés-forrású ciklus változóján, és csak ha a forrás nem töltötte elő; `next` a rákövetkező tag.
    pub(super) fn lazy_property(&self, s: &mut State, e: &Expression<'_>, next: Option<&str>) {
        let Expression::Access(Access::Property(p)) = strip(e) else {
            return;
        };
        let Expression::Variable(Variable::Direct(v)) = strip(p.object) else {
            return;
        };
        let ClassLikeMemberSelector::Identifier(i) = &p.property else {
            return;
        };
        let var = lossy(v.name);
        let name = lossy(i.value);
        if attribute_like(&name)
            || next.is_some_and(|next| VALUE_MEMBERS.contains(&next.to_ascii_lowercase().as_str()))
        {
            return;
        }
        let Some(frame) = self.frame_of(s, &var, p.span().start.offset) else {
            return;
        };
        let Some(query) = &frame.query else {
            return;
        };
        if query.eager_all || query.eager.contains(&name) {
            return;
        }
        let read = LazyRead {
            line: self.parsed.lines_of(&p.property).0,
            class: query.class.clone(),
            text: format!("{var}->{name}"),
            name,
            call: false,
        };
        let fact = frame.fact;
        self.push_lazy(s, fact, read);
    }

    /// Metódus-alak: `$var->rel()->count()` a ciklusváltozón — a reláció-lekérdezés iterációnként fut.
    pub(super) fn lazy_method(&self, s: &mut State, n: &MethodCall<'_>) {
        let ClassLikeMemberSelector::Identifier(outer) = &n.method else {
            return;
        };
        let Expression::Call(AstCall::Method(inner)) = strip(n.object) else {
            return;
        };
        let Expression::Variable(Variable::Direct(v)) = strip(inner.object) else {
            return;
        };
        let ClassLikeMemberSelector::Identifier(relation) = &inner.method else {
            return;
        };
        let outer = lossy(outer.value);
        let name = lossy(relation.value);
        if !QUERY_CHAIN.contains(&outer.to_ascii_lowercase().as_str()) || accessor_like(&name) {
            return;
        }
        let var = lossy(v.name);
        let Some(frame) = self.frame_of(s, &var, inner.span().start.offset) else {
            return;
        };
        let read = LazyRead {
            line: self.parsed.lines_of(&inner.method).0,
            class: frame.query.as_ref().and_then(|query| query.class.clone()),
            text: format!("{var}->{name}()->{outer}()"),
            name,
            call: true,
        };
        let fact = frame.fact;
        self.push_lazy(s, fact, read);
    }
}
