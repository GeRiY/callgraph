//! Az MCP-eszközök bemenete (serde + JSON Schema). A mezők doc-kommentje a sémában leírásként jelenik meg
//! (minden kliensnél kontextus-token): rövid, pontos, angol, és nem ismétli az eszköz leírását. A típusok fölött
//! szándékosan sima `//` megjegyzés áll: a `///` a séma tetejére (és minden hivatkozó mezőbe) is bekerülne, a
//! `tools/list` hosszát növelve. A `project` mezőn (alias; minden eszközben ugyanaz) szándékosan nincs doc-komment:
//! a neve elmondja, a séma csak a típusát viszi.

use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;

// Az `outline` eszköz nézetei (a `show --format` egy része).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum OutlineFormat {
    #[default]
    Outline,
    Api,
    Flow,
    Summary,
    Layout,
    Hotspots,
    Arch,
    Unused,
    Clusters,
    Stats,
}

// A `search` eszköz keresési módja.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SearchKind {
    Strings,
    Constants,
    Uses,
}

// A framework-nézetek (a `show --format` framework-formátumai).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FrameworkView {
    Routes,
    Middleware,
    Validation,
    Jobs,
    Events,
    Providers,
    Magic,
    Di,
    Views,
    Inertia,
    Ziggy,
    Forms,
    Models,
    I18n,
    Classes,
    Props,
    Livewire,
    Filament,
}

// `outline`: egy fájl / mappa szerkezete vagy egy metódus hívás-gráfja.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct OutlineParams {
    /// File or directory (project-relative).
    pub path: String,
    #[serde(default)]
    pub project: Option<String>,
    /// api = public surface, flow = branches, arch = layers / cycles, unused = dead methods, layout = folders with file counts (see depth); default outline.
    #[serde(default)]
    pub format: Option<OutlineFormat>,
    /// Only this method: its classified callees (files only).
    #[serde(default)]
    pub method: Option<String>,
    /// Only files of this layer (see `project_profile`), e.g. `service`, `controller:js`.
    #[serde(default)]
    pub layer: Option<String>,
    /// No 400-line cap (can be 10k+ chars).
    #[serde(default)]
    pub full: bool,
    /// layout: folder levels to list (default 1).
    #[serde(default)]
    pub depth: Option<u8>,
}

// Egy név vagy névlista: az LLM-kliensek gyakran sima stringet küldenek tömb helyett (`"method": "parse"`).
// A séma `anyOf` string | string-tömb.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub(crate) enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl Default for OneOrMany {
    fn default() -> Self {
        Self::Many(Vec::new())
    }
}

impl OneOrMany {
    pub(crate) fn into_vec(self) -> Vec<String> {
        match self {
            Self::One(name) => vec![name],
            Self::Many(names) => names,
        }
    }
}

// `method_body`: egy vagy több metódus forrása sorszámozva.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct MethodBodyParams {
    /// File (project-relative).
    pub path: String,
    /// Method name or array of names; `__top__` = top-level code. Optional with `lines`.
    #[serde(default, alias = "methods")]
    pub method: OneOrMany,
    /// Line range `a-b` / `a` / `a-`; with `method`: only its lines in the range.
    // a kliensek számot (`120`), számpárt (`[120, 140]`) vagy `range` nevet is küldenek: mind elfogadva, a séma string
    #[serde(
        default,
        alias = "range",
        alias = "line_range",
        deserialize_with = "lines_value"
    )]
    #[schemars(with = "Option<String>")]
    pub lines: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// Include the docblock.
    #[serde(default)]
    pub doc: bool,
    /// Exact source (blank lines, docblock kept).
    #[serde(default)]
    pub raw: bool,
    /// No 400-line cap (can be 10k+ chars).
    #[serde(default)]
    pub full: bool,
}

// A `lines` értéke string-ként: `"120-140"` marad, a `120` szám `"120"`, a `[120, 140]` pár `"120-140"`.
fn lines_value<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    // egy sorszám: szám vagy string
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Part {
        Number(u64),
        Text(String),
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Lines {
        Number(u64),
        Text(String),
        Pair(Vec<Part>),
    }
    let text = |part: Part| match part {
        Part::Number(n) => n.to_string(),
        Part::Text(text) => text,
    };
    Ok(match Option::<Lines>::deserialize(deserializer)? {
        None => None,
        Some(Lines::Number(n)) => Some(n.to_string()),
        Some(Lines::Text(value)) => Some(value),
        Some(Lines::Pair(parts)) => Some(parts.into_iter().map(text).collect::<Vec<_>>().join("-")),
    })
}

