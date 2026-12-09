//! A mellékhatás-szabályok: egy hívás-cél (a `Leaf` szövege, a hívás kategóriája, a hívó nyelve) → a hatás fajtája.
//! A szabályok adat-táblák (osztály-név × metódus-név), hogy könnyű legyen bővíteni; a nevek a Laravel-homlokzatok
//! (`DB`, `Mail`, `Cache` …), a Guzzle-kliens, a PHP natív függvényei és a JS `fetch` / `axios` / böngésző-API-k.
//! A `?::név` (ismeretlen fogadó) csak a jellegzetes írás-igéknél ad (bizonytalan) hatást.
//!
//! Python, Rust, Go: a szabványkönyvtár és a legelterjedtebb csomagok (fájl, HTTP, adatbázis, folyamat-indítás,
//! napló). A modul / csomag nevével hívott cél (`os.remove`, `std::fs::write`, `exec.Command`) biztos; a csak
//! változónév szerint felismert fogadó (`session.commit`, `logger.info`, `db.Exec`) mindig `?`-es.

use crate::index::UNKNOWN_RECEIVER;

/// A mellékhatás fajtája; a sorrend a kimenet sorrendje.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Effect {
    DbWrite,
    DbRead,
    Event,
    Queue,
    Mail,
    Http,
    Cache,
    Files,
    /// Külső folyamat indítása (`subprocess.run`, `Command::new`, `exec.Command`).
    Exec,
    Log,
    Emit,
    Navigate,
    Storage,
}

impl Effect {
    /// Minden fajta, a kimenet sorrendjében.
    pub(crate) const ALL: [Effect; 13] = [
        Effect::DbWrite,
        Effect::DbRead,
        Effect::Event,
        Effect::Queue,
        Effect::Mail,
        Effect::Http,
        Effect::Cache,
        Effect::Files,
        Effect::Exec,
        Effect::Log,
        Effect::Emit,
        Effect::Navigate,
        Effect::Storage,
    ];

    /// A kimenet sor-címkéje (rövid, angol szó, mint a `trace` többi sora).
    pub(crate) fn label(self) -> &'static str {
        match self {
            Effect::DbWrite => "db write",
            Effect::DbRead => "db read",
            Effect::Event => "event",
            Effect::Queue => "queue",
            Effect::Mail => "mail",
            Effect::Http => "http",
            Effect::Cache => "cache",
            Effect::Files => "files",
            Effect::Exec => "exec",
            Effect::Log => "log",
            Effect::Emit => "emit",
            Effect::Navigate => "navigate",
            Effect::Storage => "storage",
        }
    }
}

/// A hívó fájl nyelvcsaládja (a szabály-táblák ezt választják).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Php,
    Js,
    Python,
    Rust,
    Go,
    /// Nincs szabály-tábla (Swift, Kotlin …): a kimenet ezt kimondja, nem állít „nincs mellékhatás”-t.
    Other,
}

/// A szabály-táblával bíró nyelvek a „nincs szabály” sorhoz.
pub(crate) const RULED: &str = "PHP / JS / Python / Rust / Go";

/// A fájl nyelvcsaládja a kiterjesztéséből.
pub(crate) fn family_of(path: &str) -> Family {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext.to_ascii_lowercase().as_str() {
        "php" => Family::Php,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "vue" | "svelte" => Family::Js,
        "py" | "pyi" => Family::Python,
        "rs" => Family::Rust,
        "go" => Family::Go,
        _ => Family::Other,
    }
}

/// A fájl kiterjesztése ponttal (`.swift`), ha a nyelvére nincs szabály-tábla.
pub(crate) fn unruled_extension(path: &str) -> Option<String> {
    if family_of(path) != Family::Other {
        return None;
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| format!(".{}", ext.to_ascii_lowercase()))
}

/// A besorolás eredménye.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Verdict {
    pub effect: Effect,
    /// Maga a szabály találgatás (ismeretlen fogadó): a hatás `?`-es.
    pub guess: bool,
    /// Osztály-példányosítás a névtere szerint (nem hívás): gyengébb jel, a hívás-találat elnyomja.
    pub class_only: bool,
}

impl Verdict {
    fn sure(effect: Effect) -> Option<Self> {
        Some(Self {
            effect,
            guess: false,
            class_only: false,
        })
    }

    fn guessed(effect: Effect) -> Option<Self> {
        Some(Self {
            effect,
            guess: true,
            class_only: false,
        })
    }

    fn class(effect: Effect) -> Option<Self> {
        Some(Self {
            effect,
            guess: false,
            class_only: true,
        })
    }
}

/// Egy szabály: az osztály rövid neve (üres lista: bármelyik) és a metódus kisbetűs neve (üres lista: bármelyik).
struct Rule {
    effect: Effect,
    classes: &'static [&'static str],
    methods: &'static [&'static str],
}

const fn rule(
    effect: Effect,
    classes: &'static [&'static str],
    methods: &'static [&'static str],
) -> Rule {
    Rule {
        effect,
        classes,
        methods,
    }
}

/// A HTTP-kérést indító igék (kisbetűvel); a válasz metódusai (`failed`, `json`, `status` …) nem.
const HTTP_VERBS: &[&str] = &[
    "get",
    "post",
    "put",
    "patch",
    "delete",
    "head",
    "request",
    "send",
    "sendasync",
    "requestasync",
    "getasync",
    "postasync",
    "pool",
];

/// A `DB::table(..)->` lánc író igéi (kisbetűvel): ha ugyanazon a hívási helyen állnak, a lánc egy db write.
const DB_CHAIN_WRITES: &[&str] = &[
    "insert",
    "insertgetid",
    "insertorignore",
    "insertusing",
    "update",
    "updateorinsert",
    "upsert",
    "delete",
    "increment",
    "decrement",
    "truncate",
];

/// Statikus / homlokzat-hívások (`DB::table`, `Mail::to`): osztály-rövidnév szerint. A sorrend számít (az első
/// találat nyer).
const STATIC_RULES: &[Rule] = &[
    rule(
        Effect::DbWrite,
        &["DB"],
        &[
            "insert",
            "update",
            "delete",
            "statement",
            "unprepared",
            "upsert",
            "truncate",
            "insertgetid",
        ],
    ),
    rule(
        Effect::DbRead,
        &["DB"],
        &["table", "select", "selectone", "scalar", "cursor"],
    ),
    rule(Effect::Event, &["Event"], &["dispatch", "fire", "until"]),
    rule(Effect::Queue, &["Bus", "Queue"], &[]),
    rule(Effect::Mail, &["Mail", "Notification"], &[]),
    // a `Http::` homlokzaton csak a kérés-igék hatás (a `failed` / `json` / `status` a válasz metódusa)
    rule(Effect::Http, &["Http"], HTTP_VERBS),
    rule(Effect::Http, &["Client"], HTTP_VERBS),
    // a `Http::timeout(10)->post($url)` lánc feloldott célja: a kérés-építő (`PendingRequest`) kérés-igéi
    rule(Effect::Http, &["PendingRequest"], HTTP_VERBS),
    rule(Effect::Cache, &["Cache"], &[]),
    rule(
        Effect::Files,
        &["File"],
        &[
            "put",
            "delete",
            "append",
            "prepend",
            "move",
            "copy",
            "makedirectory",
            "deletedirectory",
            "replace",
            "chmod",
        ],
    ),
    rule(Effect::Files, &["Storage"], &[]),
    rule(Effect::Log, &["Log"], &[]),
];

