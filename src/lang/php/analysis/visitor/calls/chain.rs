//! A `new` / statikus / `$this->m()` / konténer gyökerű láncok típusa. A gyökér osztálya csak addig öröklődik, amíg a
//! láncszemek bizonyítottan ugyanazt a modellt vagy annak építőjét adják; kollekciót / skalárt adó vagy ismeretlen
//! láncszem után nincs típus (a téves biztos él rosszabb, mint a `?`).

use super::{helpers::Collector, state::State};
use crate::lang::php::printer::{lossy, strip_expr as strip};
use mago_syntax::cst::Call as AstCall;
use mago_syntax::cst::*;

/// Amit a lánc az adott pontig bizonyítottan ad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Laravel-homlokzat: nem projekt-osztály, a típusa (a kategorizáláshoz) a lánc végéig marad.
    Facade,
    /// A gyökér osztály példánya.
    Model,
    /// A gyökér modell lekérdezés-építője (a mai ábrázolás: a modell osztálya).
    Builder,
    /// Építőn ismeretlen metódus (scope?) áll mögötte: típus csak akkor lesz, ha egy további építő- vagy
    /// modell-adó láncszem igazolja.
    MaybeBuilder,
    /// Factory egy példányra.
    Factory,
    /// Factory több példányra (`factory(3)`, `->count(3)`): a `create` kollekciót ad.
    Factories,
}

/// Kollekciót, számot, tömböt, logikai értéket vagy lapozót adó láncszemek: utánuk nincs típus.
const TYPE_CHANGING: &[&str] = &[
    "all",
    "avg",
    "average",
    "chunk",
    "chunkbyid",
    "collect",
    "count",
    "createmany",
    "cursor",
    "cursorpaginate",
    "decrement",
    "delete",
    "doesntexist",
    "each",
    "eachbyid",
    "exists",
    "findmany",
    "forcedelete",
    "get",
    "getquery",
    "implode",
    "increment",
    "insert",
    "insertgetid",
    "keyby",
    "lazy",
    "lazybyid",
    "makemany",
    "map",
    "max",
    "min",
    "paginate",
    "pluck",
    "raw",
    "save",
    "simplepaginate",
    "sum",
    "toarray",
    "tobase",
    "tojson",
    "torawsql",
    "tosql",
    "update",
    "upsert",
    "value",
];

/// Az építőt folytató láncszemek (a `where…`, `orWhere…`, `orderBy…` kezdetűek is azok).
const BUILDER_LINKS: &[&str] = &[
    "addselect",
    "crossjoin",
    "distinct",
    "doesnthave",
    "forpage",
    "has",
    "having",
    "havingraw",
    "inrandomorder",
    "join",
    "joinsub",
    "latest",
    "leftjoin",
    "leftjoinsub",
    "limit",
    "lock",
    "lockforupdate",
    "newmodelquery",
    "newquery",
    "offset",
    "oldest",
    "on",
    "onlytrashed",
    "ordoesnthave",
    "orhas",
    "orhaving",
    "query",
    "reorder",
    "rightjoin",
    "scopes",
    "select",
    "selectraw",
    "sharedlock",
    "skip",
    "take",
    "tap",
    "union",
    "unionall",
    "unless",
    "when",
    "with",
    "withavg",
    "withcasts",
    "withcount",
    "withexists",
    "withmax",
    "withmin",
    "without",
    "withoutglobalscope",
    "withoutglobalscopes",
    "withouttrashed",
    "withsum",
    "withtrashed",
    "withwherehas",
];

/// Egyetlen modellt adó metódusok.
const FETCHERS: &[&str] = &[
    "create",
    "createorfirst",
    "createquietly",
    "find",
    "findor",
    "findorfail",
    "findornew",
    "first",
    "firstor",
    "firstorcreate",
    "firstorfail",
    "firstornew",
    "firstwhere",
    "forcecreate",
    "forcecreatequietly",
    "make",
    "sole",
    "updateorcreate",
];

/// A modell-példányon önmagát (vagy azonos osztályú példányt) adó metódusok.
const SELF_ON_MODEL: &[&str] = &[
    "append",
    "fill",
    "forcefill",
    "fresh",
    "load",
    "loadcount",
    "loadmissing",
    "loadmorph",
    "loadsum",
    "makehidden",
    "makevisible",
    "refresh",
    "replicate",
    "setattribute",
    "setrelation",
];

/// A Laravel globális homlokzat-aliasai (import nélkül: `DB::table(..)`, `\Cache::get(..)`).
const FACADES: &[&str] = &[
    "App",
    "Artisan",
    "Auth",
    "Blade",
    "Broadcast",
    "Bus",
    "Cache",
    "Config",
    "Cookie",
    "Crypt",
    "DB",
    "Event",
    "File",
    "Gate",
    "Hash",
    "Http",
    "Lang",
    "Log",
    "Mail",
    "Notification",
    "Password",
    "Queue",
    "RateLimiter",
    "Redirect",
    "Redis",
    "Request",
    "Response",
    "Route",
    "Schema",
    "Session",
    "Storage",
    "URL",
    "Validator",
    "View",
];