// `find_callers`: hívók / hatáselemzés.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct FindCallersParams {
    /// Callee: `cancel` (whole name), a regex, `Order::cancel`, `Order.status` (PHP field); JS keys `useForm.js::submit`, `route::orders.show`. Not needed with `method`.
    #[serde(default, alias = "query")]
    pub pattern: String,
    /// Scope (file / directory); default: whole root. With `method`: the defining file.
    #[serde(default)]
    pub path: Option<String>,
    /// Instead of `pattern`: callers of this method (`name`, `Type::method`, `name@L<line>`) defined in `path`; a PHP property: its writers + callers. Only `depth`, `full` apply.
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// 1 = direct callers; 2–5 = callers of callers.
    #[serde(default)]
    pub depth: Option<u8>,
    /// Also follow name-only matches (`?`).
    #[serde(default)]
    pub guess: bool,
    /// Only files of this layer, e.g. `controller`.
    #[serde(default)]
    pub layer: Option<String>,
    /// Group callers by layer.
    #[serde(default)]
    pub by_layer: bool,
    /// Names + lines, no call-site code (also at depth 1).
    #[serde(default)]
    pub compact: bool,
    /// No 400-line cap (can be 10k+ chars).
    #[serde(default)]
    pub full: bool,
}

// `search`: string-literál vagy konstans keresése.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct SearchParams {
    /// uses = `x`, `Class.x`, `'key'`, PHP `Class`, `config.key`: def / write / read / call / key.
    pub kind: SearchKind,
    /// Substring; strings: regex if it has `| ^ $ ( ) [ ] \ * + ? {`.
    #[serde(alias = "query")]
    pub pattern: String,
    /// Scope; default: whole root.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// Only files of this layer.
    #[serde(default)]
    pub layer: Option<String>,
    /// Everything: no per-kind caps (uses), no match cap and test files included (strings), no 400-line cap (can be 10k+ chars).
    #[serde(default)]
    pub full: bool,
    /// strings: max matches per file and in total (default 40 / 120); near-duplicates collapse to `L2-L601 ×600 "x #"`.
    #[serde(default)]
    pub limit: Option<usize>,
}

// `framework_view`: framework-nézet egy mappára.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct FrameworkViewParams {
    /// Which view.
    pub view: FrameworkView,
    /// Directory or file, e.g. `routes`, `app`.
    pub path: String,
    #[serde(default)]
    pub project: Option<String>,
    /// No 400-line cap (can be 10k+ chars).
    #[serde(default)]
    pub full: bool,
}

// `trace`: egy route / controller-akció / oldal feladat-szelete.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct TraceParams {
    /// `route::name`, `GET:/uri`, `Ctrl::method`, `Pages/X.vue`, `livewire:name`.
    pub target: String,
    #[serde(default)]
    pub project: Option<String>,
    /// Side effects reachable from the target.
    #[serde(default)]
    pub effects: Option<bool>,
    /// With `effects`/`to`: call depth (default 5/6, max 8).
    #[serde(default)]
    #[schemars(range(min = 1, max = 8))]
    pub depth: Option<u8>,
    /// Call path to this target (same forms) or effect kind (`http`, `mail`, `db write`).
    #[serde(default)]
    pub to: Option<String>,
    /// Tokens of context to change the target (body, callers, callees, tests).
    #[serde(default)]
    pub budget: Option<u32>,
    /// With `effects`: every call site.
    #[serde(default)]
    pub full: bool,
}

// `field`: egy Laravel modell-mező érintési pontjai.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct FieldParams {
    /// `Class.field`.
    pub target: String,
    #[serde(default)]
    pub project: Option<String>,
}

// `impact`: a git diff módosult szimbólumai a hívóikkal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct ImpactParams {
    /// Revision range.
    #[serde(default)]
    pub diff: Option<String>,
    /// Only staged changes.
    #[serde(default)]
    pub staged: bool,
    /// Caller levels 1–3.
    #[serde(default)]
    pub depth: Option<u8>,
    #[serde(default)]
    pub project: Option<String>,
}

