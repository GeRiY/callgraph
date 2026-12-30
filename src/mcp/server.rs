//! Az MCP-szerver (rmcp): csak olvasó eszközök a meglévő lekérdező-motor fölött, plusz az opt-in, író `generate`
//! (`--generate` / `CALLGRAPH_GENERATE=1`; nélküle nincs a listában). A leírások rövidek (minden kliensben
//! kontextus-tokenbe kerülnek; a `tools/list` teljes JSON-ja ne nőjön): mit ad, egy példa, a fő buktató, mikor melyik
//! eszköz. Az `initialize` útmutatója és a `guide`
//! eszköz szövege a skill-utasítás forrásából készül (`guide.rs`), így nem csúszik szét a SKILL.md-vel. Minden
//! eszköz-hívás vége egy helyen megy át (`finish`): ott méri a helyi használati statisztika (`stats::McpStats`),
//! és ott indul a napi névtelen check (`update::usage`).

use std::sync::Arc;
use std::time::Instant;

use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, JsonObject, ServerCapabilities, ServerConfig,
};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use serde_json::Value;

use super::params::{
    FieldParams, FindCallersParams, FrameworkViewParams, GenerateParams, GuideParams, ImpactParams,
    LocateParams, MethodBodyParams, ModifyParams, NextParams, NotesParams, OutlineParams,
    PackageUsageParams, ProfileParams, RenameParams, SearchParams, TraceParams, UndoParams,
};
use super::request::ShowQuery;
use super::runner::QueryRunner;
use crate::stats::{CommandKind, McpStats, ToolCall};
use crate::telemetry::{Telemetry, Via};

/// Az MCP-kiszolgáló; a lekérdezéseket a befecskendezett `QueryRunner` futtatja, a hívásokat a `McpStats` méri.
#[derive(Clone)]
pub(crate) struct CallgraphServer {
    runner: Arc<dyn QueryRunner>,
    stats: Arc<McpStats>,
    /// A telemetria (alapból kikapcsolva; a valódi szerver a `with_telemetry`-vel kapcsolja be).
    telemetry: Arc<Telemetry>,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl CallgraphServer {
    pub(crate) fn new(runner: Arc<dyn QueryRunner>, stats: McpStats) -> Self {
        let mut tool_router = Self::tool_router();
        // az egyetlen író eszköz alapból nincs a listán (a „csak olvas” ígéret a meglévő telepítéseknél változatlan)
        if !crate::generate::enabled() {
            tool_router.remove_route("generate");
            tool_router.remove_route("rename");
            tool_router.remove_route("undo");
            tool_router.remove_route("modify");
        }
        // a `next` csak a javaslatokkal (`--next` / `CALLGRAPH_NEXT=1`) van értelme: nélkülük nincs a listán (indulási token)
        if !crate::next::enabled() {
            tool_router.remove_route("next");
        }
        // a `notes` jegyzet nélkül csak „nincs találat”-ot adhat, a `projects` alias nélkül, projekt-munkakönyvtárban
        // üres listát: ilyenkor egyik sincs a listán (indulási token; a helyzetet a végrehajtó ismeri)
        let listing = runner.listing();
        if !listing.notes {
            tool_router.remove_route("notes");
        }
        if !listing.projects {
            tool_router.remove_route("projects");
        }
        // indulási diéta: a generált sémákból kikerül, ami a modellnek nem mond semmit (lásd `slim_schema`)
        for route in tool_router.map.values_mut() {
            let mut schema = route.attr.input_schema.as_ref().clone();
            slim_schema(&mut schema);
            route.attr.input_schema = Arc::new(schema);
        }
        Self {
            runner,
            stats: Arc::new(stats),
            telemetry: Arc::new(Telemetry::disabled()),
            tool_router,
        }
    }

    /// A valódi telemetria bekapcsolása (napi ping a nap első eszközhívásakor, háttérszálon).
    pub(crate) fn with_telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = Arc::new(telemetry);
        self
    }

