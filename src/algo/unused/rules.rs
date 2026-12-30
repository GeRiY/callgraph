//! A keretrendszer által hívott PHP-metódusok felismerése név, mappa és visszatérési típus alapján: az ilyenekre a
//! „nincs hívója” nem jelent halott kódot (Laravel: levelek, értesítések, form-request, policy, observer, scope,
//! accessor, relation, job / middleware életciklus; PHP-varázsmetódusok és szabvány-interfészek).

/// Mindig a keretrendszer hívja (kisbetűs név), osztálytól függetlenül.
const FRAMEWORK_NAMES: &[&str] = &[
    // levél, értesítés, broadcast, resource
    "build",
    "content",
    "envelope",
    "attachments",
    "headers",
    "via",
    "tomail",
    "todatabase",
    "tobroadcast",
    "tovonage",
    "toslack",
    "toarray",
    "tojson",
    "toresponse",
    "broadcaston",
    "broadcastas",
    "broadcastwith",
    "withresponse",
    // form request, validáció, szabály
    "rules",
    "authorize",
    "messages",
    "attributes",
    "prepareforvalidation",
    "passedvalidation",
    "failedvalidation",
    "withvalidator",
    "after",
    "passes",
    "validate",
    "message",
    // job, middleware, parancs, seeder, migráció
    "handle",
    "terminate",
    "failed",
    "middleware",
    "retryuntil",
    "backoff",
    "tags",
    "uniqueid",
    "displayname",
    "configure",
    "schedule",
    "commands",
    "run",
    "up",
    "down",
    "definition",
    // provider, kivétel, komponens
    "register",
    "boot",
    "booted",
    "provides",
    "when",
    "render",
    "report",
    "context",
    "mount",
    // modell
    "casts",
    "newfactory",
    "getroutekeyname",
    "resolveroutebinding",
    "resolvechildroutebinding",
    "touches",
    // observer
    "retrieved",
    "creating",
    "created",
    "updating",
    "updated",
    "saving",
    "saved",
    "deleting",
    "deleted",
    "restoring",
    "restored",
    "replicating",
    "forcedeleting",
    "forcedeleted",
    // szabvány PHP-interfészek
    "jsonserialize",
    "count",
    "getiterator",
    "offsetget",
    "offsetset",
    "offsetexists",
    "offsetunset",
    "current",
    "key",
    "next",
    "rewind",
    "valid",
];

/// A controller szabvány (resource) akciói: `Route::resource` / `apiResource` az osztályt köti be, a neveket nem.
const RESOURCE_ACTIONS: &[&str] = &[
    "index", "create", "store", "show", "edit", "update", "destroy",
];

/// Mappák (kisbetűs útszegmens), amelyek publikus metódusait a keretrendszer hívja (policy, observer, listener…).
const FRAMEWORK_DIRS: &[&str] = &[
    "policies",
    "observers",
    "listeners",
    "subscribers",
    "livewire",
    "filament",
    "nova",
];

/// A visszatérési típus relation / `Attribute` (Eloquent: tulajdonságként használt).
const RELATION_TYPES: &[&str] = &[
    "hasmany",
    "hasone",
    "belongsto",
    "morph",
    "hasmanythrough",
    "hasonethrough",
    "relation",
    "attribute",
];

/// A projekthez viszonyított út szegmensei, kisbetűvel (`\` és `/` egyaránt elválasztó).
fn segments(rel: &str) -> Vec<String> {
    rel.split(['/', '\\'])
        .map(str::to_ascii_lowercase)
        .collect()
}

/// A név `get…Attribute` / `set…Attribute` (Eloquent accessor / mutator); a kisbetűs nevet kapja.
fn accessor(lower: &str) -> bool {
    (lower.starts_with("get") || lower.starts_with("set"))
        && lower.ends_with("attribute")
        && lower.len() > "getattribute".len()
}

/// Az `előtag` + nagybetűvel kezdődő rész alak (`scopeActive`, `bootTrait`, `updatedTitle`).
fn prefixed(name: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(char::is_uppercase)
    })
}

/// A metódust a keretrendszer hívja-e (név, projekthez viszonyított út, publikus-e).
pub(super) fn framework_entry(name: &str, rel: &str, public: bool, resource: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("__") || accessor(&lower) {
        return true;
    }
    if prefixed(
        name,
        &[
            "scope",
            "boot",
            "initialize",
            "updated",
            "updating",
            "hydrate",
            "dehydrate",
        ],
    ) {
        return true;
    }
    if FRAMEWORK_NAMES.contains(&lower.as_str()) {
        return true;
    }
    if !public {
        return false;
    }
    let parts = segments(rel);
    // a resource-akciók csak akkor belépők, ha a route-fájlokban van `Route::resource` / `apiResource`
    if resource
        && parts.iter().any(|part| part == "controllers")
        && RESOURCE_ACTIONS.contains(&lower.as_str())
    {
        return true;
    }
    parts
        .iter()
        .any(|part| FRAMEWORK_DIRS.contains(&part.as_str()))
}