// `guide`: az alap-útmutató, vagy egy téma (referencia-fájl).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct GuideParams {
    /// Reference file name.
    #[serde(default)]
    pub topic: Option<String>,
}

// `notes` (pilot): a fájlokhoz / metódusokhoz írt jegyzetek keresése (csak olvas).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct NotesParams {
    /// Regex on note text or `path::method` (case-insensitive); default: all.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Only notes under this path.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

// `locate`: kiindulópont-kereső — a feladat nevei és fogalmai egy hívásban.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct LocateParams {
    /// Names / terms, array or one string. An element with spaces = a phrase matched against string literals; `route::events.show` = a route; `--orange-500` = a CSS property.
    pub terms: OneOrMany,
    #[serde(default)]
    pub project: Option<String>,
    /// Every match, not just the top 5.
    #[serde(default)]
    pub all: bool,
}

// `generate` (opt-in, `--generate` / `CALLGRAPH_GENERATE=1`): PHP-kód generálása rövid kifejezésből. (Típus-szintű
// `//` komment: a `///` a sémába kerülne, és növelné a `tools/list` tokenjeit.)
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct GenerateParams {
    /// The expression, e.g. `c:Pay > ctor(-Client $http) + +charge(Order $o):Receipt{ … }` (grammar: see the guide).
    pub expr: String,
    /// Return the generated code instead of writing it.
    #[serde(default)]
    pub dry: bool,
    /// New file to create (an existing file is never overwritten).
    #[serde(default)]
    pub write: Option<String>,
    /// `path` or `path::Class`: insert the generated members into that class.
    #[serde(default)]
    pub into: Option<String>,
    /// With `into`: insert after this method (default: at the end of the class).
    #[serde(default)]
    pub after: Option<String>,
    /// With `into`: insert before this method instead.
    #[serde(default)]
    pub before: Option<String>,
    /// With `into`: insert before this line (`L42`) instead.
    #[serde(default)]
    pub at: Option<String>,
    /// With `into`: an existing method of that name is replaced.
    #[serde(default)]
    pub upsert: bool,
    /// Return only the old / new difference of a `replace` (implies `dry`).
    #[serde(default)]
    pub diff: bool,
    /// `path::method` or `path:L42-L87`: replace that method / line range (a backup is made first).
    #[serde(default)]
    pub replace: Option<String>,
    /// With `replace`: refuse unless the replaced text still has this sha256 prefix.
    #[serde(default)]
    pub expect: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

impl GenerateParams {
    /// A CLI `gen` argumentumai (a kifejezés külön argumentum; a `--project` a hívónál jön).
    pub(crate) fn to_args(&self) -> Vec<String> {
        let mut args = vec!["gen".to_owned(), self.expr.clone()];
        for (on, flag) in [
            (self.dry, "--dry"),
            (self.diff, "--diff"),
            (self.upsert, "--upsert"),
        ] {
            if on {
                args.push(flag.to_owned());
            }
        }
        for (flag, value) in [
            ("--write", &self.write),
            ("--into", &self.into),
            ("--after", &self.after),
            ("--before", &self.before),
            ("--at", &self.at),
            ("--replace", &self.replace),
            ("--expect", &self.expect),
        ] {
            if let Some(value) = value {
                args.push(flag.to_owned());
                args.push(value.clone());
            }
        }
        args
    }
}

// `rename` (opt-in, mint a `generate`): biztonságos átnevezés (route / osztály / metódus) az egész projekten.
// (Típus-szintű `//` komment: a `///` a sémába kerülne.)
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct RenameParams {
    /// `route` (Laravel route name; `a.*` renames a prefix), `class` (PHP FQCN or unique short name), `method` (`Class::method`), `term` (a word in all spellings: `post` renames Post/posts/post_id/PostController, files, migration).
    pub kind: String,
    /// Current name.
    pub old: String,
    /// New name.
    pub new: String,
    /// Only report what would change.
    #[serde(default)]
    pub dry: bool,
    /// Class: also rewrite string literals holding the class name.
    #[serde(default)]
    pub strings: bool,
    /// Class: keep the Eloquent table name (`protected $table`).
    #[serde(default)]
    pub keep_table: bool,
    #[serde(default)]
    pub project: Option<String>,
}

impl RenameParams {
    /// A CLI `rename` argumentumai (a `--project` a hívónál jön).
    pub(crate) fn to_args(&self) -> Vec<String> {
        let mut args = vec![
            "rename".to_owned(),
            self.kind.clone(),
            self.old.clone(),
            self.new.clone(),
        ];
        for (on, flag) in [
            (self.dry, "--dry"),
            (self.strings, "--strings"),
            (self.keep_table, "--keep-table"),
        ] {
            if on {
                args.push(flag.to_owned());
            }
        }
        args
    }
}

// `undo` (opt-in, mint a `generate`): a legutóbbi generálás / átnevezés visszavonása. (Típus-szintű `//` komment.)
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct UndoParams {
    /// File to restore from its newest backup; default: the whole last change (all files of the last generate / rename).
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

impl UndoParams {
    /// A CLI `undo` argumentumai (a `--project` a hívónál jön).
    pub(crate) fn to_args(&self) -> Vec<String> {
        let mut args = vec!["undo".to_owned()];
        args.extend(self.file.clone());
        args
    }
}

// `modify` (opt-in, mint a `generate`): címzett sor-szerkesztés a `crate::modify` szerkesztő-nyelvén.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct ModifyParams {
    /// File to edit, optionally `path@rev` (rev from an earlier answer); omit when edits start with `@@ file <path>`.
    #[serde(default)]
    pub file: Option<String>,
    /// Lines `@@ <where> <op> [text]`; multi-line text follows until the next `@@`.
    pub edits: String,
    /// Only show the result, write nothing.
    #[serde(default)]
    pub dry: bool,
    /// Write even if the edit adds a syntax error.
    #[serde(default)]
    pub force: bool,
    /// PHP: add `use` lines for classes the new code uses (default true; only unambiguous names).
    #[serde(default)]
    pub imports: Option<bool>,
    #[serde(default)]
    pub project: Option<String>,
}

impl ModifyParams {
    /// A CLI `modify` argumentumai: a kapcsolók és a `--project` a `--` előtt, utána a szerkesztés sorai (így a
    /// `--`-val kezdődő tartalomsor sem kapcsoló). Üres szerkesztésre hiba (a CLI ilyenkor a stdin-ről olvasna,
    /// ami az MCP-szerverben a protokoll-csatorna).
    pub(crate) fn to_args(&self, root: &str) -> Result<Vec<String>, String> {
        if self.edits.trim().is_empty() {
            return Err(crate::t!(
                "edits is empty — give lines like `@@ 42 = new text`",
                "az edits üres — ilyen sorokat adj meg: `@@ 42 = új szöveg`"
            )
            .to_owned());
        }
        let mut args = vec!["modify".to_owned()];
        args.extend(self.file.clone());
        if self.dry {
            args.push("--dry".to_owned());
        }
        if self.force {
            args.push("--force".to_owned());
        }
        if self.imports == Some(false) {
            args.push("--no-imports".to_owned());
        }
        args.push("--project".to_owned());
        args.push(root.to_owned());
        args.push("--".to_owned());
        args.extend(
            self.edits
                .split('\n')
                .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned()),
        );
        Ok(args)
    }
}

