//! Az Eloquent / factory beépített metódus-táblája: mit ad vissza egy láncszem. Egy helyen: a frontend lánc-típusa
//! (`visitor/calls/chain.rs`) és az index késleltetett láncai (`index/returns/eloquent.rs`) is innen olvasnak.
//! Vendor-forrást nem olvasunk; a nevek kisbetűsek.

/// Kollekciót, számot, tömböt, logikai értéket vagy lapozót adó láncszemek: utánuk nincs típus.
pub(crate) const TYPE_CHANGING: &[&str] = &[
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
pub(crate) const FETCHERS: &[&str] = &[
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

/// Egy modell-példányon önmagát (vagy azonos osztályú példányt) adó metódusok.
pub(crate) const SELF_ON_MODEL: &[&str] = &[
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

pub(crate) fn builder_link(name: &str) -> bool {
    BUILDER_LINKS.contains(&name)
        || ["where", "orwhere", "orderby"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// A késleltetett lánc egy szemének jele: az argumentumai miatt nem egy modellt ad (`find($ids)`, `factory(3)`).
pub(crate) const MANY_MARK: char = '~';

/// A változóban tartott, nem-modell osztályú statikus / példány-lánc láncszemének jele (`Ns\Factory::!make`): a
/// projekt deklarált metódusának visszatérése dönt, deklaráció híján a láncszem az osztályt tartja meg (tábla).
pub const OWN_MARK: char = '!';

/// Egy factory-láncszem fajtája.
pub(crate) enum FactoryLink {
    /// `count` / `times`: több példány.
    Count,
    /// `create` / `make`: egy példánynál a modell, többnél kollekció.
    Create,
    /// `createOne` / `makeOne`: mindig a modell.
    CreateOne,
    /// Kollekció vagy tömb.
    Many,
    /// Állapot (`state`, `for`, `has`, saját `admin()`): a factory folytatódik.
    State,
}

pub(crate) fn factory_link(name: &str) -> FactoryLink {
    match name {
        "count" | "times" => FactoryLink::Count,
        "create" | "make" | "createquietly" | "makequietly" => FactoryLink::Create,
        "createone" | "makeone" | "createonequietly" => FactoryLink::CreateOne,
        "createmany" | "createmanyquietly" | "makemany" | "raw" | "lazy" => FactoryLink::Many,
        _ => FactoryLink::State,
    }
}

/// A lánc „elem” láncszeme: az előtte álló kollekció egy eleme (`foreach`, callback-paraméter).
pub const ELEMENT_LINK: &str = "[]";

/// Az `X::class` argumentumok jelölő láncszeme (`#0=App\Models\Song`): az előtte álló metódushoz tartozik.
pub const ARG_LINK: char = '#';

/// A kollekció egy elemét adó metódusok (kisbetűvel; a `find` / `random` / `pop` / `shift` listát adó alakja
/// `MANY_MARK`-os).
pub fn element_returning(lower: &str) -> bool {
    matches!(
        lower,
        "first"
            | "last"
            | "sole"
            | "firstorfail"
            | "firstwhere"
            | "find"
            | "random"
            | "pop"
            | "shift"
    )
}

/// Az elem-osztályt megtartó kollekció-metódusok (kisbetűvel).
pub fn keeps_elements(lower: &str) -> bool {
    matches!(
        lower,
        "filter" | "reject" | "values" | "unique" | "take" | "skip" | "reverse" | "only" | "except"
    ) || lower.starts_with("sortby")
        || lower.starts_with("where")
}
