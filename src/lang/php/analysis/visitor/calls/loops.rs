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
//!
//! Építő vagy kollekció (`Shape`): a `first` / `get` / `count` / `sum` / `pluck` csak lekérdezés-építőn lekérdezés.
//! A lekérdezés eredményét tartó változó (`$rows = Order::where(..)->get()`), a `Cache::remember(..)` értéke és
//! minden kollekció-metódust (`sortBy`, `keyBy`, `filter`…) tartalmazó lánc memóriában dolgozik: a rajta hívott
//! metódus nem a modell lekérdezése (`retype_receiver`), és a ciklusváltozón hívott kollekció-metódus nem
//! reláció-jelölt. Ami nem dönthető el, az nem riaszt: a téves riasztás rosszabb az elmaradt találatnál.
//!
//! Bizonytalan ciklus (`LoopFact::unsure`): egy ismeretlen metódus closure-argumentuma, amelynek paramétere sor
//! (`->column(fn ($row) => …)`) — a kimeneten `×loop?` / `query?`.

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

/// Az építőt kollekcióvá záró metódusok (`Order::where(..)->get()`, `->pluck('id')`).
const TO_COLLECTION: &[&str] = &[
    "all", "get", "pluck", "cursor", "lazy", "lazybyid", "findmany",
];

/// Az építőt záró, nem kollekciót (modellt, számot, lapozót) adó metódusok: az eredmény se építő, se kollekció.
const BUILDER_ENDS: &[&str] = &[
    "avg",
    "average",
    "chunk",
    "chunkbyid",
    "count",
    "create",
    "cursorpaginate",
    "decrement",
    "delete",
    "doesntexist",
    "each",
    "eachbyid",
    "exists",
    "find",
    "findorfail",
    "findornew",
    "first",
    "firstorcreate",
    "firstorfail",
    "firstornew",
    "firstwhere",
    "forcedelete",
    "implode",
    "increment",
    "insert",
    "insertgetid",
    "max",
    "min",
    "paginate",
    "simplepaginate",
    "sole",
    "sum",
    "torawsql",
    "tosql",
    "update",
    "updateorcreate",
    "upsert",
    "value",
];

/// Statikusan hívva építőt indító metódusok bármely osztályon (`X::where(..)`, `X::query()`, `X::with(..)`); a
/// `where…` kezdetű nevek is ilyenek.
const BUILDER_STARTS: &[&str] = &[
    "query",
    "newquery",
    "with",
    "withcount",
    "without",
    "withtrashed",
    "onlytrashed",
    "select",
    "orderby",
    "orderbydesc",
    "latest",
    "oldest",
    "join",
    "leftjoin",
    "has",
    "doesnthave",
    "when",
    "limit",
    "take",
    "distinct",
];

/// Csak kollekción létező metódusok: az ezt tartalmazó lánc (ha a fogadó nem építő) kollekció. Az építőn is
/// létező nevek (`where`, `groupBy`, `orderBy`) nincsenek itt.
const COLLECTION_ONLY: &[&str] = &[
    "collapse",
    "collect",
    "countby",
    "filter",
    "flatmap",
    "flatten",
    "keyby",
    "keys",
    "map",
    "mapinto",
    "mapspread",
    "maptogroups",
    "mapwithkeys",
    "partition",
    "reject",
    "sortby",
    "sortbydesc",
    "sortkeys",
    "sortkeysdesc",
    "transform",
    "unique",
    "values",
    "whereinstanceof",
    "wherestrict",
];

/// A kollekciót elemre / értékre záró metódusok: az eredmény már nem kollekció (elem, szám, tömb).
const COLLECTION_ENDS: &[&str] = &[
    "all",
    "avg",
    "average",
    "contains",
    "containsstrict",
    "count",
    "doesntcontain",
    "every",
    "find",
    "first",
    "firstorfail",
    "firstwhere",
    "get",
    "has",
    "hasany",
    "implode",
    "isempty",
    "isnotempty",
    "join",
    "last",
    "max",
    "median",
    "min",
    "mode",
    "pop",
    "pull",
    "random",
    "reduce",
    "search",
    "shift",
    "sole",
    "some",
    "sum",
    "toarray",
    "tojson",
    "value",
];