// `next`: egy korábbi eredmény javasolt következő lépése az azonosítójával.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct NextParams {
    /// The result id from the `↪ rN …` line, e.g. `"r7"`.
    pub result_id: String,
    /// Which suggestion(s): `1`, `"1"`, `"1,3"` or `[1, 3]`.
    pub choice: Choice,
    #[serde(default)]
    pub project: Option<String>,
}

// Egy vagy több választás: szám, string (`"1,3"`) vagy tömb.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub(crate) enum Choice {
    Number(u64),
    Text(String),
    List(Vec<ChoiceItem>),
}

// A tömb egy eleme: szám vagy string.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub(crate) enum ChoiceItem {
    Number(u64),
    Text(String),
}

impl Default for Choice {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

impl Choice {
    /// A `next` alak: `1,3`.
    pub(crate) fn to_text(&self) -> String {
        match self {
            Self::Number(n) => n.to_string(),
            Self::Text(text) => text.clone(),
            Self::List(items) => items
                .iter()
                .map(|item| match item {
                    ChoiceItem::Number(n) => n.to_string(),
                    ChoiceItem::Text(text) => text.clone(),
                })
                .collect::<Vec<_>>()
                .join(","),
        }
    }
}

// `project_profile`: a projekt architektúrája, rétegei és mintái.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct ProfileParams {
    #[serde(default)]
    pub project: Option<String>,
    /// Per-folder details and layer call pairs.
    #[serde(default)]
    pub full: bool,
    /// Also every direct dependency with versions.
    #[serde(default)]
    pub packages: bool,
    /// Instead: probably unused, missing, dev-only dependencies.
    #[serde(default)]
    pub deps: bool,
}

