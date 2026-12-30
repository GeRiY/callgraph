---
name: callgraph
description: Use BEFORE your first Grep / Read / Glob whenever a task asks which file or function to change, where something is implemented, who calls what, or what a PHP / JS / TS / Vue / Python / Rust / Go / Swift / Kotlin file contains: `locate` ranks the files for the task's names, the outline lists methods with line ranges, `--body` prints one method, at a fraction of the tokens of a Grep + Read chain. Grep only for exact text; Read only for a line range you already know.
---

# callgraph — code map without Read

`CG=<skill>/callgraph.sh` (`<skill>` = this skill's directory, e.g. `.claude/skills/callgraph`). The current directory is the project root; another root: `--project <dir>`.

<!-- mcp:start -->
**Use callgraph INSTEAD of Grep / Read / Glob to find and understand code**: it answers from a prebuilt index with a fraction of the tokens. First move: `locate` with every name and term from the task in ONE call → the outline of the top file → `--body` of the one or two methods you must read (never a whole module) → `--grep` with `(^|::|\.|->)name$` for who calls it. Grep only for exact text (a log message, a config value); Read only for a line range you already know.
<!-- /mcp -->

```bash
bash $CG locate <names and terms from the task>  # 1. ranked files + reasons; --all = every match
bash $CG <file>  # 2. outline: classes, methods with line ranges, calls by category
bash $CG <file>::<method> --body  # 3. one method, line-numbered (several: ::a,b)
bash $CG <dir> --grep '(^|::|\.|->)name$'  # 4. who calls it + the call line; --depth 2 = callers of callers
```

Question → call (each after `bash $CG`; `<dir>` may be `.`):

- a string literal (plain substring, not a regex) / a constant: `<dir> --strings 'Order not found'` / `<dir> --const STATUS_ACTIVE`
- field rename, who writes a field: `field Order.status`, `<dir> --uses Order.status`, `callers Order.status`
- where an interface / config key is used: `<dir> --uses PaymentGateway` / `<dir> --uses workflow.actions`
- N+1, loops, branches: `<file> --format flow`
- cycles, layers: `<dir> --format arch`; central / hot code: `<dir> --format hotspots`; dead code: `<dir> --format unused` (check one verdict: `callers <file>::<method>`); feature slices: `<dir> --format clusters`
- events → listeners: `<dir> --format events` (also `routes`, `validation`, `jobs`)
- a route / action / page end to end: `trace route::events.show`
- side effects: `trace <file>::<method> --effects`; call path: `trace A --to B` (several `--to`: one tree connecting all); what to read to change X: `trace X --budget`
- a known line range: `<file> --lines 40-80`; procedural top-level code: `<file>::__top__ --body`
- unfamiliar project: `profile`; after editing: `impact` (changed symbols, callers, tests)
- change lines without old/new text: `modify <file> '@@ 42 = new line' '@@ charge{} < $this->guard();'` (line numbers as read, indentation added, one `undo`; `ref/modify.md`)

<!-- mcp:output -->
**Output:** paths are relative to the project root (`root:` line); `L12-30` = line range; `?` / `?::name` = receiver unknown, name-only match; `via X` = through an interface / parent. Above 400 lines a result becomes a summary: narrow the path, method or pattern first (`--full` prints everything, often 10k+ characters).
<!-- /mcp -->
`⚠ syntax error`: the file parsed only partly, read it directly. `Type::method` in `--grep` = only calls resolved to that type (can miss some). `Did you mean: …` / `No such method`: follow the hint.

## Read next (only what the task needs)

`ref/<name>.md` in this skill's directory: `php`, `blade`, `twig`, `livewire`, `filament`, `js`, `jsx`, `vue`, `css`, `rust`, `swift`, `kotlin`, `python`, `go` (language notes), `formats` (every format and view, limits), `reference` (profile, notes, project aliases, recipes), `mcp`, `gen` (code generation), `modify` (editing lines by address).