fn builder_link(name: &str) -> bool {
    BUILDER_LINKS.contains(&name)
        || ["where", "orwhere", "orderby"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn is_model(class: &str) -> bool {
    class.split('\\').any(|segment| segment == "Models")
}

/// `find([1, 2])`: tömbbel kollekciót ad.
fn finds_many(name: &str, args: &ArgumentList<'_>) -> bool {
    if !name.starts_with("find") {
        return false;
    }
    args.arguments.iter().next().is_some_and(|arg| {
        let value = match arg {
            Argument::Positional(x) => x.value,
            Argument::Named(x) => x.value,
        };
        matches!(
            strip(value),
            Expression::Array(_) | Expression::LegacyArray(_)
        )
    })
}

/// Laravel-homlokzat-e a statikus hívás osztálya (teljes névvel, importtal, vagy import nélküli globális álnévvel).
fn is_facade_name(s: &State, raw: &str, class: &str) -> bool {
    let bare = raw.trim_start_matches('\\');
    class
        .trim_start_matches('\\')
        .starts_with("Illuminate\\Support\\Facades\\")
        || (FACADES.contains(&bare) && !s.imports.contains(bare))
}

/// A következő láncszem eredménye; `None`: innen nincs típus.
fn next_kind(kind: Kind, class: &str, name: &str, args: &ArgumentList<'_>) -> Option<Kind> {
    match kind {
        Kind::Facade => Some(Kind::Facade),
        Kind::Factory | Kind::Factories => match name {
            "count" | "times" => Some(Kind::Factories),
            "create" | "make" | "createquietly" | "makequietly" => {
                (kind == Kind::Factory).then_some(Kind::Model)
            }
            "createone" | "makeone" | "createonequietly" => Some(Kind::Model),
            "createmany" | "createmanyquietly" | "makemany" | "raw" | "lazy" => None,
            // állapot (`state`, `for`, `has`, saját `admin()`): a factory folytatódik
            _ => Some(kind),
        },
        _ if TYPE_CHANGING.contains(&name) => None,
        _ if builder_link(name) => Some(Kind::Builder),
        Kind::Model if SELF_ON_MODEL.contains(&name) => Some(Kind::Model),
        _ if FETCHERS.contains(&name) => (!finds_many(name, args)
            && (kind != Kind::Model || is_model(class)))
        .then_some(Kind::Model),
        Kind::Model => None,
        Kind::Builder | Kind::MaybeBuilder => Some(Kind::MaybeBuilder),
    }
}

impl Collector<'_, '_> {
    /// A lánc típusa, ha minden láncszeme igazolja.
    pub(super) fn chain_type(&self, s: &State, e: &Expression<'_>) -> Option<String> {
        let (class, kind) = self.chain_state(s, e)?;
        matches!(kind, Kind::Facade | Kind::Model | Kind::Builder).then_some(class)
    }

    fn chain_state(&self, s: &State, e: &Expression<'_>) -> Option<(String, Kind)> {
        match strip(e) {
            Expression::Instantiation(i) => self
                .class(i.class)
                .map(|x| (s.resolver.resolve_class(&x), Kind::Model)),
            Expression::Call(AstCall::StaticMethod(c)) => {
                // `Auth::user()`: nem az `Auth`, hanem a felhasználó-modell (késleltetett lánc)
                if self.is_auth_user(s, e) {
                    return None;
                }
                let raw = self.class(c.class)?;
                let class = s.resolver.resolve_class(&raw);
                if is_facade_name(s, &raw, &class) {
                    return Some((class, Kind::Facade));
                }
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let name = lossy(m.value).to_ascii_lowercase();
                let kind = match name.as_str() {
                    "factory" if c.argument_list.arguments.is_empty() => Kind::Factory,
                    "factory" => Kind::Factories,
                    name if TYPE_CHANGING.contains(&name) => return None,
                    name if builder_link(name) => Kind::Builder,
                    name if FETCHERS.contains(&name) => {
                        if finds_many(name, &c.argument_list) {
                            return None;
                        }
                        Kind::Model
                    }
                    // modellen az ismeretlen statikus hívás scope lehet
                    _ if is_model(&class) => Kind::MaybeBuilder,
                    _ => return None,
                };
                Some((class, kind))
            }
            Expression::Call(AstCall::Method(c)) => {
                // a `PendingRequest` nem építő metódusa (`->get()`) választ ad: a fogadó típusa nem a változóé
                if self.builtin_return_type(s, c.object).is_some() {
                    return None;
                }
                let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                    return None;
                };
                let (class, kind) = self
                    .container_type(s, c.object)
                    .or_else(|| self.this_call_type(s, c.object))
                    .map(|class| (class, Kind::Model))
                    .or_else(|| self.chain_state(s, c.object))?;
                let name = lossy(m.value).to_ascii_lowercase();
                let kind = next_kind(kind, &class, &name, &c.argument_list)?;
                Some((class, kind))
            }
            _ => None,
        }
    }

    /// `$q = $q->where(..)->with(..)`: a változó saját magából induló lánca, amelyben nincs típusváltó láncszem — a
    /// változó típusa marad.
    pub(super) fn self_chain_keeps(&self, e: &Expression<'_>, var: &str) -> bool {
        let mut current = strip(e);
        let mut linked = false;
        loop {
            match current {
                Expression::Call(AstCall::Method(c)) => {
                    let ClassLikeMemberSelector::Identifier(m) = &c.method else {
                        return false;
                    };
                    if TYPE_CHANGING.contains(&lossy(m.value).to_ascii_lowercase().as_str()) {
                        return false;
                    }
                    linked = true;
                    current = strip(c.object);
                }
                Expression::Variable(Variable::Direct(v)) => return linked && lossy(v.name) == var,
                _ => return false,
            }
        }
    }
}