/// Bármilyen fogadójú metódushívások, amelyek a nevükből is hatást jeleznek.
const METHOD_RULES: &[Rule] = &[rule(Effect::Mail, &[], &["notify", "notifynow"])];

/// Önálló (névtér nélküli) függvényhívások kisbetűs neve szerint.
const FUNCTION_RULES: &[Rule] = &[
    rule(Effect::Event, &[], &["event"]),
    rule(
        Effect::Queue,
        &[],
        &["dispatch", "dispatch_sync", "dispatch_now"],
    ),
    rule(Effect::Cache, &[], &["cache"]),
    rule(Effect::Log, &[], &["logger", "info", "error_log"]),
    rule(Effect::Mail, &[], &["mail"]),
    rule(
        Effect::Files,
        &[],
        &[
            "file_put_contents",
            "fopen",
            "fwrite",
            "fputs",
            "unlink",
            "mkdir",
            "rmdir",
            "rename",
            "copy",
            "touch",
        ],
    ),
    rule(
        Effect::Http,
        &[],
        &["curl_exec", "curl_init", "curl_multi_exec"],
    ),
];

/// Eloquent-írás: a modellen (vagy a lekérdezés-építőjén) állapotot módosító metódusok (kisbetűvel).
const MODEL_WRITES: &[&str] = &[
    "save",
    "create",
    "update",
    "delete",
    "forcedelete",
    "increment",
    "decrement",
    "insert",
    "upsert",
    "firstorcreate",
    "updateorcreate",
    "updateorinsert",
    "insertgetid",
    "sync",
    "syncwithoutdetaching",
    "toggle",
    "attach",
    "detach",
    "destroy",
    "restore",
    "touch",
    "createmany",
    "truncate",
];

/// Eloquent-olvasás (kisbetűvel).
const MODEL_READS: &[&str] = &[
    "find",
    "findorfail",
    "findmany",
    "where",
    "wherein",
    "get",
    "first",
    "firstorfail",
    "firstwhere",
    "all",
    "count",
    "exists",
    "pluck",
    "query",
    "with",
    "paginate",
    "simplepaginate",
    "sum",
    "max",
    "min",
    "avg",
    "latest",
    "oldest",
    "value",
    "orderby",
    "select",
];

/// A keretrendszer ORM-ős-osztályai (teljes névvel): a rajtuk hívott mentő / törlő metódus az adatbázisba ír. Egy
/// modell felülírt `save`-jének `parent::save(..)` hívása ide oldódik fel.
const ORM_BASES: &[&str] = &[
    "Illuminate\\Database\\Eloquent\\Model",
    "Illuminate\\Database\\Eloquent\\Relations\\Pivot",
    "Illuminate\\Database\\Eloquent\\Relations\\MorphPivot",
    "Illuminate\\Foundation\\Auth\\User",
];

/// Az ORM-ősön hívott (és a modellben felülírható) író metódusok (kisbetűvel).
const ORM_BASE_WRITES: &[&str] = &[
    "save",
    "savequietly",
    "update",
    "updatequietly",
    "delete",
    "deletequietly",
    "forcedelete",
    "push",
    "touch",
    "increment",
    "decrement",
];

/// Az ORM-ősön hívott olvasó metódusok (kisbetűvel).
const ORM_BASE_READS: &[&str] = &["refresh", "fresh", "load", "loadmissing"];

/// A reláció-lánc lezáró / összesítő metódusai (kisbetűvel): a reláció-metódus hívása után (`$m->items()->count()`)
/// a lekérdezés biztosan lefut.
const RELATION_TERMINALS: &[&str] = &[
    "count",
    "exists",
    "doesntexist",
    "sum",
    "avg",
    "min",
    "max",
    "get",
    "first",
    "pluck",
    "value",
    "paginate",
];

/// A keretrendszer magjának gyökér-névterei: az ilyen osztály be nem sorolt hívása nem „nem követett vendor-hívás”
/// (segéd-, kérés-, gyűjtemény-metódusok tömege volna).
const FRAMEWORK_ROOTS: &[&str] = &[
    "Illuminate",
    "Symfony",
    "Carbon",
    "Psr",
    "Inertia",
    "Livewire",
    "Filament",
];

/// A vendor-kliensen kérést indító igék (kisbetűvel): a kliens-nevű osztályon (bizonytalan) http-hatás.
const CLIENT_VERBS: &[&str] = &["get", "post", "put", "patch", "delete", "request", "send"];

/// Ismeretlen fogadójú (`?::név`) PHP-hívás: ezek a nevek jeleznek (bizonytalan) hatást.
const NAME_ONLY_WRITES: &[&str] = &[
    "save",
    "create",
    "update",
    "delete",
    "forcedelete",
    "increment",
    "decrement",
    "insert",
    "upsert",
    "firstorcreate",
    "updateorcreate",
    "sync",
    "attach",
    "detach",
    "destroy",
    "restore",
];

/// A névtér-szegmensek, amelyek egy példányosított osztályt hatássá tesznek (a `trace` `effect_label`-jével azonos).
const CLASS_SEGMENTS: &[(&str, Effect)] = &[
    ("Events", Effect::Event),
    ("Jobs", Effect::Queue),
    ("Mail", Effect::Mail),
    ("Notifications", Effect::Mail),
];

/// HTTP-igék a Python `requests` / `httpx` modulon (kisbetűvel).
const PY_HTTP_VERBS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "request", "stream",
];

/// A naplózás szintjei (Python `logging` és a naplózó-objektumok; kisbetűvel).
const LOG_LEVELS: &[&str] = &[
    "debug",
    "info",
    "warning",
    "warn",
    "error",
    "exception",
    "critical",
    "fatal",
    "log",
];

