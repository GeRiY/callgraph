//! A mellékhatás-szabályok: egy hívás-cél (a `Leaf` szövege, a hívás kategóriája, a hívó nyelve) → a hatás fajtája.
//! A szabályok adat-táblák (osztály-név × metódus-név), hogy könnyű legyen bővíteni; a nevek a Laravel-homlokzatok
//! (`DB`, `Mail`, `Cache` …), a Guzzle-kliens, a PHP natív függvényei és a JS `fetch` / `axios` / böngésző-API-k.
//! A `?::név` (ismeretlen fogadó) csak a jellegzetes írás-igéknél ad (bizonytalan) hatást.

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
    Log,
    Emit,
    Navigate,
    Storage,
}

impl Effect {
    /// Minden fajta, a kimenet sorrendjében.
    pub(crate) const ALL: [Effect; 12] = [
        Effect::DbWrite,
        Effect::DbRead,
        Effect::Event,
        Effect::Queue,
        Effect::Mail,
        Effect::Http,
        Effect::Cache,
        Effect::Files,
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
    Other,
}

/// A fájl nyelvcsaládja a kiterjesztéséből.
pub(crate) fn family_of(path: &str) -> Family {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext.to_ascii_lowercase().as_str() {
        "php" => Family::Php,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "vue" | "svelte" => Family::Js,
        _ => Family::Other,
    }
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
fn short(class_path: &str) -> &str {
    class_path.rsplit('\\').next().unwrap_or(class_path)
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
        Family::Other => None,
    }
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
    matches_rule(METHOD_RULES, Some(class), &method).and_then(Verdict::sure)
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
        assert_eq!(family_of("src/x.rs"), Family::Other);
        assert_eq!(
            display("Illuminate\\Support\\Facades\\Mail::to"),
            "Mail::to"
        );
        assert_eq!(display("App\\Mail\\OrderConfirmation"), "OrderConfirmation");
        assert_eq!(display("event"), "event()");
        assert_eq!(display("?::save"), "?::save");
        assert_eq!(display("axios.post"), "axios.post");
    }
}