// `package_usage`: egy függőség használata (a CLI `uses`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub(crate) struct PackageUsageParams {
    /// `guzzlehttp/guzzle`, `guzzle`, `@vueuse/core`.
    pub package: String,
    /// Every call line per file.
    #[serde(default)]
    pub calls: bool,
    #[serde(default)]
    pub project: Option<String>,
}

impl OutlineFormat {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Outline => "outline",
            Self::Api => "api",
            Self::Flow => "flow",
            Self::Summary => "summary",
            Self::Hotspots => "hotspots",
            Self::Arch => "arch",
            Self::Unused => "unused",
            Self::Clusters => "clusters",
            Self::Stats => "stats",
            Self::Layout => "layout",
        }
    }
}

impl FrameworkView {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Routes => "routes",
            Self::Middleware => "middleware",
            Self::Validation => "validation",
            Self::Jobs => "jobs",
            Self::Events => "events",
            Self::Providers => "providers",
            Self::Magic => "magic",
            Self::Di => "di",
            Self::Views => "views",
            Self::Inertia => "inertia",
            Self::Ziggy => "ziggy",
            Self::Forms => "forms",
            Self::Models => "models",
            Self::I18n => "i18n",
            Self::Classes => "classes",
            Self::Props => "props",
            Self::Livewire => "livewire",
            Self::Filament => "filament",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_accepts_a_string_or_an_array() {
        let one: MethodBodyParams =
            serde_json::from_value(serde_json::json!({"path": "a.rs", "method": "parse"})).unwrap();
        assert_eq!(one.method.into_vec(), vec!["parse".to_owned()]);
        let many: MethodBodyParams = serde_json::from_value(
            serde_json::json!({"path": "a.rs", "method": ["a", "b"], "doc": true}),
        )
        .unwrap();
        assert!(many.doc && !many.raw);
        assert_eq!(many.method.into_vec(), vec!["a".to_owned(), "b".to_owned()]);
        let wrong = serde_json::json!({"path": "a.rs", "method": 3});
        assert!(serde_json::from_value::<MethodBodyParams>(wrong).is_err());
    }

    #[test]
    fn locate_terms_accept_a_string_or_an_array() {
        let one: LocateParams =
            serde_json::from_value(serde_json::json!({"terms": "refund"})).unwrap();
        assert_eq!(one.terms.into_vec(), vec!["refund".to_owned()]);
        let many: LocateParams = serde_json::from_value(
            serde_json::json!({"terms": ["refund", "checkout.vue"], "all": true}),
        )
        .unwrap();
        assert!(many.all && many.project.is_none());
        assert_eq!(many.terms.into_vec().len(), 2);
        assert!(serde_json::from_value::<LocateParams>(serde_json::json!({})).is_err());
    }

    #[test]
    fn package_usage_needs_a_package_and_defaults_to_the_summary() {
        let plain: PackageUsageParams =
            serde_json::from_value(serde_json::json!({"package": "guzzle"})).unwrap();
        assert!(!plain.calls && plain.project.is_none());
        let calls: PackageUsageParams = serde_json::from_value(
            serde_json::json!({"package": "@vueuse/core", "calls": true, "project": "shop"}),
        )
        .unwrap();
        assert!(calls.calls);
        assert_eq!(calls.project.as_deref(), Some("shop"));
        assert!(serde_json::from_value::<PackageUsageParams>(serde_json::json!({})).is_err());
    }