    /// A lekérdezés a blokkoló szálkészleten fut (elemzés, fájl-I/O), a hiba eszköz-hibaként tér vissza.
    async fn execute(&self, tool: CommandKind, query: Result<ShowQuery, String>) -> CallToolResult {
        let started = Instant::now();
        let target = query
            .as_ref()
            .ok()
            .map(|q| (q.project.clone(), q.path().to_owned()));
        let (project, path) = target.unzip();
        let symbol = query.as_ref().ok().and_then(ShowQuery::symbol);
        let variant = query.as_ref().ok().and_then(|q| q.stats_variant(tool));
        let opts = query
            .as_ref()
            .ok()
            .map(|q| q.option_names())
            .unwrap_or_default();
        let runner = Arc::clone(&self.runner);
        let invalid = query.is_err();
        let result = match query {
            Ok(query) => tokio::task::spawn_blocking(move || runner.run(&query))
                .await
                .unwrap_or_else(|e| Err(e.to_string())),
            Err(message) => Err(message),
        };
        let project = project.flatten();
        let call = ToolCall {
            tool,
            started,
            project: project.as_deref(),
            path: path.as_deref(),
            symbol: symbol.as_deref(),
            invalid,
            variant,
            opts,
        };
        self.finish(&call, result)
    }

    /// Minden eszköz-hívás vége: a helyi mérés (kikapcsolva semmi), majd az eszköz-eredmény.
    fn finish(&self, call: &ToolCall<'_>, result: Result<String, String>) -> CallToolResult {
        self.stats.tool_call(call, &result);
        self.telemetry
            .after_use(crate::update::check::now_secs(), Via::Mcp);
        to_result(result)
    }