/// A mappa keretrendszer-felfedezésű (policy, observer, listener …): az osztályait nem kell hivatkozni.
pub(super) fn framework_folder(rel: &str) -> bool {
    segments(rel)
        .iter()
        .any(|part| FRAMEWORK_DIRS.contains(&part.as_str()))
}

/// A visszatérési típusból: Eloquent relation vagy `Attribute` (tulajdonságként hívott).
pub(super) fn relation_type(return_type: Option<&str>) -> bool {
    let Some(text) = return_type else {
        return false;
    };
    let lower = text.to_ascii_lowercase();
    RELATION_TYPES.iter().any(|kind| lower.contains(kind))
}

/// A keretrendszer alap-osztályainak (Eloquent `Model`) gyakran felülírt metódusai, kisbetűvel: ha az osztálynak
/// projekten kívüli őse van, az ilyen nevű metódus felülírás, amelyet a keretrendszer polimorf módon hív.
const BASE_METHODS: &[&str] = &[
    "save",
    "delete",
    "update",
    "fill",
    "push",
    "touch",
    "refresh",
    "fresh",
    "replicate",
    "forcedelete",
    "restore",
    "newquery",
    "neweloquentbuilder",
    "newcollection",
    "newpivot",
    "newfrombuilder",
    "gettable",
    "getkeyname",
    "getroutekey",
    "getattribute",
    "setattribute",
    "getforeignkey",
    "getmorphclass",
    "getconnectionname",
    "getcasts",
    "usestimestamps",
    "serializedate",
    "attributestoarray",
    "relationstoarray",
    "performinsert",
    "performupdate",
];

/// A név a keretrendszer alap-osztályának gyakran felülírt metódusa-e (`save`, `delete`, `newQuery` …).
pub(super) fn base_method(name: &str) -> bool {
    BASE_METHODS.contains(&name.to_ascii_lowercase().as_str())
}

/// A `->tulajdonság->metódus(` / `->tulajdonság?->metódus(` alakú hívás tulajdonságneve a forrássorból, kisbetűvel
/// (`$item->product->isInStock($n)` → `product`); a `$változó->metódus(` nem ilyen.
pub(super) fn receiver_property(line: &str, method: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let method = method.to_ascii_lowercase();
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for (at, _) in lower.match_indices(&method) {
        if !lower[at + method.len()..].trim_start().starts_with('(') {
            continue;
        }
        let Some(head) = lower[..at].strip_suffix("->") else {
            continue;
        };
        let head = head.strip_suffix('?').unwrap_or(head);
        let start = head
            .char_indices()
            .rev()
            .find(|(_, c)| !ident(*c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let property = &head[start..];
        if !property.is_empty() && head[..start].ends_with("->") {
            return Some(property.to_owned());
        }
    }
    None
}

/// Egy string-literál szerepe a forrássorában; a sorrend a kétely erőssége (a `string_role` a legerősebbet adja).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum StringRole {
    /// Tömbkulcs: `'total' => …`, `$row['total']`.
    Key,
    /// Összehasonlított érték: `=== 'open'`, `case 'open':`.
    Compared,
    /// Értékadás jobb oldala: `$this->status = 'open';`.
    Assigned,
    /// Bármi más (argumentum, lista-elem, összefűzés): dinamikus hívás neve is lehet.
    Other,
}

/// A `name` értékű string-literál (`'name'` / `"name"`, kis-/nagybetű-függetlenül) szerepe a sorban; több
/// előfordulásnál a legerősebb kétely, előfordulás nélkül (többsoros literál) `Other`.
pub(super) fn string_role(line: &str, name: &str) -> StringRole {
    let lower = line.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let mut role: Option<StringRole> = None;
    for quote in ['\'', '"'] {
        let needle = format!("{quote}{name}{quote}");
        for (at, _) in lower.match_indices(&needle) {
            let before = lower[..at].trim_end();
            let after = lower[at + needle.len()..].trim_start();
            let compared = ["==", "!=", "<=", ">="]
                .iter()
                .any(|op| before.ends_with(op) || after.starts_with(op))
                || before.ends_with("case");
            let one = if after.starts_with("=>")
                || (before.ends_with('[') && after.starts_with(']'))
            {
                StringRole::Key
            } else if compared {
                StringRole::Compared
            } else if before.ends_with('=') && !before.ends_with("=>") && after.starts_with(';') {
                StringRole::Assigned
            } else {
                StringRole::Other
            };
            role = role.max(Some(one));
        }
    }
    role.unwrap_or(StringRole::Other)
}

/// Útvonal-definíciós fájl-e (`routes/web.php`, `routes\api.php`).
pub(super) fn is_route_file(rel: &str) -> bool {
    let mut parts: Vec<&str> = rel.split(['/', '\\']).collect();
    parts.pop();
    parts.contains(&"routes")
}

/// PHP-forrás (a Blade nélkül).
pub(super) fn is_php_source(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".php") && !lower.ends_with(".blade.php")
}

/// Sablon: Blade, Vue / Svelte vagy JS / TS forrás (a PHP-metódust a nevével hívhatja).
pub(super) fn is_template(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".blade.php",
        ".phtml",
        ".twig",
        ".vue",
        ".svelte",
        ".js",
        ".jsx",
        ".mjs",
        ".cjs",
        ".ts",
        ".tsx",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}
