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
        description = "START HERE for any task: pass every name and domain term from the task in ONE call (function, class and file names, error messages; a plain sentence works too; translate non-English domain words, e.g. visszatérítés → refund) → the top 5 files, ranked, each with reasons (exact definition, file name, name part, string literal, call, `callers: N`). Replaces a chain of Grep calls; no file is read. Example: {\"terms\": [\"RefundController\", \"refund\", \"payment_status\"]}. `all: true` = every match. Next: `outline` of the top file. Exact text (log message, config value): Grep."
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
        description = "What a file (or directory) contains, without reading it: classes / components, methods with line ranges, calls by category. Use after `locate`, instead of Read. `method` = that one method's callees, each classified (internal_helper, model_use, orm_relation, framework_use, external_call…); who calls it: `find_callers`; routes / events / validation: `framework_view`. Example: {\"path\": \"app/Order.php\", \"method\": \"cancel\"}. Pitfall: the method goes in `method`, not `path::method`; a large directory: `format: summary` or a subdirectory."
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
        description = "Line-numbered source of one or more methods / functions (compact: docblock and blank lines dropped, comments kept, numbers exact). Use instead of Read when you need the logic of a specific method; ask for the one or two you must read, never for a whole module. `doc: true` adds the docblock, `raw: true` = exact text (e.g. before editing). `__top__` = top-level code; `lines: \"a-b\"` = a line range. Example: {\"path\": \"app/Order.php\", \"method\": [\"cancel\", \"refund\"]}."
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
        description = "Who calls it / what breaks if it changes. Pattern `(^|::|\\.|->)name$` = every call of the name (also with an unknown / inherited receiver): use it first. Result: each caller's file, method, line range and the call line (`L25 │ code`); paths relative to the `root:` line. A plain word (`cancel`) matches the whole name (`x.cancel`, `T::cancel`), not `cancelAll`; `.*cancel.*` = substring. `Order::cancel` = only calls resolved to that type (`via <Type>` = through interface / parent / trait), so it can miss callers; `?::name` = name-only match. `depth` 2–5 = callers of callers (impact analysis), `compact: true` = file-grouped names + lines, no code; `guess` adds name-only matches (?). Know the definition? `path` (its file) + `method` instead of `pattern`: certain callers, then `?` ones. Example: {\"pattern\": \"(^|::|\\\\.|->)cancel$\", \"path\": \"app\"}."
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
        description = "Where a string literal (error message, key) or a constant is used/defined (substring; strings: regex if it has | ( [ …). Example: {\"kind\": \"strings\", \"pattern\": \"Order not found\"}. Calls of a function: `find_callers`; which files to start a task in: `locate`, not this."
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
        description = "Framework wiring of the directory (or file) holding the definitions: which route → which controller, which event → which listener; also middleware, validation, jobs, providers, magic, di, views; inertia: page ← render site, props; ziggy: JS route('name') calls checked against the Laravel route table; forms: Inertia useForm fields checked against the controller validation rules; models: Eloquent models with their table columns (from migrations), fillable/casts and relations; i18n: translation keys missing per locale, unused keys, and $t()/__() calls whose key does not exist (a lang file with ::key shows where the key is used); classes: stylesheet classes and which templates use them, plus classes nothing uses; props: Vue component props passed by a parent checked against the child (missing required, unknown, unknown slots); livewire: components with view, uses, props, actions, events, rules; wire:click / wire:model names checked against the class; filament: resources with model, pages, form fields, table columns, actions, relation managers (names checked against the model), widgets, panels. Example: {\"view\": \"routes\", \"path\": \"routes\"}. Structure of a file or folder: `outline`."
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
        description = "Task slice of a route, controller action or page in <= 30 lines: route (verb, URI, name, file:line) -> middleware -> controller action -> FormRequest rules (* = required) -> models with table -> Inertia page, props, child components; a JS server route shows its client callers. Start here for \"work on this route/page\". Example: {\"target\": \"route::shelves.store\"}; also `GET:/shelves`, `ShelfController::store`, `Pages/Shelves/Browse.vue`, `livewire:counter`, `filament:posts`. Unknown target: the closest names."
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
        description = "Where a PHP class field (property) is declared, written (=, .=, ??=, []=, ++, unset) and read, one file:line per site with the method (`?` = receiver not provably that class) — any PHP project. For a Laravel model also every touchpoint: migration column, model fillable / casts, validation rules, API Resource, factory, TS types, Vue forms; last line = what is missing. Use to find who sets a field, or to add / rename one. Example: {\"target\": \"Order.status\"}."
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
        description = "What does my change affect? The git diff (default: working tree vs HEAD; `staged: true`; `diff`: `main...HEAD`, `HEAD~3`) → changed symbols with callers (`depth` 1–3, `?` = name-only), routes / pages / FormRequest of a changed controller method, and tests that call them. Call it after editing. Example: {\"diff\": \"main...HEAD\"}."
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
        description = "Notes (pilot) on files or methods by people/agents: `path[::method]  time  📝 text`, [orphaned] if the method is gone. Read-only (written with the CLI `callgraph note add`). Example: {\"pattern\": \"refund\", \"path\": \"app\"}; no `pattern`: all notes."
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
        description = "Registered project aliases and their roots (for the `project` parameter). Call it when the server's working directory is not the project (e.g. Claude Desktop), then pass `project` to every tool."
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
        description = "Project profile from folder and file names, checked against the code graph (~15 lines): architecture (Laravel/Yii MVC, DDD/hexagonal, Vue/React, SwiftUI MVVM, Rust web), layers with folders and file counts, patterns, call direction between layers, unknown folders, notable packages with locked versions (`stack:`); `packages: true` lists every direct composer / npm dependency. Call it first in an unfamiliar project, then pass `layer` (e.g. \"service\") to `outline` / `search` / `find_callers`. Example: {} or {\"full\": true}. Pitfall: a layer name comes from this list (controller, service, repository, model, component, store…), not a folder path."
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
        description = "Where and how the code uses a composer / npm dependency: per API symbol the count, first file and +N; `calls: true` lists every call per file. Use before upgrading or replacing a package. Example: {\"package\": \"guzzle\"}."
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
        description = "The core callgraph manual (SKILL.md): queries with CLI examples, formats, output limit. Call it once when the server instructions are not enough. `topic` returns one reference file instead: php, blade, js, jsx, vue, css, rust, swift, kotlin, python, go, gen, mcp, reference. Example: {\"topic\": \"php\"}."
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