    /// A bekapcsolt logikai paraméterek nevei a híváshoz (statisztika; érték soha).
    fn flagged<'a>(mut call: ToolCall<'a>, flags: &[(bool, &str)]) -> ToolCall<'a> {
        for (_, name) in flags.iter().filter(|(on, _)| *on) {
            crate::stats::options::add(&mut call.opts, name);
        }
        call
    }

    /// Egy cél nélküli hívás (`projects`, `project_profile`, `package_usage`, `guide`) leírása.
    fn plain(tool: CommandKind, started: Instant, project: Option<&str>) -> ToolCall<'_> {
        ToolCall {
            tool,
            started,
            project,
            path: None,
            symbol: None,
            invalid: false,
            variant: None,
            opts: project.map_or_else(Vec::new, |_| vec!["project"]),
        }
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "START HERE: every name and domain term of the task in ONE call (identifiers, file names, error messages, a plain sentence; translate non-English words) → the top 5 files, ranked, each with reasons. Example: {\"terms\": [\"RefundController\", \"refund\"]}. Next: `outline` of the top file."
    )]
    async fn locate(&self, Parameters(p): Parameters<LocateParams>) -> CallToolResult {
        self.execute(CommandKind::Locate, ShowQuery::locate(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Structure of a file or directory without reading it: classes, methods with line ranges, calls by category. Use after `locate`, instead of Read. Example: {\"path\": \"app/Order.php\", \"method\": \"cancel\"}. Big directory: `format: summary`."
    )]
    async fn outline(&self, Parameters(p): Parameters<OutlineParams>) -> CallToolResult {
        self.execute(CommandKind::Outline, ShowQuery::outline(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Line-numbered source of one or more methods (compact, numbers exact). Use instead of Read for a method's logic: ask for one or two, never a whole module. Example: {\"path\": \"app/Order.php\", \"method\": [\"cancel\", \"refund\"]}."
    )]
    async fn method_body(&self, Parameters(p): Parameters<MethodBodyParams>) -> CallToolResult {
        self.execute(CommandKind::MethodBody, ShowQuery::method_body(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Who calls it / what breaks if it changes: caller file, method, call line. `pattern` `(^|::|\\.|->)name$` = every call of the name, also with an unknown receiver (use it first); `Order::cancel` = only calls resolved to that type, can miss some. Know the definition? `path` + `method` instead: certain callers, then `?` ones (receiver unknown). Narrow: `path` dir / `layer`. Example: {\"pattern\": \"(^|::|\\\\.|->)cancel$\", \"path\": \"app\"}."
    )]
    async fn find_callers(&self, Parameters(p): Parameters<FindCallersParams>) -> CallToolResult {
        self.execute(CommandKind::FindCallers, ShowQuery::find_callers(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "String literals, constants, or every use of a name. `strings`: literals + CSS custom properties (`--x`); `uses`: every touch of a name, key or `obj.prop`. Example: {\"kind\": \"strings\", \"pattern\": \"Order not found\"}. Capped (`limit`, `full`). Callers: `find_callers`; where to start: `locate`."
    )]
    async fn search(&self, Parameters(p): Parameters<SearchParams>) -> CallToolResult {
        self.execute(CommandKind::Search, ShowQuery::search(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Framework wiring of a directory, one `view` per call (Laravel + Inertia only: inertia, ziggy, forms, models). Example: {\"view\": \"routes\", \"path\": \"routes\"}. What each view shows and checks: `guide` {\"topic\": \"formats\"}."
    )]
    async fn framework_view(
        &self,
        Parameters(p): Parameters<FrameworkViewParams>,
    ) -> CallToolResult {
        self.execute(CommandKind::FrameworkView, ShowQuery::framework_view(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Task slice of a route, controller action or page in <= 30 lines: route → middleware → action → FormRequest rules → models → Inertia page, props. Start here for \"work on this route/page\". Example: {\"target\": \"route::shelves.store\"}. `effects` (side effects), `to` (call path), `budget` (what to read to change it) also take `file::method`."
    )]
    async fn trace(&self, Parameters(p): Parameters<TraceParams>) -> CallToolResult {
        self.execute(CommandKind::FrameworkView, ShowQuery::trace(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Where a PHP class field is declared, written and read: `file:line` + method (`?` = receiver not provably that class). A Laravel model also gets migration, fillable, rules, Resource, factory, TS types, forms, and what is missing. Example: {\"target\": \"Order.status\"}."
    )]
    async fn field(&self, Parameters(p): Parameters<FieldParams>) -> CallToolResult {
        self.execute(CommandKind::FrameworkView, ShowQuery::field(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "After editing: the git diff's changed symbols with their callers (`depth` 1–3, `?` = name-only), routes / pages of a changed action, and the tests that call them. Example: {\"diff\": \"main...HEAD\"}; default = working tree vs HEAD."
    )]
    async fn impact(&self, Parameters(p): Parameters<ImpactParams>) -> CallToolResult {
        self.execute(CommandKind::FindCallers, ShowQuery::impact(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Notes people / agents left on files or methods (read-only): `path[::method]  time  📝 text`. Example: {\"pattern\": \"refund\"}; no `pattern` = all."
    )]
    async fn notes(&self, Parameters(p): Parameters<NotesParams>) -> CallToolResult {
        self.execute(CommandKind::Notes, ShowQuery::notes(p)).await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Registered project aliases and roots. Call it when the server's working directory is not the project, then pass `project` to every tool."
    )]
    async fn projects(&self) -> CallToolResult {
        let started = Instant::now();
        let runner = Arc::clone(&self.runner);
        let result = tokio::task::spawn_blocking(move || runner.projects())
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        self.finish(&Self::plain(CommandKind::Projects, started, None), result)
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Project profile (~15 lines): architecture, layers with folders and file counts, patterns, notable packages (`stack:`). Call it first in an unfamiliar project, then pass `layer` (e.g. \"service\") to `outline` / `search` / `find_callers`."
    )]
    async fn project_profile(&self, Parameters(p): Parameters<ProfileParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let flags = [(p.full, "full"), (p.packages, "packages"), (p.deps, "deps")];
        // a statisztikában (és a parancs-gráfban) külön lépés: `deps`
        let kind = if p.deps {
            CommandKind::Deps
        } else {
            CommandKind::ProjectProfile
        };
        // `deps: true`: a profil helyett a függőség-vizsgálat (ritka, igény szerinti)
        let result = tokio::task::spawn_blocking(move || {
            if p.deps {
                runner.deps(p.project.as_deref())
            } else {
                runner.profile(p.project.as_deref(), p.full, p.packages)
            }
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::flagged(Self::plain(kind, started, project.as_deref()), &flags);
        self.finish(&call, result)
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Where code uses a composer / npm dependency: per API symbol the count and first file. Use before upgrading a package. Example: {\"package\": \"guzzle\"}."
    )]
    async fn package_usage(&self, Parameters(p): Parameters<PackageUsageParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let flags = [(p.calls, "calls")];
        let result = tokio::task::spawn_blocking(move || {
            runner.uses(p.project.as_deref(), &p.package, p.calls)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::PackageUsage, started, project.as_deref());
        self.finish(&Self::flagged(call, &flags), result)
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "Run a suggested next step by number: some results end with `↪ r7 possible next: [1] … [2] …` (server run with `--next`). Ignore it if no suggestion fits. Example: {\"result_id\": \"r7\", \"choice\": [1, 3]}. Ids expire after 24 hours."
    )]
    async fn next(&self, Parameters(p): Parameters<NextParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let result = tokio::task::spawn_blocking(move || {
            let choices = crate::next::parse_choices(&p.choice.to_text()).ok_or_else(|| {
                crate::tf!(
                    "Not a choice: {} (expected 1, 2, 3 or a list like [1, 3]).",
                    "Nem választás: {} (1, 2, 3 vagy lista, pl. [1, 3]).",
                    p.choice.to_text()
                )
            })?;
            if crate::next::parse_id(&p.result_id).is_none() {
                return Err(super::runner::unknown_result(&p.result_id));
            }
            runner.next(p.project.as_deref(), &p.result_id, &choices)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::Next, started, project.as_deref());
        self.finish(&call, result)
    }

    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        ),
        description = "Generate PHP, Vue or React code from a short expression and write it (no overwrite; backup and syntax check first). E.g. {\"expr\": \"c:Pay > ctor(-Client $http)\", \"write\": \"app/Pay.php\"}. Also vue: react: hook: laravel:."
    )]
    async fn generate(&self, Parameters(p): Parameters<GenerateParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let flags = [
            (p.dry, "dry"),
            (p.diff, "diff"),
            (p.upsert, "upsert"),
            (p.write.is_some(), "write"),
            (p.into.is_some(), "into"),
            (p.after.is_some(), "after"),
            (p.before.is_some(), "before"),
            (p.at.is_some(), "at"),
            (p.replace.is_some(), "replace"),
            (p.expect.is_some(), "expect"),
            (p.pin.is_some(), "pin"),
        ];
        let result = tokio::task::spawn_blocking(move || runner.generate(&p))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::Generate, started, project.as_deref());
        self.finish(&Self::flagged(call, &flags), result)
    }

    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        ),
        description = "Rename safely across the whole project: route (Laravel name or 'a.*' prefix), class (PHP FQCN, moves file) or method (Class::method). One line per file, backups, one undo. dry previews."
    )]
    async fn rename(&self, Parameters(p): Parameters<RenameParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let flags = [
            (p.dry, "dry"),
            (p.strings, "strings"),
            (p.keep_table, "keep-table"),
        ];
        let result = tokio::task::spawn_blocking(move || runner.rename(&p))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::Rename, started, project.as_deref());
        self.finish(&Self::flagged(call, &flags), result)
    }

    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        ),
        description = "Undo the last change made by generate, rename or modify: a stack, each call goes one write back; without file, a whole group."
    )]
    async fn undo(&self, Parameters(p): Parameters<UndoParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let result = tokio::task::spawn_blocking(move || runner.undo(&p))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::Undo, started, project.as_deref());
        self.finish(&call, result)
    }

    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        ),
        description = "Edit lines of existing files, no old/new text. edits: `@@ <where> <op> [text]`, multi-line text below until the next `@@`. where: 42, 42-45, method, Class::method, method{} (body), method:3, Class$ (class end), 0, $; `42 in Class::method` refuses unless the line is inside it. op: = replace, > insert after, < before, - delete, s/old/new/[g]. Line numbers = the file as read; indentation is added; `@@ file <path>` for more files. A new syntax error is refused; undo reverts."
    )]
    async fn modify(&self, Parameters(p): Parameters<ModifyParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let flags = [
            (p.dry, "dry"),
            (p.force, "force"),
            (p.imports == Some(false), "no-imports"),
        ];
        let result = tokio::task::spawn_blocking(move || runner.modify(&p))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::Modify, started, project.as_deref());
        self.finish(&Self::flagged(call, &flags), result)
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        ),
        description = "The callgraph manual. `topic` = one reference file instead: php, blade, twig, livewire, filament, js, jsx, vue, css, rust, swift, kotlin, python, go, gen, modify, mcp, formats, reference. Example: {\"topic\": \"php\"}."
    )]
    async fn guide(&self, Parameters(p): Parameters<GuideParams>) -> CallToolResult {
        let started = Instant::now();
        let result = match p.topic.as_deref() {
            None => Ok(super::guide::manual()),
            Some(topic) => super::guide::topic(topic),
        };
        self.finish(&Self::plain(CommandKind::Guide, started, None), result)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for CallgraphServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "callgraph",
                crate::update::build_version(),
            ))
            .with_instructions(super::guide::instructions() + &self.runner.startup_note())
    }
}

