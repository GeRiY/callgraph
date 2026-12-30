//! Hívás-él (függvény, metódus, statikus, `new`, konstans-elérés…).

use serde::{Deserialize, Serialize};

/// A statikusan fel nem oldható (futásidőben eldőlő) hívások kategóriája: nem hívó-él, csak jelölés.
pub const DYNAMIC_CALL: &str = "dynamic_call";

/// Az összes ismert hívás-kategória (a nyelvi frontendek kategorizálóinak közös listája): a `--category` ellenőrzése
/// és az „ismeretlen kategória” hibaüzenet ebből jön. Ábécében, a `dynamic_call` a végén (`category_rank`).
/// Új kategória a frontendben: ide is fel kell venni — a `known_categories_cover_every_frontend` teszt őrzi.
pub const KNOWN_CATEGORIES: [&str; 49] = [
    "anchor",
    "android_api",
    "component_use",
    "composable_use",
    "compose_api",
    "compose_modifier",
    "compose_view",
    "coroutines_api",
    "extend",
    "external_call",
    "external_url",
    "framework_use",
    "function",
    "global_helper",
    "helper_use",
    "http_call",
    "i18n_helper",
    "image",
    "include",
    "inertia",
    "instantiation",
    "internal_file",
    "internal_helper",
    "interpolation",
    "macro_use",
    "model_use",
    "module_use",
    "native_go",
    "native_js",
    "native_kotlin",
    "native_php",
    "native_python",
    "native_rust",
    "native_swift",
    "orm_relation",
    "package_use",
    "route_helper",
    "static_call",
    "swiftdata_api",
    "swiftui_api",
    "swiftui_modifier",
    "swiftui_view",
    "var",
    "view_use",
    "vue_api",
    "vue_emit",
    "vue_macro",
    "vue_props",
    DYNAMIC_CALL,
];

/// Az olyan kategória nyelvcsaládja, amelyik nem kód-nyelv (stíluslap / dokumentum): a `--category` súgó ezt írja ki.
pub fn category_language(category: &str) -> Option<&'static str> {
    match category {
        "var" => Some("css"),
        "include" | "extend" | "interpolation" => Some("scss"),
        "anchor" | "external_url" | "internal_file" | "image" => Some("md/html"),
        _ => None,
    }
}

/// A `Call.kind` (`type`) a dinamikus hívásoknál.
pub const DYNAMIC_KIND: &str = "dynamic";

/// A kategória helye a kimeneti listákban: a `dynamic_call` mindig a lista végére kerül (a többi marad ábécében).
pub fn category_rank(category: &str) -> u8 {
    u8::from(category == DYNAMIC_CALL)
}

/// A hívás szintaktikai alakja (a `Call.kind`-ból): a név szerinti (feloldatlan fogadójú) illesztés ezzel szűr —
/// a tag-hívás (`x.m()`) nem szabad függvényt hív, a puszta hívás (`m()`) nem példány-metódust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallForm {
    /// Tag-hívás egy értéken: `x.m()`, `$x->m()`, `$x?->m()`.
    Dot,
    /// Függvényhívás: `m()`, `module::m()`.
    Func,
    /// Típuson át: `Type::m()` — UFCS-ként (`Type::m(x)`) példány-metódust is hívhat.
    Static,
    /// Más fajta (makró, `new`, konstans, bekötés…) vagy ismeretlen: nincs szűrés.
    Unknown,
}

impl CallForm {
    /// A hívás-fajta (`Call.kind`) alakja.
    pub fn of_kind(kind: &str) -> Self {
        match kind {
            "method_call" | "nullsafe_method_call" => Self::Dot,
            "func_call" => Self::Func,
            "static_call" => Self::Static,
            _ => Self::Unknown,
        }
    }
}

