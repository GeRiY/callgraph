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