/// Python: modul × függvény (`os.remove`, `requests.post`); a modul a teljes fogadó (`urllib.request`).
const PY_MODULE_RULES: &[Rule] = &[
    rule(
        Effect::Files,
        &["os"],
        &[
            "remove",
            "unlink",
            "rename",
            "renames",
            "replace",
            "mkdir",
            "makedirs",
            "rmdir",
            "removedirs",
            "chmod",
            "chown",
            "symlink",
            "link",
            "truncate",
        ],
    ),
    rule(
        Effect::Exec,
        &["os"],
        &[
            "system",
            "popen",
            "execv",
            "execve",
            "execvp",
            "execl",
            "execlp",
            "spawnl",
            "spawnv",
            "spawnlp",
            "spawnvp",
            "startfile",
        ],
    ),
    rule(
        Effect::Files,
        &["shutil"],
        &["copy", "copy2", "copyfile", "copytree", "move", "rmtree"],
    ),
    rule(Effect::Http, &["requests", "httpx"], PY_HTTP_VERBS),
    rule(
        Effect::Http,
        &["urllib.request", "urllib"],
        &["urlopen", "urlretrieve"],
    ),
    rule(
        Effect::Exec,
        &["subprocess"],
        &[
            "run",
            "popen",
            "call",
            "check_call",
            "check_output",
            "getoutput",
            "getstatusoutput",
        ],
    ),
    rule(Effect::Log, &["logging"], LOG_LEVELS),
];

/// Django-kezelő (`Order.objects.<ige>`): író és olvasó igék.
const DJANGO_WRITES: &[&str] = &[
    "create",
    "bulk_create",
    "bulk_update",
    "update",
    "delete",
    "get_or_create",
    "update_or_create",
];
const DJANGO_READS: &[&str] = &[
    "get",
    "filter",
    "exclude",
    "all",
    "count",
    "first",
    "last",
    "exists",
    "values",
    "values_list",
    "aggregate",
    "annotate",
    "order_by",
    "select_related",
    "prefetch_related",
    "raw",
];

/// Adatbázis-kapcsolatra utaló változónevek (Python: SQLAlchemy session, DB-API kurzor; Go: `database/sql`, gorm).
const DB_HANDLES: &[&str] = &[
    "session",
    "db",
    "tx",
    "conn",
    "connection",
    "cursor",
    "cur",
    "engine",
    "stmt",
    "pool",
    "database",
];

/// Python: író / olvasó igék egy adatbázis-kapcsolat nevű változón (mindig bizonytalan).
const PY_DB_WRITES: &[&str] = &[
    "add",
    "add_all",
    "merge",
    "commit",
    "flush",
    "execute",
    "executemany",
    "bulk_save_objects",
    "bulk_insert_mappings",
];
const PY_DB_READS: &[&str] = &[
    "query",
    "scalars",
    "scalar",
    "fetchall",
    "fetchone",
    "fetchmany",
];

/// Naplózóra utaló változónevek.
const LOGGER_NAMES: &[&str] = &["logger", "log", "_logger", "_log"];

/// Rust: a `fs` modul (std, tokio, async-std) fájlműveletei.
const RUST_FS: &[&str] = &[
    "write",
    "read",
    "read_to_string",
    "read_dir",
    "remove_file",
    "remove_dir",
    "remove_dir_all",
    "create_dir",
    "create_dir_all",
    "rename",
    "copy",
    "hard_link",
    "set_permissions",
];

/// Rust: a `reqwest` / `ureq` kérés-igéi.
const RUST_HTTP: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "request", "execute", "send", "call",
];

/// Go: csomag × függvény (`os.WriteFile`, `exec.Command`; kisbetűvel).
const GO_PACKAGE_RULES: &[Rule] = &[
    rule(
        Effect::Files,
        &["os"],
        &[
            "writefile",
            "create",
            "createtemp",
            "openfile",
            "open",
            "readfile",
            "readdir",
            "remove",
            "removeall",
            "mkdir",
            "mkdirall",
            "mkdirtemp",
            "rename",
            "chmod",
            "chown",
            "truncate",
            "symlink",
            "link",
        ],
    ),
    rule(
        Effect::Files,
        &["ioutil"],
        &["writefile", "readfile", "readdir", "tempfile", "tempdir"],
    ),
    rule(Effect::Exec, &["os"], &["startprocess"]),
    rule(Effect::Exec, &["exec"], &["command", "commandcontext"]),
    rule(Effect::Exec, &["syscall"], &["exec", "forkexec"]),
    rule(
        Effect::Http,
        &["http"],
        &[
            "get",
            "post",
            "postform",
            "head",
            "newrequest",
            "newrequestwithcontext",
        ],
    ),
    rule(
        Effect::Log,
        &["log"],
        &[
            "print", "printf", "println", "fatal", "fatalf", "fatalln", "panic", "panicf",
            "panicln",
        ],
    ),
    rule(
        Effect::Log,
        &["slog"],
        &[
            "debug",
            "info",
            "warn",
            "error",
            "log",
            "debugcontext",
            "infocontext",
            "warncontext",
            "errorcontext",
        ],
    ),
];

/// Go: író / olvasó igék egy adatbázis-kapcsolat nevű változón (`database/sql`; mindig bizonytalan).
const GO_DB_WRITES: &[&str] = &["exec", "execcontext"];
const GO_DB_READS: &[&str] = &["query", "queryrow", "querycontext", "queryrowcontext"];
/// Go: a gorm igéi; csak a `db` / `tx` nevű változón (a `session.Save`, `pool.Get` más is lehet).
const GORM_WRITES: &[&str] = &["create", "save", "delete", "update", "updates"];
const GORM_READS: &[&str] = &["first", "find"];

/// Go: naplózó-metódusok egy naplózó nevű változón.
const GO_LOGGER_METHODS: &[&str] = &[
    "print", "printf", "println", "debug", "debugf", "info", "infof", "warn", "warnf", "error",
    "errorf", "fatal", "fatalf",
];

fn matches_rule(rules: &[Rule], class: Option<&str>, method: &str) -> Option<Effect> {
    rules
        .iter()
        .find(|rule| {
            (rule.classes.is_empty() || class.is_some_and(|c| rule.classes.contains(&c)))
                && (rule.methods.is_empty() || rule.methods.contains(&method))
        })
        .map(|rule| rule.effect)
}

/// Az osztály névtér-szegmensei (az utolsó, az osztály maga nélkül).
fn namespace_effect(class_path: &str) -> Option<Effect> {
    let mut segments: Vec<&str> = class_path.split('\\').collect();
    segments.pop();
    CLASS_SEGMENTS
        .iter()
        .find(|(segment, _)| segments.contains(segment))
        .map(|&(_, effect)| effect)
}