/// Egy hívás a `caller` metódusban (`__top__` = osztály-szint).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub container: Option<String>,
    pub caller: Option<String>,
    pub line: u32,
    #[serde(rename = "endLine", default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    #[serde(rename = "type")]
    pub kind: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// Hivatkozás, nem hívás: JS template puszta függvénynév-eseménykezelő; Swift és Rust metódus-/függvény-
    /// hivatkozás (`Composer(onSend: vm.send)`, `.map(Self::parse)`). A Kotlin `::f` hivatkozás `kind == "reference"`.
    /// A kimenet mindkettőt `(ref)`-fel jelöli — az olvasáshoz az `is_reference()` az egyetlen kapu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler: Option<bool>,
    /// JS / TS / Vue: a nem helyi import forrás-specifikátora (`axios`, `@vueuse/core`, `lodash/debounce`), amelyből
    /// a hívott név jön — a csomag-feloldás (`crate::packages`) nyers minősítője. A relatív és az alias-os
    /// (jsconfig / tsconfig `paths`) import, és a többi nyelv: `None`. A `--format json` JS-hívásaiba nem kerül
    /// (ott a feloldott `package` áll).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// A hívás egy ciklus törzsében áll (`foreach` / `for` / `while` / `do`, vagy kollekció-callback: `each`,
    /// `map`…): iterációnként fut. A ciklus fejléce (a `foreach` forrás-kifejezése) nem az. Ma csak a PHP-frontend
    /// tölti; a JSON-ba csak igaz értékkel kerül (`inLoop`).
    #[serde(rename = "inLoop", default, skip_serializing_if = "std::ops::Not::not")]
    pub in_loop: bool,
}

/// A `Call::on` jelölése a nem változó fogadónak (`foo()->m()`).
pub const EXPR_RECEIVER: &str = "<expr>";

/// A láncolt hívás fogadójának késleltetett típusa: `<expr>ret:Ns\\X::make>id>ga` — a lánc kezdete (a feloldott
/// `Osztály::metódus`) és a rákövetkező metódusnevek (`>`-vel elválasztva); az index oldja fel a visszatérési típusokból.
const CHAIN_MARK: &str = "<expr>ret:";

/// A bejelentkezett felhasználó (`Auth::user()`, `auth()->user()`, `$request->user()`, `request()->user()`) mint
/// lánc-kezdet: `@auth::user>.account>contacts`. A felhasználó-modellt (`App\Models\User` / `App\User`) az
/// index oldja fel, ahol minden osztály ismert. A jelölőben nem állhat `<` / `>` (a `>` a láncszem-elválasztó, a `<`
/// előtti részt a típus-normalizálás levágja), sem `\` (névtér-elválasztó).
pub const AUTH_USER_ROOT: &str = "@auth::user";

impl Call {
    /// A fogadó nem változó, hanem kifejezés (`foo()->m()`), a késleltetett lánc-típussal együtt is.
    pub fn on_expr(&self) -> bool {
        self.on
            .as_deref()
            .is_some_and(|on| on.starts_with(EXPR_RECEIVER))
    }

    /// A késleltetett lánc-típus (`Ns\\X::make>id>ga`), ha a frontend rögzítette.
    pub fn chain_ref(&self) -> Option<&str> {
        self.on.as_deref()?.strip_prefix(CHAIN_MARK)
    }

    /// A visszatérési típusok feloldójának lánca: a fogadóé (`on`), ennek híján a `from`-ban tárolt (PHP:
    /// függvényből vagy metódus-eredményt tartó változóból induló lánc; a `from` PHP-ban másra nem használt).
    pub fn deferred_chain(&self) -> Option<&str> {
        self.chain_ref()
            .or_else(|| self.from.as_deref()?.strip_prefix(CHAIN_MARK))
    }

    /// A `from` mint a nem helyi import forrása (JS / TS / Vue); a PHP késleltetett lánca nem az.
    pub fn package_source(&self) -> Option<&str> {
        self.from
            .as_deref()
            .filter(|from| !from.starts_with(CHAIN_MARK))
    }
    /// Az `on` értéke egy késleltetett lánc-típussal.
    pub fn chain_on(chain: &str) -> String {
        format!("{CHAIN_MARK}{chain}")
    }

    /// Új hívás: csak a fajta, a cél és a kategória kötelező, a többi mező üres (az alapértékek egy helyen vannak —
    /// új mező felvételekor a hívóhelyek nem módosulnak). A többit a láncolható építők töltik.
    pub fn new(
        kind: impl Into<String>,
        target: impl Into<String>,
        category: impl Into<String>,
    ) -> Self {
        Self {
            container: None,
            caller: None,
            line: 0,
            end_line: None,
            kind: kind.into(),
            target: target.into(),
            resolved: None,
            on: None,
            category: category.into(),
            args: None,
            handler: None,
            from: None,
            in_loop: false,
        }
    }

    /// Ciklus törzsében álló hívás (`in_loop`).
    pub fn looped(mut self) -> Self {
        self.in_loop = true;
        self
    }

    /// A hívás sora.
    pub fn at(mut self, line: u32) -> Self {
        self.line = line;
        self
    }