    #[test]
    fn field_params_need_a_target_and_keep_the_schema_short() {
        let field: FieldParams =
            serde_json::from_value(serde_json::json!({"target": "Client.phone"})).unwrap();
        assert_eq!(field.target, "Client.phone");
        assert!(field.project.is_none());
        let aliased: FieldParams = serde_json::from_value(
            serde_json::json!({"target": "Client.phone", "project": "shop"}),
        )
        .unwrap();
        assert_eq!(aliased.project.as_deref(), Some("shop"));
        assert!(serde_json::from_value::<FieldParams>(serde_json::json!({})).is_err());
        // a `tools/list` alig nő: két rövid mező-leírás, magyar megjegyzés nélkül
        let schema = serde_json::to_string(&schemars::schema_for!(FieldParams)).unwrap();
        assert!(schema.contains("`Class.field`."), "{schema}");
        assert!(!schema.contains("érintési"), "{schema}");
    }

    /// A trace `depth` sémája 1..8 (nem a `u8` 0..255).
    #[test]
    fn trace_depth_schema_is_one_to_eight() {
        let schema = serde_json::to_string(&schemars::schema_for!(TraceParams)).unwrap();
        assert!(schema.contains("\"maximum\":8"), "{schema}");
        assert!(schema.contains("\"minimum\":1"), "{schema}");
        assert!(!schema.contains("255"), "{schema}");
    }

    #[test]
    fn impact_params_are_all_optional() {
        let none: ImpactParams = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(
            none.diff.is_none() && !none.staged && none.depth.is_none() && none.project.is_none()
        );
        let some: ImpactParams = serde_json::from_value(
            serde_json::json!({"diff": "main...HEAD", "depth": 2, "project": "shop"}),
        )
        .unwrap();
        assert_eq!(some.diff.as_deref(), Some("main...HEAD"));
        assert_eq!(some.depth, Some(2));
        let schema = serde_json::to_string(&schemars::schema_for!(ImpactParams)).unwrap();
        assert!(!schema.contains("módosult"), "{schema}");
    }