/// Az Eloquent-kollekció lekérdezést futtató metódusai: ezek a kollekción is adatbázis-hívások maradnak.
const COLLECTION_QUERIES: &[&str] = &[
    "load",
    "loadmissing",
    "loadcount",
    "loadsum",
    "loadavg",
    "loadmax",
    "loadmin",
    "loadexists",
    "loadmorph",
    "fresh",
    "toquery",
];

/// A `Cache` homlokzat értéket adó metódusai: az eredmény memóriabeli érték, nem a homlokzat példánya.
const CACHE_VALUES: &[&str] = &[
    "get",
    "many",
    "pull",
    "remember",
    "rememberforever",
    "sear",
    "flexible",
];

/// Statikus metódusnév-kezdetek, amelyek kész eredményt (nem építőt) sejtetnek: `Order::getActive()`,
/// `Order::cached()`, `Order::findByCode(..)`.
const RESULT_PREFIXES: &[&str] = &[
    "get", "find", "all", "list", "fetch", "load", "cache", "collect", "first", "count", "make",
    "create", "from", "boot", "resolve", "instance",
];

/// A sort jelentő closure-paraméterek (`$` nélkül, kisbetűvel): az ismeretlen metódus ilyen paraméterű closure-je
/// talán soronként fut (bizonytalan ciklus).
const ROW_PARAMS: &[&str] = &["row", "item", "record", "model"];

/// Closure-t fogadó, de azt nem soronként hívó metódusok (kisbetűvel): vezérlés (`when`, `tap`), konténer- és
/// eseménykötés, és a kattintásra egyszer futó műveletek (`->action(fn ($record) => …)`); a `where…` / `orWhere…`
/// kezdetűek sem ilyenek.
const NOT_PER_ROW: &[&str] = &[
    "action",
    "after",
    "afterresponse",
    "afterstateupdated",
    "authorize",
    "before",
    "bind",
    "call",
    "catch",
    "extend",
    "fillform",
    "finally",
    "form",
    "has",
    "listen",
    "macro",
    "mountusing",
    "mutateformdatausing",
    "mutaterecorddatausing",
    "pipe",
    "remember",
    "rememberforever",
    "scoped",
    "sear",
    "singleton",
    "tap",
    "then",
    "transaction",
    "unless",
    "using",
    "when",
    "with",
    "withcount",
];

/// Egy kifejezés (vagy az értékét tartó helyi változó) alakja az N+1-jelöléshez.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// Lezáratlan lekérdezés-építő (`Order::where(..)`, `DB::table(..)`): a rajta hívott záró metódus lekérdezés.
    Builder,
    /// Kollekció a memóriában (`…->get()`, `collect(..)`, `…->sortBy(..)`): a rajta hívott metódus nem lekérdezés.
    Collection,
    /// Ismeretlen osztályú memóriabeli érték (`Cache::remember(..)`): a homlokzat típusa nem érvényes rá.
    Plain,
}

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

/// A memóriabeli kollekció osztálya: a kollekción hívott metódus feloldott célja.
const COLLECTION_CLASS: &str = "Illuminate\\Support\\Collection";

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