    /// A hívó konténere és metódusa.
    pub fn within(mut self, container: Option<String>, caller: Option<String>) -> Self {
        self.container = container;
        self.caller = caller;
        self
    }

    /// A feloldott cél.
    pub fn resolved(mut self, resolved: Option<String>) -> Self {
        self.resolved = resolved;
        self
    }

    /// A hívás tárolt argumentumai.
    pub fn with_args(mut self, args: Option<Vec<String>>) -> Self {
        self.args = args;
        self
    }

    /// A hívott objektum / típus.
    pub fn on(mut self, on: Option<String>) -> Self {
        self.on = on;
        self
    }

    /// A nem helyi import forrás-specifikátora.
    pub fn imported_from(mut self, from: Option<String>) -> Self {
        self.from = from;
        self
    }

    /// Hivatkozás (nem hívás): `handler == Some(true)`.
    pub fn reference(mut self) -> Self {
        self.handler = Some(true);
        self
    }

    /// A hívás szintaktikai alakja (`x.m()` / `m()` / `Type::m()`), a `kind`-ból.
    pub fn form(&self) -> CallForm {
        CallForm::of_kind(&self.kind)
    }

    /// Hivatkozás-e a hívás (nem hívás): `handler == Some(true)` (JS template, Swift, Rust) vagy `kind == "reference"` (Kotlin).
    pub fn is_reference(&self) -> bool {
        self.handler == Some(true) || self.kind == "reference"
    }

    /// Dinamikus hívás-jelölés (`dynamic_call`): a cél a hívott kifejezés szövege, nincs feloldás.
    pub fn is_dynamic(&self) -> bool {
        self.category == DYNAMIC_CALL
    }

