# callgraph — MCP server

`CG=<skill>/callgraph.sh`, as in [SKILL.md](../SKILL.md) (the core: start there).

## MCP server (`callgraph mcp`)

<!-- mcp:tools -->
Also: `search` (a string literal, a constant, every use of a name), `trace` (a route / action / page end to end; `effects`, `to`, `budget`), `field` (`Class.field`), `framework_view` (routes, validation, events …), `outline` with `format` (flow, arch, hotspots, unused), `impact` (after editing), `project_profile`, `guide` (manual).
<!-- /mcp -->
Tool details (the long form of the list above):

callgraph (`callgraph mcp`): AST-based, token-efficient code map (PHP / Blade, Rust, JS / TS / Vue, Swift, Kotlin, Python, Go, SCSS); the CLI's
queries as read-only tools, with the same output. Use it before reading a code file. Paths are relative to the project
root: a registered alias (`project`, list: `projects`) or the server's working directory. Typical flow: `locate`
(where to start) → `outline` → `method_body` for just the method you need → `find_callers` with the name pattern.
- `locate` `{terms}`: where to start with a task (see above): ranked files with reasons, from the names and terms
  of the task in one call; `all: true` = every match, not just the top 5. A glob or `Name.js` matches file names (`'*Samples.js'`).
- `outline` `{path}`: structure of a file or directory: classes / components, methods with line ranges, calls by
  category. Start here. `method`: one method's call graph; `format`: `api`, `flow` (branches), `summary`, `hotspots`, `arch` (layers, violations, cycles), `unused` (dead methods).
- `method_body` `{path, method}`: line-numbered source; `method` is a name or a list (`["store", "update"]`). Compact
  by default (docblock above and blank lines dropped, comments kept, line numbers exact); `doc: true` adds the
  docblock, `raw: true` gives the exact text.
- `find_callers` `{pattern}`: who calls it (file, method, line range, call line); `path` narrows the scope, `depth`
  2–5 = impact analysis (callers of callers), `guess: true` adds name-only matches. JS / TS / Vue keys:
  `useForm.js::submit` (export), `route::orders.show`, `i18n::orders.title`, `Card.vue::emit:save`, `Atoms/AtomButton.vue`.
- `search` `{kind: strings | constants | uses, pattern}`: where a string literal (error message, key) or a constant is;
  `uses` = every touch of a name (`x`, `Class.x`, `'key'`): def / write / read / call / key in one list; a PHP class name
  (`PaymentGateway`) lists impl / bind / cfg / new / static / type, a config key (`workflow.actions`) what it drives. `strings`: at most 40 matches per file / 120 in all, digit variants collapse (`L2-L601 ×600 "x #"`); `limit` overrides.
- `framework_view` `{view, path}`: `routes`, `middleware`, `validation`, `jobs`, `events`, `providers`, `magic`,
  `di`, `views` of a directory; Laravel + Inertia (project root): `ziggy`, `forms`, `models`, `inertia`; any project:
  `i18n` (translation keys ↔ `$t()` / `__()`), `classes` (CSS classes ↔ templates).
- `trace` `{target}`: task slice of a route / controller action / page (`route::x`, `GET:/uri`, `Ctrl::method`,
  `Pages/X.vue`); `effects: true` = side effects reachable from it, `to` = the call path to another target, `budget` =
  what to read to change it in ~N tokens; these three also take `file::method`.
- `field` `{target: Class.field}`: where a PHP class field is declared, written and read (`?` = receiver not provably
  that class); a Laravel model also gets migration, fillable, rules, Resource, factory, TS types, forms.
- `project_profile`: architecture, layers with folders, patterns (~15 lines); then narrow queries with `layer`.
- `impact` `{diff?, staged?, depth?}`: what the current change affects: the git diff (working tree vs HEAD; `staged: true`; `diff`: `main...HEAD`, `HEAD~3`) as changed symbols with their callers (`depth` 1–3, `?` = name-only), routes / pages / FormRequest rules of a changed controller method, and the tests that call them. Call it after editing.
- `notes`: notes left on files / methods (`📝`, read-only); listed only when the working directory or a registered project has notes. `projects`: the registered aliases; listed only when an alias exists or the working directory is not a project. `guide`: the core manual (CLI examples); `topic` (`php`, `blade`, `js`, `vue`, `css`, `rust`, `swift`, `kotlin`, `python`, `go`, `gen`, `mcp`, `formats`, `reference`) returns one reference file (`formats`: what each `format` / `view` shows, limits).
- `next` `{result_id, choice}` (listed only when the server runs with `callgraph mcp --next`): some results end with
  `↪ r7 possible next: [1] … [2] …` (read-only navigation); run one by number (`choice: 1` or `[1, 3]`), only if it
  fits your task; otherwise ignore the line.
Output is capped at 400 lines (directory → summary, file → method index, search → 1 line per match): narrow `path`,
`method` or `pattern` first; `full: true` prints everything (often 10k+ characters), only when justified.
`mcp --auto-update` never delays startup: it installs in the background and a reply notice says to `/mcp` → reconnect.

CLI equivalents: `locate` = `bash $CG locate <term>…`, `outline` = `bash $CG <path>` (`method` = `<path>::name`), `method_body` = `::name --body`,
`find_callers` = `--grep`, `search` = `--strings` / `--const` / `--uses`, `framework_view` = `--format <view>`, `trace` = `bash $CG trace <target>`, `impact` = `bash $CG impact`, `notes` = `--notes`.

## Wiring clients (`callgraph setup`)

`callgraph setup [--client claude,cursor,codex,vscode,windsurf] [--project <dir> | --user] [--dry-run] [--uninstall] [--yes]`
writes, per client, the MCP entry (`<this binary> mcp`) and a short use-callgraph-first rule; no `--client` = the clients
found. Default scope: the project (cwd, or `--project <dir>`); `--user` = user-level files (Codex and Windsurf MCP config is
always user-level). Files: Claude Code `.mcp.json` + `.claude/rules/callgraph.md`; Cursor `.cursor/mcp.json` +
`.cursor/rules/callgraph.mdc`; VS Code `.vscode/mcp.json` + `.github/copilot-instructions.md`; Codex `~/.codex/config.toml` +
`AGENTS.md`; Windsurf `~/.codeium/windsurf/mcp_config.json` + `AGENTS.md`. `AGENTS.md` / instruction files get a
`<!-- callgraph:start -->` … `<!-- callgraph:end -->` block (only that block is touched). Existing config is merged, changed
files get a `.bak`, a second run changes nothing, `--dry-run` writes nothing (prints files and snippets), `--uninstall` removes
only what setup wrote. Restart the client afterwards.