/// A keretrendszer ORM-ősének metódusa-e a levél (`Illuminate\Database\Eloquent\Model::save`), és ha igen, a
/// hatása: írás (`save`, `delete` …) vagy olvasás (`refresh`, `load`).
fn orm_base_effect(class_path: &str, method: &str) -> Option<Effect> {
    if !ORM_BASES.contains(&class_path.trim_start_matches('\\')) {
        return None;
    }
    if ORM_BASE_WRITES.contains(&method) {
        Some(Effect::DbWrite)
    } else if ORM_BASE_READS.contains(&method) {
        Some(Effect::DbRead)
    } else {
        None
    }
}

/// A levél az ORM-ős `name` nevű író metódusa-e (`Illuminate\Database\Eloquent\Model::save` a `save`-hez): a
/// modell felülírásának `parent::save(..)` hívása.
pub(crate) fn orm_base_write(text: &str, name: &str) -> bool {
    match split_text(text) {
        (Some(class_path), method) => {
            method.eq_ignore_ascii_case(name)
                && orm_base_effect(class_path, &method.to_ascii_lowercase())
                    == Some(Effect::DbWrite)
        }
        (None, _) => false,
    }
}

/// A modellben felülírható ORM-író metódus neve-e (`save`, `delete`, `update` …; a kis- és nagybetű nem számít).
pub(crate) fn orm_write_name(name: &str) -> bool {
    ORM_BASE_WRITES.contains(&name.to_ascii_lowercase().as_str())
}

/// `DB::table` a levél szövege (névtér nélkül is, teljes névvel is).
pub(crate) fn is_db_table(text: &str) -> bool {
    matches!(split_text(text), (Some(class), method) if short(class) == "DB" && method.eq_ignore_ascii_case("table"))
}

/// A `?::név` levél neve, ha író ige a `DB::table` láncban (kisbetűs ige).
pub(crate) fn db_chain_write(text: &str) -> Option<String> {
    let name = text.strip_prefix(UNKNOWN_RECEIVER)?.to_ascii_lowercase();
    DB_CHAIN_WRITES.contains(&name.as_str()).then_some(name)
}

/// A cél-szöveg `osztály-út` / `metódus` felbontása (`App\Models\Order::create`; `fetch` → nincs osztály).
fn split_text(text: &str) -> (Option<&str>, &str) {
    match text.rsplit_once("::") {
        Some((class, method)) => (Some(class), method),
        None => (None, text),
    }
}

/// Az osztály-út utolsó szegmense.
pub(crate) fn short(class_path: &str) -> &str {
    class_path.rsplit('\\').next().unwrap_or(class_path)
}

/// A levél neve lezáró / összesítő metódus-e (`?::count`, `…\HasMany::exists`): a reláció-lánc lekérdezése lefut.
pub(crate) fn relation_terminal(text: &str) -> bool {
    let (_, method) = split_text(text);
    RELATION_TERMINALS.contains(&method.to_ascii_lowercase().as_str())
}

/// A PHP-levél osztály-útja, ha névteres, nem a keretrendszer magjába tartozó osztály metódusa
/// (`Acme\Sdk\Client::table` → `Acme\Sdk\Client`): vendor-jelölt (hogy a projekté-e, azt a hívó dönti el).
pub(crate) fn vendor_class(text: &str, family: Family) -> Option<&str> {
    if family != Family::Php || text.starts_with(UNKNOWN_RECEIVER) {
        return None;
    }
    let (class_path, _) = split_text(text);
    let class_path = class_path?.trim_start_matches('\\');
    let (root, _) = class_path.split_once('\\')?;
    (!FRAMEWORK_ROOTS.contains(&root)).then_some(class_path)
}

/// Kliens-nevű-e az osztály (`StripeClient`, `BillingApi`, `HttpGateway`): a kérés-igéje http-hatást sejtet.
fn client_like(class: &str) -> bool {
    class.ends_with("Client")
        || class.ends_with("Api")
        || class.ends_with("API")
        || class.contains("Http")
}

/// A kimenetben mutatott név: névtér nélkül (`Illuminate\Support\Facades\Mail::to` → `Mail::to`, a függvény `event()`).
pub(crate) fn display(text: &str) -> String {
    if text.starts_with(UNKNOWN_RECEIVER) {
        return text.to_owned();
    }
    match split_text(text) {
        (Some(class), method) => format!("{}::{method}", short(class)),
        (None, name) if name.contains('\\') => short(name).to_owned(),
        (None, name) if name.chars().all(|c| c.is_alphanumeric() || c == '_') => {
            format!("{name}()")
        }
        (None, name) => name.to_owned(),
    }
}

/// Egy hívás-cél besorolása: `text` a `Leaf` szövege, `category` a hívás kategóriája, `family` a hívó nyelve.
pub(crate) fn classify(text: &str, category: &str, family: Family) -> Option<Verdict> {
    match family {
        Family::Php => classify_php(text, category),
        Family::Js => classify_js(text, category),
        Family::Python => classify_python(text),
        Family::Rust => classify_rust(text),
        Family::Go => classify_go(text),
        Family::Other => None,
    }
}

/// A kimenetben mutatott név a hívó nyelve szerint: Rustban az út utolsó két tagja (`std::fs::write` →
/// `fs::write`, `std::process::Command::new` → `Command::new`), másutt a [`display`].
pub(crate) fn label_of(text: &str, family: Family) -> String {
    if family != Family::Rust || text.starts_with(UNKNOWN_RECEIVER) {
        return display(text);
    }
    let segments: Vec<&str> = text.split("::").collect();
    let from = segments.len().saturating_sub(2);
    segments[from..].join("::")
}

/// Python / Go: fel nem oldott, objektumon hívott metódus (`builder.finish`), amelyre szabály sincs: a hívás mögé
/// a bejárás nem lát be, ezért „nem követett” (mint a PHP `?::név`). A beépített / szabványkönyvtári hívás nem az.
pub(crate) fn unfollowed_method(text: &str, category: &str, family: Family) -> bool {
    matches!(family, Family::Python | Family::Go)
        && category == "external_call"
        && text.contains('.')
}