    #[test]
    fn profile_deps_is_an_optional_flag_with_a_short_doc() {
        let plain: ProfileParams = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!plain.deps && !plain.packages);
        let deps: ProfileParams =
            serde_json::from_value(serde_json::json!({"deps": true, "project": "shop"})).unwrap();
        assert!(deps.deps);
        // a `tools/list` alig nő: egy rövid mező-leírás
        let schema = serde_json::to_string(&schemars::schema_for!(ProfileParams)).unwrap();
        let doc = "Instead: probably unused, missing, dev-only dependencies.";
        assert!(doc.chars().count() <= 80, "{doc}");
        assert!(schema.contains(doc), "{schema}");
    }

    /// A típusok fölötti (magyar) megjegyzés nem kerül a sémába: csak a mezők angol leírása (`tools/list` hossza).
    #[test]
    fn type_comments_stay_out_of_the_schema() {
        for schema in [
            serde_json::to_string(&schemars::schema_for!(OutlineParams)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(MethodBodyParams)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(NextParams)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(PackageUsageParams)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(GenerateParams)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(RenameParams)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(UndoParams)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(ModifyParams)).unwrap(),
        ] {
            for hungarian in ["eszköz", "nézet", "választás", "metódus", "függőség"] {
                assert!(!schema.contains(hungarian), "{hungarian}: {schema}");
            }
        }
    }

    /// A séma már nem hirdeti a `null`-t (`tools/list` diéta), de a kliens kifejezett `null`-ja az opcionális
    /// mezőkre továbbra is ugyanaz, mint a kihagyott mező.
    #[test]
    fn explicit_null_for_an_optional_param_is_still_accepted() {
        let outline: OutlineParams = serde_json::from_value(serde_json::json!({
            "path": "src", "project": null, "format": null, "method": null, "layer": null
        }))
        .unwrap();
        assert_eq!(
            outline,
            OutlineParams {
                path: "src".into(),
                ..OutlineParams::default()
            }
        );
        let trace: TraceParams = serde_json::from_value(serde_json::json!({
            "target": "route::a", "project": null, "effects": null, "depth": null, "to": null, "budget": null
        }))
        .unwrap();
        assert_eq!(
            trace,
            TraceParams {
                target: "route::a".into(),
                ..TraceParams::default()
            }
        );
        let callers: FindCallersParams = serde_json::from_value(serde_json::json!({
            "pattern": "x", "path": null, "method": null, "project": null, "depth": null, "layer": null
        }))
        .unwrap();
        assert!(callers.path.is_none() && callers.depth.is_none() && callers.layer.is_none());
        let search: SearchParams = serde_json::from_value(serde_json::json!({
            "kind": "uses", "pattern": "Order.status", "path": null, "project": null, "layer": null
        }))
        .unwrap();
        assert!(search.path.is_none() && search.project.is_none());
        let impact: ImpactParams = serde_json::from_value(
            serde_json::json!({"diff": null, "depth": null, "project": null}),
        )
        .unwrap();
        assert_eq!(impact, ImpactParams::default());
        let guide: GuideParams =
            serde_json::from_value(serde_json::json!({"topic": null})).unwrap();
        assert!(guide.topic.is_none());
    }

    #[test]
    fn lines_accept_a_number_a_pair_and_aliases() {
        let parse = |value: serde_json::Value| {
            serde_json::from_value::<MethodBodyParams>(value)
                .unwrap()
                .lines
        };
        assert_eq!(
            parse(serde_json::json!({"path": "a.vue", "lines": "5-9"})).as_deref(),
            Some("5-9")
        );
        assert_eq!(
            parse(serde_json::json!({"path": "a.vue", "lines": 7})).as_deref(),
            Some("7")
        );
        assert_eq!(
            parse(serde_json::json!({"path": "a.vue", "lines": [120, 140]})).as_deref(),
            Some("120-140")
        );
        assert_eq!(
            parse(serde_json::json!({"path": "a.vue", "range": "1-3"})).as_deref(),
            Some("1-3")
        );
        assert_eq!(
            parse(serde_json::json!({"path": "a.vue", "lines": null})),
            None
        );
        assert_eq!(parse(serde_json::json!({"path": "a.vue"})), None);
        // a séma változatlanul string, az álnevek nélkül (a `tools/list` nem nő)
        let schema = serde_json::to_string(&schemars::schema_for!(MethodBodyParams)).unwrap();
        assert!(!schema.contains("line_range"), "{schema}");
    }

    #[test]
    fn query_is_an_alias_of_pattern() {
        let search: SearchParams =
            serde_json::from_value(serde_json::json!({"kind": "strings", "query": "Order"}))
                .unwrap();
        assert_eq!(search.pattern, "Order");
        let callers: FindCallersParams =
            serde_json::from_value(serde_json::json!({"query": "cancel", "path": "app"})).unwrap();
        assert_eq!(callers.pattern, "cancel");
        let schema = serde_json::to_string(&schemars::schema_for!(SearchParams)).unwrap();
        assert!(
            schema.contains("\"pattern\"") && !schema.contains("\"query\""),
            "{schema}"
        );
    }

    #[test]
    fn method_schema_allows_string_and_array() {
        let schema = serde_json::to_string(&schemars::schema_for!(MethodBodyParams)).unwrap();
        assert!(schema.contains("anyOf"), "{schema}");
        assert!(schema.contains("\"array\""), "{schema}");
    }

    /// A `modify` argumentumai: a kapcsolók és a projekt a `--` előtt, a szerkesztés sorai utána (a `--`-val kezdődő
    /// tartalomsor sem kapcsoló); üres szerkesztés hiba.
    #[test]
    fn modify_args_keep_options_before_the_edit_lines() {
        let params: ModifyParams = serde_json::from_value(serde_json::json!({
            "file": "a.php@7f3a", "edits": "@@ 1 =\r\n--x\n@@ 2 -", "dry": true, "force": true
        }))
        .unwrap();
        assert_eq!(
            params.to_args("/p").unwrap(),
            [
                "modify",
                "a.php@7f3a",
                "--dry",
                "--force",
                "--project",
                "/p",
                "--",
                "@@ 1 =",
                "--x",
                "@@ 2 -"
            ]
        );
        let only_edits: ModifyParams =
            serde_json::from_value(serde_json::json!({"edits": "@@ file a.php\n@@ 1 -"})).unwrap();
        assert_eq!(
            only_edits.to_args("/p").unwrap(),
            ["modify", "--project", "/p", "--", "@@ file a.php", "@@ 1 -"]
        );
        let empty: ModifyParams =
            serde_json::from_value(serde_json::json!({"edits": " \n "})).unwrap();
        assert!(empty.to_args("/p").is_err());
    }
}