/// Kollekció- vagy építő-metódus neve (`sortBy`, `where`, `pluck`…): a ciklusváltozón hívva nem reláció —
/// `$group->sortBy('total')->first()` egy kollekció-elemen memóriában fut.
fn not_relation(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let lower = lower.as_str();
    COLLECTION_ONLY.contains(&lower)
        || COLLECTION_ENDS.contains(&lower)
        || CALLBACK_METHODS.contains(&lower)
        || QUERY_CHAIN.contains(&lower)
        || TO_COLLECTION.contains(&lower)
        || lower.starts_with("where")
        || lower.starts_with("sort")
        || matches!(
            lower,
            "only"
                | "except"
                | "merge"
                | "concat"
                | "diff"
                | "intersect"
                | "reverse"
                | "slice"
                | "take"
                | "skip"
                | "chunk"
                | "zip"
                | "pipe"
                | "tap"
                | "when"
                | "unless"
                | "load"
                | "fresh"
                | "replicate"
                | "newquery"
                | "orderby"
                | "select"
                | "limit"
        )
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

/// A lánc ezek után mást ad tovább, mint a gyökér-modell példányait (kisbetűvel).
fn changes_elements(name: &str) -> bool {
    matches!(
        name,
        "map"
            | "mapwithkeys"
            | "mapspread"
            | "mapinto"
            | "maptogroups"
            | "flatmap"
            | "pluck"
            | "keys"
            | "groupby"
            | "countby"
            | "collapse"
            | "flatten"
            | "chunk"
            | "transform"
            | "zip"
            | "partition"
            | "split"
            | "flip"
            | "combine"
    )
}

/// Egy modellt adó láncszem (kisbetűvel): ami utána jön, annak a gyökér-modell már nem eleme.
fn returns_model(name: &str) -> bool {
    matches!(
        name,
        "find"
            | "findorfail"
            | "first"
            | "firstorfail"
            | "sole"
            | "create"
            | "firstorcreate"
            | "firstornew"
            | "updateorcreate"
            | "firstwhere"
            | "last"
    )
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
    /// Bizonytalan ciklus (`LoopFact::unsure`).
    unsure: bool,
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
            unsure: new.unsure,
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
                unsure: false,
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
        if let (Some(var), Some(class)) = (
            &var,
            query
                .as_ref()
                .filter(|q| !q.changed)
                .and_then(|q| q.class.as_deref()),
        ) && class.split('\\').any(|segment| segment == "Models")
            && s.tracker.type_of(var).is_none()
        {
            s.tracker.set(var.clone(), class.to_owned());
        }
        // a többi forrásnál (docblock-elem, másik fájl deklarált kollekciója) az elem-típus
        if let Some(var) = &var {
            self.foreach_element(s, n, var);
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
                unsure: false,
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
        self.retype_receiver(s, n, &name, &lower);
        self.note_callback_element(s, n, &lower);
        if !CALLBACK_METHODS.contains(&lower.as_str()) {
            self.row_callback_frames(s, n, &name, &lower);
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
                    unsure: false,
                },
            );
        }
    }

    /// Ismeretlen (nem kollekció-callback) metódus closure-argumentuma, amelynek első paramétere sor (`$row`,
    /// `$item`, `$record`, `$model`) és a törzs tagját olvassa: a metódus talán soronként hívja — bizonytalan ciklus.
    fn row_callback_frames(&self, s: &mut State, n: &MethodCall<'_>, name: &str, lower: &str) {
        if NOT_PER_ROW.contains(&lower)
            || lower.starts_with("where")
            || lower.starts_with("orwhere")
        {
            return;
        }
        for arg in n.argument_list.arguments.iter() {
            let value = match arg {
                Argument::Positional(x) => x.value,
                Argument::Named(x) => x.value,
            };
            let (body, params) = match strip(value) {
                Expression::Closure(c) => (c.body.span(), &c.parameter_list),
                Expression::ArrowFunction(a) => (a.expression.span(), &a.parameter_list),
                _ => continue,
            };
            let Some(var) = params
                .parameters
                .iter()
                .next()
                .map(|p| lossy(p.variable.name))
            else {
                continue;
            };
            let bare = var.trim_start_matches('$').to_ascii_lowercase();
            if !ROW_PARAMS.contains(&bare.as_str()) {
                continue;
            }
            // sorként használt paraméter: a törzs a tagját (`$row->id`) vagy kulcsát (`$row['id']`) olvassa
            let text = self.parsed.text(body);
            if !(text.contains(&format!("{var}->")) || text.contains(&format!("{var}["))) {
                continue;
            }
            let source = self.short_text(n.object);
            self.open_loop(
                s,
                NewLoop {
                    owner: n.span(),
                    range: value.span(),
                    body,
                    kind: name,
                    source: Some(source),
                    var: Some(var),
                    query: None,
                    unsure: true,
                },
            );
        }
    }

    /// A változó kulcsa a `State::shapes`-ben: metódusonként külön (`osztály\0metódus\0$változó`).
    fn shape_key(&self, s: &State, var: &str) -> String {
        // closure-ben a külső metódus (a `use ($orders)`-szel átvett változó alakja megmarad)
        let owner = s
            .closure_frames
            .first()
            .map_or(s.caller.as_deref(), |outer| outer.as_deref());
        format!(
            "{}\0{}\0{var}",
            s.container.as_deref().unwrap_or(""),
            owner.unwrap_or("")
        )
    }

    /// A kifejezés alakja: lezáratlan építő, kollekció vagy memóriabeli érték; `None`, ha nem dönthető el (vagy
    /// modell / szám / tömb). Az építő gyökere statikus hívás (`X::where(..)`, `X::query()`, `DB::table(..)`, a
    /// modellen a scope is) vagy építőt tartó helyi változó; a kollekcióé a `get()` / `all()` / `pluck()` eredménye,
    /// a `collect(..)`, vagy bármely lánc, amelyben kollekció-metódus áll (`sortBy`, `keyBy`, `filter`…).
    pub(super) fn shape_of(&self, s: &State, e: &Expression<'_>) -> Option<Shape> {
        match strip(e) {
            Expression::Variable(Variable::Direct(v)) => {
                s.shapes.get(&self.shape_key(s, &lossy(v.name))).copied()
            }
            Expression::Call(AstCall::Function(f)) => {
                let Expression::Identifier(i) = strip(f.function) else {
                    return None;
                };
                lossy(i.value())
                    .trim_start_matches('\\')
                    .eq_ignore_ascii_case("collect")
                    .then_some(Shape::Collection)
            }
            Expression::Call(AstCall::StaticMethod(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let name = lossy(m.value).to_ascii_lowercase();
                let name = name.as_str();
                let class = self.class(c.class)?;
                let resolved = s.resolver.resolve_class(&class);
                let short = resolved.rsplit('\\').next().unwrap_or("");
                match short {
                    "Cache" => return CACHE_VALUES.contains(&name).then_some(Shape::Plain),
                    "DB" => return matches!(name, "table" | "query").then_some(Shape::Builder),
                    "Collection" => return Some(Shape::Collection),
                    _ if NOT_QUERIES.contains(&short) => return None,
                    _ => {}
                }
                let model = resolved.split('\\').any(|segment| segment == "Models");
                if TO_COLLECTION.contains(&name) {
                    // a `get` nem modell-osztályon bármi lehet (`Registry::get()`)
                    return (model || name != "get").then_some(Shape::Collection);
                }
                if BUILDER_STARTS.contains(&name) || name.starts_with("where") {
                    return Some(Shape::Builder);
                }
                // modellen az ismeretlen statikus hívás scope (`Order::paid()`), hacsak a neve nem kész eredményt
                // sejtet (`Order::cached()`, `Order::getActive()`)
                let scope = model
                    && !BUILDER_ENDS.contains(&name)
                    && !RESULT_PREFIXES
                        .iter()
                        .any(|prefix| name.starts_with(prefix));
                scope.then_some(Shape::Builder)
            }
            Expression::Call(AstCall::Method(c)) => {
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let name = lossy(m.value).to_ascii_lowercase();
                let name = name.as_str();
                match self.shape_of(s, c.object) {
                    Some(Shape::Builder) => {
                        if TO_COLLECTION.contains(&name) {
                            Some(Shape::Collection)
                        } else if BUILDER_ENDS.contains(&name) {
                            None
                        } else {
                            // `where(..)`, `orderBy(..)`, scope (`->filter($request)`): az építő folytatódik
                            Some(Shape::Builder)
                        }
                    }
                    Some(Shape::Collection) => {
                        (!COLLECTION_ENDS.contains(&name)).then_some(Shape::Collection)
                    }
                    // ismeretlen fogadó: csak a kollekció-metódus dönt (a `pluck` eredménye építőn is kollekció)
                    Some(Shape::Plain) | None => (COLLECTION_ONLY.contains(&name)
                        || name == "pluck")
                        .then_some(Shape::Collection),
                }
            }
            _ => None,
        }
    }

    /// A kollekción (vagy memóriabeli értéken) hívott metódus nem a modell lekérdezése: a típuskövetés a
    /// `$rows = Order::where(..)->get()` változót `Order`-nek látja, így a `$rows->get($k)` `Order::get` lenne —
    /// itt a cél `Illuminate\Support\Collection::get` lesz (a `Cache::remember(..)` értékén a fogadó ismeretlen).
    /// A kollekció lekérdezést futtató metódusai (`load`, `fresh`…) maradnak. A hívást a bejáró épp most vette fel.
    fn retype_receiver(&self, s: &mut State, n: &MethodCall<'_>, name: &str, lower: &str) {
        let Some(shape @ (Shape::Collection | Shape::Plain)) = self.shape_of(s, n.object) else {
            return;
        };
        let line = self.parsed.lines_of(&n.method).0;
        // a hívás az utolsók egyike (mögé legfeljebb a dinamikus jelölés került)
        let Some(call) =
            s.calls.iter_mut().rev().take(3).find(|call| {
                call.kind == "method_call" && call.line == line && call.target == name
            })
        else {
            return;
        };
        if COLLECTION_QUERIES.contains(&lower) {
            // `$found = Order::latest()->get(); $found->load(..)`: a lekérdező metódus a modellé marad
            if shape == Shape::Collection
                && call.resolved.is_none()
                && let Expression::Variable(Variable::Direct(v)) = strip(n.object)
                && let Some(class) = s
                    .query_vars
                    .get(&lossy(v.name))
                    .and_then(|query| query.class.as_ref())
            {
                call.resolved = Some(format!("{class}::{name}"));
            }
            return;
        }
        // a típus nélkül maradt kollekció-változón (`$ids = X::query()->pluck('id')`) a kollekció-metódus is a kollekcióé
        let collection_var = shape == Shape::Collection
            && call.on.as_deref().is_some_and(|on| on.starts_with('$'))
            && (COLLECTION_ONLY.contains(&lower)
                || COLLECTION_ENDS.contains(&lower)
                || CALLBACK_METHODS.contains(&lower)
                || matches!(lower, "where" | "wherein" | "pluck"));
        if call.resolved.is_none() && !collection_var {
            return;
        }
        call.resolved = match shape {
            Shape::Collection => Some(format!("{COLLECTION_CLASS}::{name}")),
            _ => None,
        };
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
                    info.changed |=
                        changes_elements(&name) || (last.is_some() && returns_model(&name));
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
                    info.changed |=
                        changes_elements(&name) || (last.is_some() && returns_model(&name));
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
                    info.changed |= known.changed;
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
        // az alak: építő / kollekció / memóriabeli érték (más értékadás törli)
        let key = self.shape_key(s, &name);
        let shape = if n.operator.is_assign() {
            self.shape_of(s, n.rhs)
        } else {
            None
        };
        match shape {
            Some(shape) => {
                s.shapes.insert(key, shape);
            }
            None => {
                s.shapes.remove(&key);
            }
        }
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
        if !QUERY_CHAIN.contains(&outer.to_ascii_lowercase().as_str())
            || accessor_like(&name)
            || not_relation(&name)
        {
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