/// Siker: a CLI-vel azonos szöveg; hiba: `isError` eszköz-eredmény a kétnyelvű üzenettel (nem protokoll-hiba).
fn to_result(result: Result<String, String>) -> CallToolResult {
    match result {
        Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
        Err(message) => CallToolResult::error(vec![ContentBlock::text(message)]),
    }
}

/// A `tools/list` diétája: a generált bemeneti sémából kikerül, ami csak indulási token (minden kliensnél, minden
/// munkamenetben), és a modellnek nem mond semmit: a `$schema`, a `default: null | false`, a `format` (`uint8`…),
/// a `minimum: 0` és a `maximum: 255` (az `u8` határai; a valódi határ, pl. a `trace` 1..8-a, marad), az üres
/// string alapérték (`default: ""`), és az opcionális mezők `null`-ága (`["string","null"]` → `"string"`). A `$defs`
/// tábla hivatkozásai helyben kifejtve (`inline_refs`: ugyanaz a séma, laposabban, `$ref` nélkül). A deszerializáló
/// nem változik: a kihagyott és a kifejezett `null` érték továbbra is elfogadott (`Option` + `#[serde(default)]`).
fn slim_schema(schema: &mut JsonObject) {
    schema.shift_remove("$schema");
    inline_refs(schema);
    slim_node(schema);
}