fn classify_php(text: &str, category: &str) -> Option<Verdict> {
    // ismeretlen fogadó: csak az író / kiváltó igék, mindig bizonytalanul
    if let Some(name) = text.strip_prefix(UNKNOWN_RECEIVER) {
        let name = name.to_ascii_lowercase();
        return if NAME_ONLY_WRITES.contains(&name.as_str()) {
            Verdict::guessed(Effect::DbWrite)
        } else if name == "dispatch" {
            Verdict::guessed(Effect::Queue)
        } else if matches!(name.as_str(), "notify" | "notifynow") {
            Verdict::guessed(Effect::Mail)
        } else {
            None
        };
    }
    let (class_path, method) = split_text(text);
    let method = method.to_ascii_lowercase();
    let Some(class_path) = class_path else {
        // `new X` (az osztály teljes neve) vagy önálló függvény
        if text.contains('\\') || category == "instantiation" {
            return namespace_effect(text).and_then(Verdict::class);
        }
        return matches_rule(FUNCTION_RULES, None, &method).and_then(Verdict::sure);
    };
    let class = short(class_path);
    // a homlokzatok: a (kényelmesen) rövid név dönt
    if let Some(effect) = matches_rule(STATIC_RULES, Some(class), &method) {
        return Verdict::sure(effect);
    }
    // az ORM-ős metódusa (`parent::save(..)` egy modell felülírásában, `Model` típusú fogadó): biztos db-hatás
    if let Some(effect) = orm_base_effect(class_path, &method) {
        return Verdict::sure(effect);
    }
    // egy eseményen / jobon hívott `dispatch` (a `Dispatchable` trait): a névtér dönt
    if matches!(
        method.as_str(),
        "dispatch" | "dispatchsync" | "dispatchif" | "dispatchunless" | "dispatchnow"
    ) && let Some(effect @ (Effect::Event | Effect::Queue)) = namespace_effect(class_path)
    {
        return Verdict::sure(effect);
    }
    // Eloquent: modell-kategóriájú vagy `Models` névterű osztály
    let model = matches!(category, "model_use" | "orm_relation")
        || class_path.split('\\').any(|segment| segment == "Models");
    if model {
        if MODEL_WRITES.contains(&method.as_str()) {
            return Verdict::sure(Effect::DbWrite);
        }
        if MODEL_READS.contains(&method.as_str()) {
            return Verdict::sure(Effect::DbRead);
        }
    }
    if let Some(effect) = matches_rule(METHOD_RULES, Some(class), &method) {
        return Verdict::sure(effect);
    }
    // be nem sorolt vendor-kliens kérés-igéje (`Acme\Billing\BillingApi::post`): valószínűleg http
    if CLIENT_VERBS.contains(&method.as_str())
        && client_like(class)
        && vendor_class(text, Family::Php).is_some()
    {
        return Verdict::guessed(Effect::Http);
    }
    None
}

fn classify_js(text: &str, category: &str) -> Option<Verdict> {
    let lower = text.to_ascii_lowercase();
    let head = lower.split(['.', ':']).next().unwrap_or("");
    if category == "http_call"
        || matches!(
            lower.as_str(),
            "fetch" | "$fetch" | "usefetch" | "window.fetch"
        )
        || matches!(head, "axios" | "$http" | "ky")
    {
        return Verdict::sure(Effect::Http);
    }
    if category == "vue_emit" || matches!(lower.as_str(), "$emit" | "emit") {
        return Verdict::sure(Effect::Emit);
    }
    if matches!(head, "localstorage" | "sessionstorage") {
        return Verdict::sure(Effect::Storage);
    }
    if matches!(head, "router" | "$router" | "inertia")
        || lower.starts_with("window.location")
        || lower == "navigateto"
    {
        return Verdict::sure(Effect::Navigate);
    }
    None
}

/// A pontozott cél fogadója és neve kisbetűvel: `order.objects.create` → (`order.objects`, `create`); a lánc végén
/// álló `.write_text` fogadója üres, a pont nélküli névé is.
fn dotted(lower: &str) -> (&str, &str) {
    lower.rsplit_once('.').unwrap_or(("", lower))
}

/// A fogadó utolsó tagja (`self.session` → `session`).
fn last_segment(receiver: &str) -> &str {
    receiver.rsplit('.').next().unwrap_or(receiver)
}

fn classify_python(text: &str) -> Option<Verdict> {
    let lower = text.to_ascii_lowercase();
    if !lower.contains('.') {
        // beépített / közvetlenül importált függvény
        return match lower.as_str() {
            "open" => Verdict::sure(Effect::Files),
            "urlopen" | "urlretrieve" => Verdict::sure(Effect::Http),
            _ => None,
        };
    }
    let (receiver, name) = dotted(&lower);
    if let Some(effect) = matches_rule(PY_MODULE_RULES, Some(receiver), name) {
        return Verdict::sure(effect);
    }
    let last = last_segment(receiver);
    // Django: a `Modell.objects` kezelő igéi
    if last == "objects" {
        if DJANGO_WRITES.contains(&name) {
            return Verdict::sure(Effect::DbWrite);
        }
        if DJANGO_READS.contains(&name) {
            return Verdict::sure(Effect::DbRead);
        }
        return None;
    }
    // innen csak a változó neve (és az ige) jelez: mindig bizonytalan
    if DB_HANDLES.contains(&last) {
        if PY_DB_WRITES.contains(&name) {
            return Verdict::guessed(Effect::DbWrite);
        }
        if PY_DB_READS.contains(&name) {
            return Verdict::guessed(Effect::DbRead);
        }
    }
    if LOGGER_NAMES.contains(&last) && LOG_LEVELS.contains(&name) {
        return Verdict::guessed(Effect::Log);
    }
    match name {
        // pathlib: a `Path` típusa nem ismert, a név jellegzetes
        "write_text" | "write_bytes" => Verdict::guessed(Effect::Files),
        // modell-példány mentése (Django); a fogadó típusa nem ismert
        "save" if !receiver.is_empty() && receiver != "self" => Verdict::guessed(Effect::DbWrite),
        _ => None,
    }
}

fn classify_rust(text: &str) -> Option<Verdict> {
    // az ismeretlen fogadójú metódus (`?::status`) nem hatás: a lánc elejét (`Command::new`) soroljuk be
    if text.starts_with(UNKNOWN_RECEIVER) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if let Some(mac) = lower.strip_suffix('!') {
        let (path, name) = mac.rsplit_once("::").unwrap_or(("", mac));
        if matches!(path, "" | "log" | "tracing" | "slog")
            && matches!(name, "trace" | "debug" | "info" | "warn" | "error")
        {
            return Verdict::sure(Effect::Log);
        }
        // `sqlx::query!("…")`: az SQL szövege dönti el, hogy ír-e — bizonytalan írás
        if path == "sqlx" && name.starts_with("query") {
            return Verdict::guessed(Effect::DbWrite);
        }
        return None;
    }
    let segments: Vec<&str> = lower.split("::").collect();
    let (&name, path) = segments.split_last()?;
    let (&head, &owner) = (path.first()?, path.last()?);
    if (owner == "fs" || head == "fs_err") && RUST_FS.contains(&name) {
        return Verdict::sure(Effect::Files);
    }
    let opens = match owner {
        "file" => matches!(name, "create" | "create_new" | "open" | "options"),
        "openoptions" => name == "new",
        _ => false,
    };
    if opens {
        // feloldott út (`std::fs::File::create`): biztos; a puszta `File::create` importja nem ismert
        return if path.contains(&"fs") {
            Verdict::sure(Effect::Files)
        } else {
            Verdict::guessed(Effect::Files)
        };
    }
    if owner == "command" && name == "new" {
        // `clap::Command::new` nem folyamat-indítás: csak a `process` modulé biztos, a puszta név találgatás
        return if path.contains(&"process") {
            Verdict::sure(Effect::Exec)
        } else if path.len() == 1 {
            Verdict::guessed(Effect::Exec)
        } else {
            None
        };
    }
    if matches!(head, "reqwest" | "ureq") && RUST_HTTP.contains(&name) {
        return Verdict::sure(Effect::Http);
    }
    if head == "sqlx" && name.starts_with("query") {
        return Verdict::guessed(Effect::DbWrite);
    }
    if head == "diesel" && matches!(name, "insert_into" | "replace_into" | "update" | "delete") {
        return Verdict::sure(Effect::DbWrite);
    }
    None
}

