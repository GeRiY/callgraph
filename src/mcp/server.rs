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
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};

use super::params::{
    FieldParams, FindCallersParams, FrameworkViewParams, GenerateParams, GuideParams, ImpactParams,
    LocateParams, MethodBodyParams, NextParams, NotesParams, OutlineParams, PackageUsageParams,
    ProfileParams, RenameParams, SearchParams, TraceParams, UndoParams,
};
use super::request::ShowQuery;
use super::runner::QueryRunner;
use crate::stats::{CommandKind, McpStats, ToolCall};
use crate::update::usage::{UsageCheck, Via};

/// Az MCP-kiszolgáló; a lekérdezéseket a befecskendezett `QueryRunner` futtatja, a hívásokat a `McpStats` méri.
#[derive(Clone)]
pub(crate) struct CallgraphServer {
    runner: Arc<dyn QueryRunner>,
    stats: Arc<McpStats>,
    /// A napi névtelen check (alapból kikapcsolva; a valódi szerver a `with_usage`-dzsel kapcsolja be).
    usage: Arc<UsageCheck>,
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
        }
        // a `next` csak a javaslatokkal (`--next` / `CALLGRAPH_NEXT=1`) van értelme: nélkülük nincs a listán (indulási token)
        if !crate::next::enabled() {
            tool_router.remove_route("next");
        }
        Self {
            runner,
            stats: Arc::new(stats),
            usage: Arc::new(UsageCheck::disabled()),
            tool_router,
        }
    }

    /// A napi névtelen check bekapcsolása (a nap első eszközhívásakor, háttérszálon; lásd `update::usage`).
    pub(crate) fn with_usage(mut self, usage: UsageCheck) -> Self {
        self.usage = Arc::new(usage);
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
        };
        self.finish(&call, result)
    }

    /// Minden eszköz-hívás vége: a helyi mérés (kikapcsolva semmi), majd az eszköz-eredmény.
    fn finish(&self, call: &ToolCall<'_>, result: Result<String, String>) -> CallToolResult {
        self.stats.tool_call(call, &result);
        self.usage
            .after_use(crate::update::check::now_secs(), Via::Mcp);
        to_result(result)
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
        }
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "START HERE: every name and domain term of the task in ONE call (identifiers, file names, error messages, a plain sentence; translate non-English words) → the top 5 files, ranked, each with reasons. Replaces a chain of Grep calls; reads no file. Example: {\"terms\": [\"RefundController\", \"refund\"]}. `all: true` = every match. Next: `outline` of the top file."
    )]
    async fn locate(&self, Parameters(p): Parameters<LocateParams>) -> CallToolResult {
        self.execute(CommandKind::Locate, ShowQuery::locate(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Structure of a file or directory without reading it: classes, methods with line ranges, calls by category. Use after `locate`, instead of Read. `method` = that method's classified callees. Example: {\"path\": \"app/Order.php\", \"method\": \"cancel\"}. Big directory: `format: summary`."
    )]
    async fn outline(&self, Parameters(p): Parameters<OutlineParams>) -> CallToolResult {
        self.execute(CommandKind::Outline, ShowQuery::outline(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Line-numbered source of one or more methods (compact, numbers exact). Use instead of Read for a method's logic: ask for one or two, never a whole module. `raw: true` = exact text, `__top__` = top-level code, `lines: \"a-b\"` = a range. Example: {\"path\": \"app/Order.php\", \"method\": [\"cancel\", \"refund\"]}."
    )]
    async fn method_body(&self, Parameters(p): Parameters<MethodBodyParams>) -> CallToolResult {
        self.execute(CommandKind::MethodBody, ShowQuery::method_body(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Who calls it / what breaks if it changes: caller file, method, line range, call line. `pattern` `(^|::|\\.|->)name$` = every call of the name, also with an unknown receiver (use it first); `Order::cancel` = only calls resolved to that type, can miss some. Know the definition? `path` + `method` instead: certain callers, then `?` ones (receiver unknown). `depth` 2–5 = callers of callers, `compact: true` = names + lines only. Example: {\"pattern\": \"(^|::|\\\\.|->)cancel$\", \"path\": \"app\"}."
    )]
    async fn find_callers(&self, Parameters(p): Parameters<FindCallersParams>) -> CallToolResult {
        self.execute(CommandKind::FindCallers, ShowQuery::find_callers(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Where a string literal (error message, key) or a constant is used / defined (substring; strings: regex if it has | ( [ …). Example: {\"kind\": \"strings\", \"pattern\": \"Order not found\"}. Calls of a function: `find_callers`; where to start a task: `locate`."
    )]
    async fn search(&self, Parameters(p): Parameters<SearchParams>) -> CallToolResult {
        self.execute(CommandKind::Search, ShowQuery::search(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Framework wiring of a directory: routes, middleware, validation, jobs, events, providers, magic, di, views; Laravel + Inertia: inertia, ziggy, forms, models; any project: i18n, classes, props, livewire, filament (e.g. route → controller, event → listener, model → columns). Example: {\"view\": \"routes\", \"path\": \"routes\"}. What each view shows and checks: `guide` {\"topic\": \"reference\"}."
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
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Task slice of a route, controller action or page in <= 30 lines: route → middleware → action → FormRequest rules → models → Inertia page, props. Start here for \"work on this route/page\". Example: {\"target\": \"route::shelves.store\"}; also `GET:/shelves`, `ShelfController::store`, `Pages/Shelves/Browse.vue`, `livewire:counter`."
    )]
    async fn trace(&self, Parameters(p): Parameters<TraceParams>) -> CallToolResult {
        self.execute(CommandKind::FrameworkView, ShowQuery::trace(p))
            .await
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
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
            idempotent_hint = true,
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
            idempotent_hint = true,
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
            idempotent_hint = true,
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
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Project profile (~15 lines): architecture, layers with folders and file counts, patterns, notable packages (`stack:`); `packages: true` = every direct dependency. Call it first in an unfamiliar project, then pass `layer` (e.g. \"service\") to `outline` / `search` / `find_callers`. Example: {} or {\"full\": true}."
    )]
    async fn project_profile(&self, Parameters(p): Parameters<ProfileParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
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
        let call = Self::plain(kind, started, project.as_deref());
        self.finish(&call, result)
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Where code uses a composer / npm dependency: per API symbol the count and first file; `calls: true` = every call. Use before upgrading a package. Example: {\"package\": \"guzzle\"}."
    )]
    async fn package_usage(&self, Parameters(p): Parameters<PackageUsageParams>) -> CallToolResult {
        let started = Instant::now();
        let project = p.project.clone();
        let runner = Arc::clone(&self.runner);
        let result = tokio::task::spawn_blocking(move || {
            runner.uses(p.project.as_deref(), &p.package, p.calls)
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::PackageUsage, started, project.as_deref());
        self.finish(&call, result)
    }

    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "Run a suggested next step by number instead of composing the call: some results end with `↪ r7 possible next: [1] … [2] …` (server run with `--next`). Use it only if a suggestion fits your task; else ignore the line. Example: {\"result_id\": \"r7\", \"choice\": [1, 3]}. Ids are per project and expire after 24 hours."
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
        let result = tokio::task::spawn_blocking(move || runner.generate(&p))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::Generate, started, project.as_deref());
        self.finish(&call, result)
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
        let result = tokio::task::spawn_blocking(move || runner.rename(&p))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let call = Self::plain(CommandKind::Rename, started, project.as_deref());
        self.finish(&call, result)
    }

    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        ),
        description = "Undo the last change made by generate or rename: a stack, each call goes one write back; without file, a whole group."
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
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        description = "The callgraph manual. `topic` = one reference file instead: php, blade, livewire, filament, js, jsx, vue, css, rust, swift, kotlin, python, go, gen, mcp, reference. Example: {\"topic\": \"php\"}."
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