    /// A hívott kifejezés szövege a jelöléshez: egy sorra vágva, ~60 karakterre rövidítve.
    pub fn dynamic_target(expr: &str) -> String {
        let one_line = expr.split_whitespace().collect::<Vec<_>>().join(" ");
        if one_line.chars().count() <= 60 {
            return one_line;
        }
        let cut: String = one_line.chars().take(59).collect();
        format!("{cut}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(category: &str, target: &str) -> Call {
        Call {
            container: None,
            caller: None,
            line: 1,
            end_line: None,
            kind: "x".into(),
            target: target.into(),
            resolved: None,
            on: None,
            category: category.into(),
            args: None,
            handler: None,
            from: None,
            in_loop: false,
        }
    }

    #[test]
    fn in_loop_is_only_serialized_when_true() {
        let plain = call("external_call", "x");
        let json = serde_json::to_string(&plain).unwrap();
        assert!(!json.contains("inLoop"), "{json}");
        // a régi (mező nélküli) alak is beolvasható
        let back: Call = serde_json::from_str(&json).unwrap();
        assert!(!back.in_loop);
        let looped = plain.looped();
        let json = serde_json::to_string(&looped).unwrap();
        assert!(json.contains("\"inLoop\":true"), "{json}");
        assert_eq!(serde_json::from_str::<Call>(&json).unwrap(), looped);
    }

    #[test]
    fn dynamic_target_is_one_line_and_at_most_60_chars() {
        assert_eq!(Call::dynamic_target("$this->$m"), "$this->$m");
        assert_eq!(
            Call::dynamic_target("$obj\n    ->{$expr}"),
            "$obj ->{$expr}"
        );
        let exactly = "a".repeat(60);
        assert_eq!(Call::dynamic_target(&exactly), exactly);
        let long = "b".repeat(61);
        let cut = Call::dynamic_target(&long);
        assert_eq!(cut.chars().count(), 60);
        assert!(cut.ends_with('…'));
        // a többbájtos karakter nem vágódik félbe
        let accents = "é".repeat(80);
        assert_eq!(Call::dynamic_target(&accents).chars().count(), 60);
    }

    #[test]
    fn call_form_follows_the_kind() {
        let of = |kind: &str| Call::new(kind, "m", "external_call").form();
        assert_eq!(of("method_call"), CallForm::Dot);
        assert_eq!(of("nullsafe_method_call"), CallForm::Dot);
        assert_eq!(of("func_call"), CallForm::Func);
        assert_eq!(of("static_call"), CallForm::Static);
        assert_eq!(of("macro"), CallForm::Unknown);
        assert_eq!(of("wire"), CallForm::Unknown);
    }

    #[test]
    fn dynamic_category_sorts_last_and_is_detected() {
        assert!(call(DYNAMIC_CALL, "x").is_dynamic());
        assert!(!call("external_call", "x").is_dynamic());
        let mut cats = vec!["internal_helper", DYNAMIC_CALL, "external_call", "zzz_last"];
        cats.sort_by_key(|c| category_rank(c));
        assert_eq!(
            cats,
            vec!["internal_helper", "external_call", "zzz_last", DYNAMIC_CALL]
        );
    }

    /// A kategória-szerű alakú, de nem kategória literálok (hívás-fajták, PHP-függvénynevek, makró-fajta).
    const NOT_CATEGORIES: [&str; 7] = [
        "func_call",
        "method_call",
        "nullsafe_method_call",
        "forward_static_call",
        "spl_autoload_call",
        "proc_macro",
        "macro_call",
    ];

    /// Egy mappa minden `.rs` fájlja (rekurzívan; a teszt-fájlok és -mappák kimaradnak).
    fn rust_sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" {
                    rust_sources(&path, out);
                }
            } else if name.ends_with(".rs") && !name.starts_with("tests") {
                out.push(path);
            }
        }
    }

    /// A fájl éles kódja: az első `#[cfg(test)]` előtti rész.
    fn production_code(path: &std::path::Path) -> String {
        let text = std::fs::read_to_string(path).unwrap();
        text.split("#[cfg(test)]").next().unwrap_or("").to_owned()
    }

    /// A frontend-források (fájl, szöveg); `production`: csak az éles kód, különben a teljes fájl.
    fn frontend_sources(production: bool) -> Vec<(std::path::PathBuf, String)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lang");
        let mut files = Vec::new();
        rust_sources(&dir, &mut files);
        assert!(files.len() > 50, "the frontend sources were not found");
        files
            .into_iter()
            .map(|file| {
                let code = if production {
                    production_code(&file)
                } else {
                    std::fs::read_to_string(&file).unwrap()
                };
                (file, code)
            })
            .collect()
    }

    #[test]
    fn known_categories_are_sorted_with_dynamic_call_last() {
        let (last, rest) = KNOWN_CATEGORIES.split_last().unwrap();
        assert_eq!(*last, DYNAMIC_CALL);
        assert!(rest.windows(2).all(|pair| pair[0] < pair[1]), "{rest:?}");
        // a rendezés megegyezik a kimeneti listák sorrendjével
        let mut ranked = KNOWN_CATEGORIES.to_vec();
        ranked.sort_by_key(|category| category_rank(category));
        assert_eq!(ranked, KNOWN_CATEGORIES.to_vec());
    }

    /// Minden frontend éles kódjában kategóriaként kiosztott literál szerepel a közös listában (új kategóriát a
    /// frontendben felvenni, a `KNOWN_CATEGORIES`-ba nem: ez a teszt bukik).
    #[test]
    fn known_categories_cover_every_frontend() {
        let assigned = regex::Regex::new(r#"category(?:: |\s*=\s*)"([a-z_0-9]+)""#).unwrap();
        let verdict = regex::Regex::new(r#"Verdict::new\(\s*"([a-z_]+)""#).unwrap();
        let shaped = regex::Regex::new(
            r#""([a-z]+(?:_[a-z]+)*_(?:use|helper|go|js|php|python|rust|swift|api|modifier|view|emit|macro|props|relation|call))""#,
        )
        .unwrap();
        let mut missing = std::collections::BTreeSet::new();
        for (file, code) in frontend_sources(true) {
            for pattern in [&assigned, &verdict, &shaped] {
                for found in pattern.captures_iter(&code) {
                    let name = &found[1];
                    if !NOT_CATEGORIES.contains(&name) && !KNOWN_CATEGORIES.contains(&name) {
                        missing.insert(format!("{name} ({})", file.display()));
                    }
                }
            }
        }
        assert!(
            missing.is_empty(),
            "add these call categories to model::KNOWN_CATEGORIES: {missing:?}"
        );
    }

    /// A lista nem tartalmaz elavult nevet: mindegyik literálként szerepel valamelyik frontendben.
    #[test]
    fn known_categories_are_all_produced_by_a_frontend() {
        let sources = frontend_sources(false);
        for name in KNOWN_CATEGORIES
            .iter()
            .filter(|name| **name != DYNAMIC_CALL)
        {
            let quoted = format!("\"{name}\"");
            assert!(
                sources.iter().any(|(_, code)| code.contains(&quoted)),
                "{name} is not produced by any frontend: remove it from KNOWN_CATEGORIES"
            );
        }
    }
}