fn classify_go(text: &str) -> Option<Verdict> {
    let lower = text.to_ascii_lowercase();
    let (receiver, name) = dotted(&lower);
    if receiver.is_empty() {
        return None;
    }
    if let Some(effect) = matches_rule(GO_PACKAGE_RULES, Some(receiver), name) {
        return Verdict::sure(effect);
    }
    // `io.Copy` / `io.WriteString`: a cél bármilyen `Writer` lehet (fájl, válasz): bizonytalan
    if receiver == "io" && matches!(name, "copy" | "copyn" | "writestring") {
        return Verdict::guessed(Effect::Files);
    }
    // innen csak a változó neve (és az ige) jelez: mindig bizonytalan
    let last = last_segment(receiver);
    if DB_HANDLES.contains(&last) {
        if GO_DB_WRITES.contains(&name) {
            return Verdict::guessed(Effect::DbWrite);
        }
        if GO_DB_READS.contains(&name) {
            return Verdict::guessed(Effect::DbRead);
        }
    }
    if matches!(last, "db" | "tx") {
        if GORM_WRITES.contains(&name) {
            return Verdict::guessed(Effect::DbWrite);
        }
        if GORM_READS.contains(&name) {
            return Verdict::guessed(Effect::DbRead);
        }
    }
    if last.contains("client") && name == "do" {
        return Verdict::guessed(Effect::Http);
    }
    if LOGGER_NAMES.contains(&last) && GO_LOGGER_METHODS.contains(&name) {
        return Verdict::guessed(Effect::Log);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn php(text: &str, category: &str) -> Option<(Effect, bool)> {
        classify(text, category, Family::Php).map(|v| (v.effect, v.guess))
    }

    #[test]
    fn eloquent_writes_and_reads_need_a_model_receiver() {
        assert_eq!(
            php("App\\Models\\Order::create", "model_use"),
            Some((Effect::DbWrite, false))
        );
        assert_eq!(
            php("App\\Models\\Order::save", "model_use"),
            Some((Effect::DbWrite, false))
        );
        assert_eq!(
            php("App\\Models\\Order::where", "model_use"),
            Some((Effect::DbRead, false))
        );
        // a nem modell-osztály `create`-je nem adatbázis-írás
        assert_eq!(php("App\\Support\\Maker::create", "external_call"), None);
        // `Models` névtér kategória nélkül is modell
        assert_eq!(
            php("App\\Models\\Order::delete", "external_call"),
            Some((Effect::DbWrite, false))
        );
    }

    #[test]
    fn facades_and_functions_are_classified() {
        let cases = [
            ("Illuminate\\Support\\Facades\\DB::table", Effect::DbRead),
            ("DB::insert", Effect::DbWrite),
            ("Illuminate\\Support\\Facades\\Mail::to", Effect::Mail),
            ("Notification::send", Effect::Mail),
            ("Illuminate\\Support\\Facades\\Http::post", Effect::Http),
            ("GuzzleHttp\\Client::request", Effect::Http),
            (
                "Illuminate\\Http\\Client\\PendingRequest::post",
                Effect::Http,
            ),
            (
                "Illuminate\\Http\\Client\\PendingRequest::get",
                Effect::Http,
            ),
            (
                "Illuminate\\Support\\Facades\\Cache::remember",
                Effect::Cache,
            ),
            ("Storage::put", Effect::Files),
            ("File::delete", Effect::Files),
            ("Log::info", Effect::Log),
            ("Bus::dispatch", Effect::Queue),
            ("Event::dispatch", Effect::Event),
            ("event", Effect::Event),
            ("dispatch", Effect::Queue),
            ("cache", Effect::Cache),
            ("logger", Effect::Log),
            ("file_put_contents", Effect::Files),
            ("curl_exec", Effect::Http),
            ("App\\Models\\User::notify", Effect::Mail),
        ];
        for (text, effect) in cases {
            assert_eq!(php(text, "external_call"), Some((effect, false)), "{text}");
        }
        // egy önálló, ismeretlen függvény nem hatás
        assert_eq!(php("array_map", "native_php"), None);
        assert_eq!(php("File::exists", "external_call"), None);
    }

    #[test]
    fn dispatch_follows_the_namespace_of_the_class() {
        assert_eq!(
            php("App\\Events\\BookLoaned::dispatch", "external_call"),
            Some((Effect::Event, false))
        );
        assert_eq!(
            php("App\\Jobs\\BuildDigest::dispatch", "external_call"),
            Some((Effect::Queue, false))
        );
        assert_eq!(php("App\\Support\\Thing::dispatch", "external_call"), None);
    }

    #[test]
    fn instantiated_classes_count_by_namespace_only_weakly() {
        let verdict =
            classify("App\\Mail\\OrderConfirmation", "instantiation", Family::Php).unwrap();
        assert_eq!(verdict.effect, Effect::Mail);
        assert!(verdict.class_only && !verdict.guess);
        let event = classify("App\\Events\\OrderPlaced", "instantiation", Family::Php).unwrap();
        assert_eq!(event.effect, Effect::Event);
        assert_eq!(php("App\\Services\\Thing", "instantiation"), None);
    }

    #[test]
    fn unknown_receiver_write_verbs_are_guesses() {
        assert_eq!(
            php("?::save", "external_call"),
            Some((Effect::DbWrite, true))
        );
        assert_eq!(
            php("?::delete", "external_call"),
            Some((Effect::DbWrite, true))
        );
        assert_eq!(
            php("?::dispatch", "external_call"),
            Some((Effect::Queue, true))
        );
        assert_eq!(
            php("?::notify", "external_call"),
            Some((Effect::Mail, true))
        );
        assert_eq!(php("?::get", "external_call"), None);
        // a nem PHP-nyelvekben az ismeretlen fogadó nem ad hatást
        assert_eq!(classify("?::save", "external_call", Family::Other), None);
    }

    #[test]
    fn js_rules_cover_http_emit_storage_and_navigation() {
        let js = |text: &str, category: &str| {
            classify(text, category, Family::Js).map(|verdict| verdict.effect)
        };
        assert_eq!(js("fetch", "native_js"), Some(Effect::Http));
        assert_eq!(js("axios.post", "external_call"), Some(Effect::Http));
        assert_eq!(js("api.get", "http_call"), Some(Effect::Http));
        assert_eq!(js("$emit", "vue_emit"), Some(Effect::Emit));
        assert_eq!(
            js("localStorage.setItem", "native_js"),
            Some(Effect::Storage)
        );
        assert_eq!(js("router.push", "external_call"), Some(Effect::Navigate));
        assert_eq!(js("items.map", "native_js"), None);
    }

    #[test]
    fn http_response_methods_are_not_effects_and_the_db_chain_helpers_work() {
        assert_eq!(
            php(
                "Illuminate\\Support\\Facades\\Http::failed",
                "external_call"
            ),
            None
        );
        assert_eq!(php("Http::json", "external_call"), None);
        // a kérés-építő beállító metódusai és a válasz metódusai nem hatás
        assert_eq!(
            php(
                "Illuminate\\Http\\Client\\PendingRequest::timeout",
                "external_call"
            ),
            None
        );
        assert_eq!(
            php(
                "Illuminate\\Http\\Client\\PendingRequest::json",
                "external_call"
            ),
            None
        );
        assert_eq!(
            php("Http::post", "external_call"),
            Some((Effect::Http, false))
        );
        assert_eq!(
            php("Http::pool", "external_call"),
            Some((Effect::Http, false))
        );
        assert!(is_db_table("Illuminate\\Support\\Facades\\DB::table"));
        assert!(!is_db_table("DB::select"));
        assert_eq!(
            db_chain_write("?::insertGetId").as_deref(),
            Some("insertgetid")
        );
        assert_eq!(db_chain_write("?::get"), None);
        assert_eq!(db_chain_write("DB::insert"), None);
    }

    #[test]
    fn families_follow_the_extension_and_labels_drop_namespaces() {
        assert_eq!(family_of("app/X.php"), Family::Php);
        assert_eq!(family_of("a/b.vue"), Family::Js);
        assert_eq!(family_of("src/x.rs"), Family::Rust);
        assert_eq!(family_of("tools/x.PY"), Family::Python);
        assert_eq!(family_of("cmd/main.go"), Family::Go);
        assert_eq!(family_of("App/View.swift"), Family::Other);
        // a szabály nélküli nyelv kiterjesztése a „nincs szabály” sorhoz (Windows-úttal is)
        assert_eq!(
            unruled_extension("C:\\p\\App\\View.SWIFT").as_deref(),
            Some(".swift")
        );
        assert_eq!(unruled_extension("src/x.rs"), None);
        assert_eq!(unruled_extension("Makefile"), None);
        assert_eq!(unruled_extension("dir.v2/.hidden"), None);
        assert_eq!(
            display("Illuminate\\Support\\Facades\\Mail::to"),
            "Mail::to"
        );
        assert_eq!(display("App\\Mail\\OrderConfirmation"), "OrderConfirmation");
        assert_eq!(display("event"), "event()");
        assert_eq!(display("?::save"), "?::save");
        assert_eq!(display("axios.post"), "axios.post");
    }

    #[test]
    fn python_rules_cover_files_http_db_exec_and_log() {
        let py = |text: &str| {
            classify(text, "external_call", Family::Python).map(|v| (v.effect, v.guess))
        };
        // a modul nevével hívott cél biztos
        for (text, effect) in [
            ("open", Effect::Files),
            ("os.remove", Effect::Files),
            ("shutil.rmtree", Effect::Files),
            ("requests.post", Effect::Http),
            ("httpx.get", Effect::Http),
            ("urllib.request.urlopen", Effect::Http),
            ("subprocess.run", Effect::Exec),
            ("subprocess.Popen", Effect::Exec),
            ("os.system", Effect::Exec),
            ("logging.info", Effect::Log),
            ("Order.objects.create", Effect::DbWrite),
            ("Order.objects.filter", Effect::DbRead),
        ] {
            assert_eq!(py(text), Some((effect, false)), "{text}");
        }
        // csak a változó neve jelez: bizonytalan
        for (text, effect) in [
            ("session.commit", Effect::DbWrite),
            ("self.session.add", Effect::DbWrite),
            ("cursor.execute", Effect::DbWrite),
            ("session.query", Effect::DbRead),
            ("logger.warning", Effect::Log),
            ("self.logger.info", Effect::Log),
            ("p.write_bytes", Effect::Files),
            (".write_text", Effect::Files),
            ("order.save", Effect::DbWrite),
        ] {
            assert_eq!(py(text), Some((effect, true)), "{text}");
        }
        // nem hatás: kiírás, a kliens építése, tetszőleges objektum metódusa, a saját `save`
        for text in [
            "print",
            "httpx.Client",
            "builder.finish",
            "exporter.write",
            "json.dump",
            "self.save",
            "os.getenv",
            "Order.objects.none",
        ] {
            assert_eq!(py(text), None, "{text}");
        }
    }

    #[test]
    fn rust_rules_cover_files_http_db_exec_and_log() {
        let rs =
            |text: &str| classify(text, "native_rust", Family::Rust).map(|v| (v.effect, v.guess));
        for (text, effect) in [
            ("std::fs::write", Effect::Files),
            ("std::fs::read_to_string", Effect::Files),
            ("fs::rename", Effect::Files),
            ("tokio::fs::remove_file", Effect::Files),
            ("std::fs::File::create", Effect::Files),
            ("std::fs::OpenOptions::new", Effect::Files),
            ("std::process::Command::new", Effect::Exec),
            ("tokio::process::Command::new", Effect::Exec),
            ("reqwest::get", Effect::Http),
            ("reqwest::Client::post", Effect::Http),
            ("reqwest::blocking::get", Effect::Http),
            ("diesel::insert_into", Effect::DbWrite),
            ("log::info!", Effect::Log),
            ("tracing::warn!", Effect::Log),
            ("error!", Effect::Log),
        ] {
            assert_eq!(rs(text), Some((effect, false)), "{text}");
        }
        // fel nem oldott import, vagy az SQL szövegétől függő hatás: bizonytalan
        for (text, effect) in [
            ("File::create", Effect::Files),
            ("Command::new", Effect::Exec),
            ("sqlx::query", Effect::DbWrite),
            ("sqlx::query_as", Effect::DbWrite),
            ("sqlx::query!", Effect::DbWrite),
        ] {
            assert_eq!(rs(text), Some((effect, true)), "{text}");
        }
        for text in [
            "clap::Command::new",
            "reqwest::Client::new",
            "?::status",
            "?::execute",
            "write_all",
            "println!",
            "format!",
            "store::save",
            "std::fs::metadata",
        ] {
            assert_eq!(rs(text), None, "{text}");
        }
        // a címke az út utolsó két tagja
        assert_eq!(label_of("std::fs::write", Family::Rust), "fs::write");
        assert_eq!(
            label_of("std::process::Command::new", Family::Rust),
            "Command::new"
        );
        assert_eq!(label_of("log::info!", Family::Rust), "log::info!");
        assert_eq!(label_of("os.WriteFile", Family::Go), "os.WriteFile");
        assert_eq!(label_of("open", Family::Python), "open()");
    }

    #[test]
    fn go_rules_cover_files_http_db_exec_and_log() {
        let go = |text: &str| classify(text, "native_go", Family::Go).map(|v| (v.effect, v.guess));
        for (text, effect) in [
            ("os.WriteFile", Effect::Files),
            ("os.Create", Effect::Files),
            ("os.MkdirAll", Effect::Files),
            ("ioutil.WriteFile", Effect::Files),
            ("http.Get", Effect::Http),
            ("http.NewRequest", Effect::Http),
            ("exec.Command", Effect::Exec),
            ("log.Printf", Effect::Log),
            ("slog.Info", Effect::Log),
        ] {
            assert_eq!(go(text), Some((effect, false)), "{text}");
        }
        for (text, effect) in [
            ("s.db.Exec", Effect::DbWrite),
            ("tx.Exec", Effect::DbWrite),
            ("db.Query", Effect::DbRead),
            ("db.QueryRow", Effect::DbRead),
            ("client.Do", Effect::Http),
            ("http.DefaultClient.Do", Effect::Http),
            ("io.WriteString", Effect::Files),
            ("logger.Infof", Effect::Log),
        ] {
            assert_eq!(go(text), Some((effect, true)), "{text}");
        }
        // nem hatás: kiszolgáló-regisztráció, környezet, kiírás, a kérés URL-jének `Query()`-je
        for text in [
            "http.HandleFunc",
            "os.Getenv",
            "fmt.Println",
            "r.URL.Query",
            "cmd.Run",
            "sql.Open",
            "main",
        ] {
            assert_eq!(go(text), None, "{text}");
        }
    }

    #[test]
    fn unresolved_object_methods_are_not_followed_only_in_python_and_go() {
        assert!(unfollowed_method(
            "builder.finish",
            "external_call",
            Family::Python
        ));
        assert!(unfollowed_method("cmd.Run", "external_call", Family::Go));
        // beépített / szabványkönyvtári hívás, pont nélküli név, más nyelv: nem
        assert!(!unfollowed_method(
            "exporter.write",
            "native_python",
            Family::Python
        ));
        assert!(!unfollowed_method(
            "helper",
            "external_call",
            Family::Python
        ));
        assert!(!unfollowed_method("api.get", "external_call", Family::Js));
        assert!(!unfollowed_method("?::arg", "external_call", Family::Rust));
    }

    #[test]
    fn vendor_classes_relation_terminals_and_client_verbs() {
        assert_eq!(
            vendor_class("Acme\\Sdk\\Client::table", Family::Php),
            Some("Acme\\Sdk\\Client")
        );
        assert_eq!(
            vendor_class("\\Acme\\Sdk\\Client::table", Family::Php),
            Some("Acme\\Sdk\\Client")
        );
        // a keretrendszer magja, a névtér nélküli osztály, az ismeretlen fogadó, a `new X` és a függvény nem az
        for text in [
            "Illuminate\\Http\\Request::input",
            "DateTime::format",
            "?::query",
            "Acme\\Sdk\\Client",
            "strlen",
        ] {
            assert_eq!(vendor_class(text, Family::Php), None, "{text}");
        }
        assert_eq!(vendor_class("Acme\\Sdk\\Client::table", Family::Js), None);
        assert!(relation_terminal("?::count"));
        assert!(relation_terminal(
            "Illuminate\\Database\\Eloquent\\Relations\\HasMany::doesntExist"
        ));
        assert!(!relation_terminal("?::where"));
        // kliens-nevű vendor-osztály kérés-igéje: http, találgatásként
        assert_eq!(
            php("Acme\\Sdk\\BillingApi::post", "external_call"),
            Some((Effect::Http, true))
        );
        assert_eq!(
            php("Acme\\Sdk\\HttpGateway::send", "external_call"),
            Some((Effect::Http, true))
        );
        // nem kérés-ige, vagy nem kliens-nevű osztály: nincs besorolás
        assert_eq!(
            php("Acme\\Sdk\\BillingApi::describe", "external_call"),
            None
        );
        assert_eq!(php("Acme\\Sdk\\Ledger::post", "external_call"), None);
        // a Guzzle-kliens szabálya biztos marad
        assert_eq!(
            php("GuzzleHttp\\Client::get", "external_call"),
            Some((Effect::Http, false))
        );
    }

    #[test]
    fn the_orm_base_methods_are_db_effects() {
        // `parent::save(..)` egy modell felülírásában: a keretrendszer ősére oldódik fel
        assert_eq!(
            php(
                "Illuminate\\Database\\Eloquent\\Model::save",
                "framework_use"
            ),
            Some((Effect::DbWrite, false))
        );
        assert_eq!(
            php(
                "\\Illuminate\\Database\\Eloquent\\Model::forceDelete",
                "framework_use"
            ),
            Some((Effect::DbWrite, false))
        );
        assert_eq!(
            php(
                "Illuminate\\Foundation\\Auth\\User::delete",
                "framework_use"
            ),
            Some((Effect::DbWrite, false))
        );
        assert_eq!(
            php(
                "Illuminate\\Database\\Eloquent\\Model::refresh",
                "framework_use"
            ),
            Some((Effect::DbRead, false))
        );
        // az ős más metódusa és más keretrendszer-osztály nem hatás
        assert_eq!(
            php(
                "Illuminate\\Database\\Eloquent\\Model::toArray",
                "framework_use"
            ),
            None
        );
        assert_eq!(
            php("Illuminate\\Support\\Collection::push", "framework_use"),
            None
        );
        assert!(orm_base_write(
            "Illuminate\\Database\\Eloquent\\Model::save",
            "save"
        ));
        assert!(!orm_base_write(
            "Illuminate\\Database\\Eloquent\\Model::save",
            "delete"
        ));
        assert!(!orm_base_write("?::save", "save"));
        assert!(orm_write_name("forceDelete"));
        assert!(!orm_write_name("find"));
    }
}