/// A `$defs` feloldása: minden `{"$ref": "#/$defs/X"}` helyére az `X` sémája kerül (a csomópont saját kulcsai, pl. a
/// leírás, megmaradnak), a `$defs` tábla pedig kikerül: a felsorolás / `anyOf` ott áll, ahol a modell a mezőt olvassa.
fn inline_refs(schema: &mut JsonObject) {
    let Some(Value::Object(defs)) = schema.shift_remove("$defs") else {
        return;
    };
    inline_node(schema, &defs, 0);
}

/// Egy csomópont és minden gyereke (objektum-értékek és tömb-elemek). A mélység-korlát az önmagára hivatkozó típus
/// ellen véd (ilyen paraméter-típus nincs).
fn inline_node(node: &mut JsonObject, defs: &JsonObject, depth: usize) {
    const MAX_DEPTH: usize = 12;
    if depth > MAX_DEPTH {
        return;
    }
    let target = node
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/$defs/"))
        .and_then(|name| defs.get(name))
        .and_then(Value::as_object)
        .cloned();
    if let Some(target) = target {
        node.shift_remove("$ref");
        for (key, value) in target {
            node.entry(key).or_insert(value);
        }
    }
    for value in node.values_mut() {
        match value {
            Value::Object(child) => inline_node(child, defs, depth + 1),
            Value::Array(items) => {
                for item in items {
                    if let Value::Object(child) = item {
                        inline_node(child, defs, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Egy séma-csomópont és a gyerekei (`properties`, `$defs`, `anyOf` / `oneOf`, `items`). A `properties` és a `$defs`
/// kulcsai nevek, nem séma-kulcsszavak: az `outline` `format` nevű mezője ezért megmarad.
fn slim_node(node: &mut JsonObject) {
    node.shift_remove("format");
    let empty_default = match node.get("default") {
        Some(Value::Null | Value::Bool(false)) => true,
        Some(Value::String(text)) => text.is_empty(),
        _ => false,
    };
    if empty_default {
        node.shift_remove("default");
    }
    for (key, limit) in [("minimum", 0), ("maximum", 255)] {
        if node.get(key).and_then(Value::as_u64) == Some(limit) {
            node.shift_remove(key);
        }
    }
    drop_null_alternative(node);
    for key in ["properties", "$defs"] {
        if let Some(Value::Object(children)) = node.get_mut(key) {
            for child in children.values_mut() {
                if let Value::Object(child) = child {
                    slim_node(child);
                }
            }
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(alternatives)) = node.get_mut(key) {
            for alternative in alternatives {
                if let Value::Object(alternative) = alternative {
                    slim_node(alternative);
                }
            }
        }
    }
    if let Some(Value::Object(items)) = node.get_mut("items") {
        slim_node(items);
    }
}

/// Az opcionális mező `null`-ága: `"type": ["string","null"]` → `"string"`, `anyOf: [X, {"type":"null"}]` → `X`
/// (az `X` kulcsai a csomópontba kerülnek, a leírás mellé).
fn drop_null_alternative(node: &mut JsonObject) {
    let kept = match node.get("type") {
        Some(Value::Array(types)) if types.len() == 2 && types.iter().any(is_null_name) => {
            types.iter().find(|name| !is_null_name(name)).cloned()
        }
        _ => None,
    };
    if let Some(kept) = kept {
        node.insert("type".to_owned(), kept);
        // a helyben kifejtett felsorolás `null` eleme is az opcionális mező `null`-ága
        if let Some(Value::Array(values)) = node.get_mut("enum") {
            values.retain(|value| !value.is_null());
        }
    }
    let hoisted = match node.get("anyOf") {
        Some(Value::Array(alternatives))
            if alternatives.len() == 2 && alternatives.iter().any(is_null_schema) =>
        {
            alternatives
                .iter()
                .find(|alternative| !is_null_schema(alternative))
                .and_then(Value::as_object)
                .cloned()
        }
        _ => None,
    };
    if let Some(other) = hoisted {
        node.shift_remove("anyOf");
        // a csomópont saját kulcsa (a mező leírása) nyer a helyben kifejtett típuséval szemben
        for (key, value) in other {
            node.entry(key).or_insert(value);
        }
    }
}

fn is_null_name(value: &Value) -> bool {
    value.as_str() == Some("null")
}

/// Pontosan `{"type": "null"}`.
fn is_null_schema(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|schema| schema.len() == 1 && schema.get("type").is_some_and(is_null_name))
}

#[cfg(test)]
mod tests {
    use rmcp::schemars::schema_for;

    use super::*;

    fn slimmed(schema: &impl serde::Serialize) -> (JsonObject, String) {
        let Ok(Value::Object(mut object)) = serde_json::to_value(schema) else {
            panic!("the schema is an object");
        };
        slim_schema(&mut object);
        let text = serde_json::to_string(&object).unwrap();
        (object, text)
    }

    /// A zaj eltűnik, a tartalom marad: leírások, kötelező mezők, a valódi határok.
    #[test]
    fn slim_schema_drops_the_noise_and_keeps_the_content() {
        let (trace, text) = slimmed(&schema_for!(TraceParams));
        for noise in ["$schema", "\"default\"", "\"format\"", "\"null\"", "255"] {
            assert!(!text.contains(noise), "{noise}: {text}");
        }
        assert_eq!(trace["required"], serde_json::json!(["target"]));
        let depth = &trace["properties"]["depth"];
        assert_eq!(depth["type"], "integer");
        assert_eq!(depth["minimum"], 1);
        assert_eq!(depth["maximum"], 8);
        assert!(depth["description"].is_string(), "{text}");
        assert_eq!(trace["properties"]["effects"]["type"], "boolean");
        // a `budget` (u32) alsó határa (0) nem hír
        let budget = &trace["properties"]["budget"];
        assert_eq!(budget["type"], "integer");
        assert!(budget.get("minimum").is_none(), "{text}");
    }

    /// Az `outline` `format` nevű mezője nem séma-kulcsszó: megmarad, a `null`-ág nélkül, a felsorolásra mutatva.
    #[test]
    fn slim_schema_keeps_a_property_named_format() {
        let (outline, text) = slimmed(&schema_for!(OutlineParams));
        let format = &outline["properties"]["format"];
        assert!(format["description"].is_string(), "{text}");
        assert!(format.get("anyOf").is_none(), "{text}");
        // a felsorolás helyben áll (`$defs` / `$ref` nélkül), `null` elem nélkül
        let values = format["enum"].as_array().expect("an inline enum");
        assert!(values.contains(&Value::from("hotspots")), "{text}");
        assert!(values.iter().all(Value::is_string), "{text}");
        assert_eq!(format["type"], "string");
        assert!(!text.contains("$ref") && !text.contains("$defs"), "{text}");
        assert!(!text.contains("\"null\""), "{text}");
        assert_eq!(outline["properties"]["full"]["type"], "boolean");
        // a `project` csak típus: a neve elmondja (leírás nélkül, 12 eszközben)
        let project = &outline["properties"]["project"];
        assert_eq!(project["type"], "string");
        assert!(project.get("description").is_none(), "{text}");
    }

    /// A `$defs` hivatkozásai helyben kifejtve, egymásba ágyazva is (`next`: `Choice` → `ChoiceItem`); a mező saját
    /// leírása megmarad, az üres string alapérték kikerül.
    #[test]
    fn slim_schema_inlines_the_definitions() {
        for schema in [
            schema_for!(LocateParams),
            schema_for!(MethodBodyParams),
            schema_for!(SearchParams),
            schema_for!(FrameworkViewParams),
            schema_for!(NextParams),
        ] {
            let (_, text) = slimmed(&schema);
            assert!(!text.contains("$ref") && !text.contains("$defs"), "{text}");
        }
        let (locate, text) = slimmed(&schema_for!(LocateParams));
        let terms = &locate["properties"]["terms"];
        assert!(terms["description"].is_string(), "{text}");
        assert_eq!(terms["anyOf"].as_array().map(Vec::len), Some(2), "{text}");
        let (search, text) = slimmed(&schema_for!(SearchParams));
        assert_eq!(
            search["properties"]["kind"]["enum"],
            serde_json::json!(["strings", "constants", "uses"]),
            "{text}"
        );
        let (view, text) = slimmed(&schema_for!(FrameworkViewParams));
        assert!(text.contains("\"filament\""), "{text}");
        assert!(view["properties"]["view"]["enum"].is_array(), "{text}");
        let (callers, text) = slimmed(&schema_for!(FindCallersParams));
        assert!(
            callers["properties"]["pattern"].get("default").is_none(),
            "{text}"
        );
    }

    /// Kézzel írt séma: a hivatkozás helyére a definíció kerül, a csomópont saját kulcsa nyer, a `null`-ág eltűnik.
    #[test]
    fn inline_refs_keep_the_own_keys_of_the_node() {
        let Value::Object(mut schema) = serde_json::json!({
            "$defs": {
                "Kind": {"type": "string", "enum": ["a", "b"], "description": "the type's own text"},
                "Many": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"$ref": "#/$defs/Kind"}}]},
            },
            "type": "object",
            "properties": {
                "kind": {"description": "which", "anyOf": [{"$ref": "#/$defs/Kind"}, {"type": "null"}]},
                "many": {"description": "names", "$ref": "#/$defs/Many", "default": ""},
            },
        }) else {
            panic!("an object");
        };
        slim_schema(&mut schema);
        let text = serde_json::to_string(&schema).unwrap();
        assert!(!text.contains("$ref") && !text.contains("$defs"), "{text}");
        let kind = &schema["properties"]["kind"];
        assert_eq!(kind["description"], "which", "{text}");
        assert_eq!(kind["enum"], serde_json::json!(["a", "b"]), "{text}");
        assert!(kind.get("anyOf").is_none(), "{text}");
        let many = &schema["properties"]["many"];
        assert_eq!(many["description"], "names", "{text}");
        assert!(many.get("default").is_none(), "{text}");
        assert_eq!(many["anyOf"][1]["items"]["type"], "string", "{text}");
    }

    /// Egyik eszköz sémájában sem marad `default: null | false`, `$schema` vagy `null`-ág; a string | tömb `anyOf`
    /// és a nem üres alapérték megmarad.
    #[test]
    fn no_schema_keeps_a_null_default_or_a_null_type() {
        for schema in [
            schema_for!(LocateParams),
            schema_for!(OutlineParams),
            schema_for!(MethodBodyParams),
            schema_for!(FindCallersParams),
            schema_for!(SearchParams),
            schema_for!(FrameworkViewParams),
            schema_for!(TraceParams),
            schema_for!(FieldParams),
            schema_for!(ImpactParams),
            schema_for!(NotesParams),
            schema_for!(ProfileParams),
            schema_for!(PackageUsageParams),
            schema_for!(GuideParams),
            schema_for!(NextParams),
            schema_for!(GenerateParams),
            schema_for!(RenameParams),
            schema_for!(UndoParams),
            schema_for!(ModifyParams),
        ] {
            let (_, text) = slimmed(&schema);
            for noise in [
                "$schema",
                "\"default\":null",
                "\"default\":false",
                "\"null\"",
                "uint",
                "255",
            ] {
                assert!(!text.contains(noise), "{noise}: {text}");
            }
            assert!(text.contains("\"description\""), "{text}");
            assert!(!text.contains("\"default\":\"\""), "{text}");
        }
        let (_, body) = slimmed(&schema_for!(MethodBodyParams));
        assert!(
            body.contains("anyOf") && body.contains("\"array\""),
            "{body}"
        );
    }

    /// Csak a pontosan kételemű, `null`-t tartalmazó alak egyszerűsödik; más `anyOf` / típuslista érintetlen.
    #[test]
    fn only_the_null_alternative_collapses() {
        let Value::Object(mut node) = serde_json::json!({
            "type": ["string", "integer"],
            "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": ["string", "null"]}}],
        }) else {
            panic!("an object");
        };
        slim_node(&mut node);
        assert_eq!(node["type"], serde_json::json!(["string", "integer"]));
        assert_eq!(node["anyOf"][1]["items"]["type"], "string");
        assert_eq!(node["anyOf"].as_array().map(Vec::len), Some(2));
    }
}
