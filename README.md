<h1 align="center">callgraph</h1>

<p align="center">
  <b>A token-efficient code map for AI coding agents.</b><br>
  Structure, categorized call graph, method bodies, "who calls this?" and impact analysis —
  without reading whole files.<br>
  🌐 <a href="https://callgraph.eu/">callgraph.eu</a><br>
  Guides: <a href="https://callgraph.eu/mcp/">MCP setup</a> · <a href="https://callgraph.eu/php/">PHP</a> · <a href="https://callgraph.eu/rust/">Rust</a> ·
  <a href="https://callgraph.eu/typescript/">TypeScript / Vue</a> · <a href="https://callgraph.eu/swift/">Swift</a> · <a href="https://callgraph.eu/locate/">locate</a> ·
  <a href="https://callgraph.eu/profile/">Project profile</a> · <a href="https://callgraph.eu/changelog/">Changelog</a><br>
  💬 Community: <a href="https://group-chat.eu/join/bi9_eSwBlUwKdEzotELT">join the chat</a> · <a href="https://github.com/GeRiY/callgraph/discussions">Discussions</a>
</p>

**Who calls `User::isDemoUser`?** One call, no file reads (real output on [pingcrm](https://github.com/inertiajs/pingcrm), the Laravel demo app):

```text
$ callgraph callers app/Models/User.php::isDemoUser
app/Models/User.php  User::isDemoUser()  L71-74
== level 1 — direct callers
  app/Http/Controllers/UsersController.php  UsersController::update()  L80-106
    L82 │ if (App::environment('demo') && $user->isDemoUser()) {
  app/Http/Controllers/UsersController.php  UsersController::destroy()  L108-117
    L110 │ if (App::environment('demo') && $user->isDemoUser()) {
```

The same answer comes from the MCP tool `find_callers`, so the agent never opens the files.

<p align="center">
  <a href="https://github.com/GeRiY/callgraph/actions/workflows/build-linux.yml"><img alt="build linux" src="https://github.com/GeRiY/callgraph/actions/workflows/build-linux.yml/badge.svg?branch=develop"></a>
  <a href="https://github.com/GeRiY/callgraph/actions/workflows/build-macos.yml"><img alt="build macos" src="https://github.com/GeRiY/callgraph/actions/workflows/build-macos.yml/badge.svg?branch=develop"></a>
  <a href="https://github.com/GeRiY/callgraph/actions/workflows/build-windows.yml"><img alt="build windows" src="https://github.com/GeRiY/callgraph/actions/workflows/build-windows.yml/badge.svg?branch=develop"></a>
  <a href="https://github.com/GeRiY/callgraph/releases/latest"><img alt="release" src="https://img.shields.io/github/v/release/GeRiY/callgraph"></a>
  <a href="LICENSE"><img alt="license: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="platforms" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey">
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#development">Development</a> ·
  <a href="README.hu.md">Magyar</a>
</p>

---

An agent that needs to understand one method usually reads the whole file, then greps, then reads a few more files.
**callgraph** answers those questions from the AST instead, in a few dozen lines: what is in this file, which method
lives on which lines, what it calls (sorted by category), who calls it, and what breaks if it changes.

It ships as a single native Rust binary plus a thin [Claude Code](https://claude.com/claude-code) skill, and it works
just as well from any terminal or script.

```console
$ callgraph.sh --project shop app/Models/Order.php
FILE  /srv/shop/app/Models/Order.php  NS:App\Models
class Order extends Illuminate\Database\Eloquent\Model  L7-23
  constants (1):
    STATUS_OPEN = 'open'
  properties (1):
    mixed $fillable
  saveTranslations()  L13-20
    external_call create, info
    global_helper logger
    internal_helper translations
  translations()  L22-22
    orm_relation hasMany
```

```console
$ callgraph.sh --project shop app --grep saveTranslations --depth 2
== level 1 — directly calls: /saveTranslations/
  /srv/shop/app/Models/Order.php  Caller::run()  L25-25
== level 2 — calls the previous level
  (no more callers)
```

## Highlights

- **Reads the AST, not the text.** Classes / components, methods with exact line ranges, properties, constants,
  imports, docblocks, string literals and `if` / `match` / `switch` branches.
- **Categorized call graph.** Every call is classified: `native_php`, `orm_relation`, `model_use`, `global_helper`,
  `internal_helper`, `external_call`, `framework_use`, Vue `composable_use` and more, so the agent sees intent,
  not just names. Calls whose target is decided at runtime (`$this->$method()`, `obj[key]()`, `getattr(obj, name)()`)
  are marked `dynamic_call` instead of silently missing.
- **"Who calls this?" and impact analysis.** `--grep <pattern> --depth N` walks callers of callers across the whole
  project using a cached, incremental project index.
- **Surgical reads.** `file::method --body` prints just that method, line-numbered; `--lines 30-60` prints any range.
- **Framework views.** Laravel / Yii aware: `routes`, `middleware`, `validation`, `jobs`, `events`, `providers`,
  `magic`, `di`, `views`.
- **Many output formats.** `outline`, `api`, `flow`, `summary`, `hotspots`, `coverage`, `stats`, `mermaid`, `dot`,
  `json`, `jsonl`.
- **Fast and dependency-free.** One static binary (no PHP, Node or jq needed), parallel parsing, mtime-based JSONL cache.
- **English or Hungarian output**, switchable with one command.

### Supported languages

Per-language guides with examples: [PHP](https://callgraph.eu/php/) · [Rust](https://callgraph.eu/rust/) · [TypeScript / JavaScript / Vue](https://callgraph.eu/typescript/) · [Swift / SwiftUI](https://callgraph.eu/swift/).

| Language | Extensions | What you get |
|---|---|---|
| PHP | `.php` | classes, traits, enums, methods, properties, constants, calls with type tracking, framework detection (Laravel, Yii) |
| Blade | `.blade.php` | one `view` per template named like Laravel (`admin.users.index`); `@section` / `@push` / `@slot` blocks as methods with line ranges; `@extends` / `@include` / `<x-alert>` / `<livewire:x>` as `view_use` / `component_use` calls resolved to the template file; PHP in `{{ }}`, `@php` and directives; `@if` / `@foreach` / `@auth` as control flow; `@props`; `route('x')` linked to the route table, `__('k')` / `@lang` to the language files; `rendered by:` / `used by:` lines |
| Rust | `.rs` | modules, structs, enums, traits, `impl` blocks, functions with visibility / `async`, fields, consts, `use` trees, path / method / macro calls, `if` / `match` flow, framework detection from `Cargo.toml` (axum, actix-web, tokio, serde, …) |
| JavaScript / TypeScript | `.js` `.mjs` `.cjs` `.jsx` `.ts` `.tsx` | modules, functions, classes, imports with alias resolution (`jsconfig` / `tsconfig`); React: function components with their props (destructuring, TS types, `propTypes`), hooks, context, react-router tables |
| Vue | `.vue` | props, emits, `setup`, template components and event handlers, `computed`, `watch`, lifecycle hooks, Options API |
| Swift / SwiftUI | `.swift` | classes, structs, enums, protocols, actors, extensions; `View` types as components; `func` / `init` / computed properties (`body`); property wrappers (`@State`, `@Binding`, `@Published`, …); SwiftUI views and modifiers as their own call categories |
| Kotlin / Android | `.kt` `.kts` | classes, objects, interfaces, data / sealed / enum classes, companions, extension functions; `@Composable` functions as components; Compose views and modifiers, coroutines / Flow and Android APIs as their own call categories; Hilt / Dagger `inject` and `provide` edges, Compose Navigation `nav` edges, `ViewModel` factories, method references (`::`) as `(ref)` calls; `*.gradle.kts` build scripts marked |
| Python | `.py` `.pyi` | classes (bases, decorators), functions / methods (`async`, `@staticmethod`, `@classmethod`, `@property`) with signatures, constants, `__all__`, docstrings, imports, calls (`native_python`, `internal_helper`, `static_call`, …), Django / Flask / FastAPI detection |
| Go | `.go` | packages, structs (fields as properties, embedded types), interfaces, type aliases, functions and methods with receivers and signatures (several return values, generics), `const` / `var`, imports (alias, blank, dot), calls (`native_go`, `internal_helper`, …), `go` / `defer`, exported (capitalised) = public; `vendor` / `testdata` skipped, `_test.go` ranked as tests |
| CSS / SCSS | `.css` `.scss` | rule blocks and at-rules (`@media`, `@layer`, Tailwind v4 `@theme` / `@utility` / `@source` …), mixins, functions, variables, `@use` / `@import` |
| JSON / Markdown | `.json` `.md` | key paths with their short values (`package.json::scripts --body` prints one key); heading sections by level, and links |
| HTML | `.html` `.htm` | `<title>` and `<h1>`–`<h6>` heading sections by level; visible text and `title` / `alt` / `placeholder` / `aria-label` / `value` attributes for `--strings` (`<script>` / `<style>` bodies skipped); links; `<script src>` / `<link rel="stylesheet" href>` as `import` lines and import edges (relative, or `/`-rooted from the package root; external URLs are not edges) |

### Which files are processed

Only files with the extensions above, in upper or lower case (`B.PHP` counts as PHP); everything else is ignored.
Also skipped, even with a supported extension: generated files (`package-lock.json`, `*.min.js`, `*.min.css`) and
files with binary content. Minified or bundled JavaScript / CSS is recognised by its content too (very long lines,
e.g. a Vite `app-CBW7lKWe.js`) and skipped. Each file is read once, even if a symlink points to it. Folders like
`vendor/` and `node_modules/` are skipped, and so is everything your `.gitignore` files exclude, with the same rules as
git: `/public/build`, `public/build/`, `build/`, `**/assets`, `*.log`, `!keep.js`, and the `.gitignore` of every
subfolder relative to that folder.

To exclude more in a project, put a `.callgraphignore` file in its root (or in any subfolder). Commit it, and the whole
team gets the same results. A line that is just an extension (`md`, `.md` or `*.md`) skips that extension (the
nearest `.callgraphignore` applies, as before); any other line is a `.gitignore`-style path pattern, relative to the
folder of the file:

```
# callgraph: skip these extensions in this project
md
json
*.vue
# and these paths (same syntax as .gitignore)
public/build/
/storage/
legacy/**/*.php
```

A `protect <pattern>` line (e.g. `protect migrations/`) is the opposite of an exclusion: the matching files stay in
the map and fully queryable, but are marked 🔒 in the output (outline, `--body`, `--lines`, `locate`): protected, read
them, don't edit them. Same pattern rules; a line that is just `protect` stays an extension rule.

To map files your `.gitignore` excludes, add `--no-gitignore` to any command (or set `CALLGRAPH_GITIGNORE=0` for the
MCP server and the hook); `.callgraphignore` and the built-in skipped folders still apply. Note: a bare word such as
`build` in `.callgraphignore` is an extension rule; write `build/` or `/build` for a folder.

### When *not* to use it

- You need the exact text of a known line range: use `--lines` or a targeted read.
- Non-code files (plain text, data dumps): the outline adds little.
- Macro- or reflection-heavy code: dynamic calls that can't be resolved statically are marked `dynamic_call` in the
  outline (PHP, JS / TS / Vue, Python), are not callers for `--grep` / `--depth`, and show up as name-only matches
  (`?`) with `--guess` only where the name is known.
- Files with a syntax error (mid-edit, merge conflict) are flagged with `⚠ syntax error at L<n>` and a closing `⚠`
  line: the code before and after the broken part is still mapped (JS / TS / Vue, Rust: from the next top-level
  function, class or item on), the broken part itself is missing — read such a file directly. The exit code stays 0;
  for CI, add `--strict` (or set `CALLGRAPH_STRICT=1`): `show`, `locate` and `profile` then exit with code 3 when a
  file they read has a syntax error, with the same output.

`--signatures` (or `CALLGRAPH_SIGNATURES=1`) prints the signature (params, return type) on the outline method lines.

## Quick start

```bash
# 1. install (macOS / Linux, see below for Windows)
p="$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)" && t="$(mktemp -d)" \
  && curl -fsSL -o "$t/cg.zip" "https://update.callgraph.eu/v1/download/latest/callgraph-$p.zip?k=install" \
  && mkdir -p ~/.claude/skills && unzip -qo "$t/cg.zip" -d ~/.claude/skills \
  && bash ~/.claude/skills/callgraph/install.sh && rm -rf "$t"

# 2. register a project once
bash ~/.claude/skills/callgraph/projects.sh add shop /absolute/path/to/shop

# 3. ask questions
CG=~/.claude/skills/callgraph/callgraph.sh
bash $CG --project shop app/Models/Order.php                      # outline
bash $CG --project shop app/Models/Order.php::save --body         # one method's source
bash $CG --project shop app --grep 'Order::cancel' --depth 3      # impact analysis
```

Restart Claude Code afterwards so it picks up the skill (`SKILL.md`).

## Installation

Prebuilt packages (skill files + the binary for your platform + install guide) are attached to every
[GitHub Release](https://github.com/GeRiY/callgraph/releases/latest):

| Platform | Package |
|---|---|
| macOS, Apple Silicon (M1–M4) | [callgraph-darwin-arm64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-darwin-arm64.zip) |
| macOS, Intel | [callgraph-darwin-x86_64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-darwin-x86_64.zip) |
| Linux x86_64 (static musl) | [callgraph-linux-x86_64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-linux-x86_64.zip) |
| Linux ARM64 (static musl) | [callgraph-linux-aarch64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-linux-aarch64.zip) |
| Windows x86_64 (Git Bash) | [callgraph-windows-x86_64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-windows-x86_64.zip) |

All five binaries in one archive: `callgraph-<version>.tar.gz` on the same release page.

**macOS / Linux:** use the one-liner from [Quick start](#quick-start). It installs into `~/.claude/skills/callgraph/`
and runs `install.sh`. Updating is the same command; your `projects.json`, `errors.jsonl`, `feedback.jsonl` and
language setting are kept.

**Windows / manual:** unzip the package, copy the `callgraph/` folder under `~/.claude/skills/`
(Windows: `%USERPROFILE%\.claude\skills\`) and run `bash install.sh` there (Git Bash). On macOS `install.sh` also
clears the download quarantine flag. Step-by-step guide (Hungarian): [`skill/TELEPITES.md`](skill/TELEPITES.md).

**From source:** see [Development](#development).

The only runtime requirement is `bash`.

**Other agents (Cursor, Codex CLI, VS Code, Windsurf) or MCP only:** one command wires callgraph into them:

```bash
callgraph setup            # run in your project; wires the clients it finds there / on this machine
callgraph setup --dry-run  # shows which files it would change and the snippet, writes nothing
```

See [Use with other AI tools (MCP)](#use-with-other-ai-tools-mcp).

### Updating

```bash
bash ~/.claude/skills/callgraph/callgraph.sh update --check   # is there a newer release? (changes nothing)
bash ~/.claude/skills/callgraph/callgraph.sh update           # download and install it
```

The update downloads your platform's zip from the latest GitHub Release and overwrites the skill files and `bin/`;
`projects.json`, `errors.jsonl`, `feedback.jsonl` and the language setting are kept. `--force` reinstalls the current
version; `callgraph --version` shows the installed one.
Every release ships a `SHA256SUMS` file; the update verifies the downloaded zip against it and installs nothing on a
mismatch. Releases without it (v0.1.0) are refused unless you pass `--insecure-skip-checksum`. With `--from <zip>` the
zip is checked against `--sha256 <hex>` or a `SHA256SUMS` next to it (otherwise a one-line warning).
`callgraph.sh` also checks for a new release in the background at most once a day (without slowing queries down) and,
if there is one, ends its output with a one-line `ℹ callgraph X is available` notice; `CALLGRAPH_UPDATE_CHECK=0`
turns this off (it is also off when `CI` is set).

**Dev builds (develop branch):** `update --dev` installs the newest build of the `develop` branch (the rolling `dev`
pre-release, version `X.Y.Z-dev.<commit>`, verified against its `SHA256SUMS` like a release); `update --check --dev`
only tells you whether there is a newer one. Dev builds are for trying out unreleased changes and may be unstable. A
plain `update` takes you back to the latest stable release; the background check and the MCP `--auto-update` stay on
stable releases (on a dev build they only speak up for a newer stable version).

## Usage

All commands go through `callgraph.sh` (or the binary directly: `callgraph show …`). `--project <alias>` makes paths
relative to a registered project root; `--project <dir>` (an existing folder, absolute or relative) works without
registering; without it, the current directory is the root.

| Task | Command |
|---|---|
| Where do I start with this task? | `callgraph.sh locate <term>... [--all]` |
| The whole chain of a route / page / Livewire component (route, middleware, action, rules, models, page + props; ≤ 30 lines) | `callgraph.sh trace <route::name\|Ctrl::method\|/uri\|Pages/X.vue\|livewire:x\|filament:posts>` |
| What does my current change affect? (changed symbols of the git diff, their callers, routes, pages, tests to run) | `callgraph.sh impact [--staged\|--diff main...HEAD] [--depth 2] [--compact]` |
| Outline of a file / directory | `callgraph.sh <file\|dir>` |
| One method only | `callgraph.sh <file>::<method>` (several selectors allowed) |
| Method source, line-numbered | `callgraph.sh <file>::<method> --body` |
| Any line range | `callgraph.sh <file> --lines 30-60` |
| Where is it called? | `callgraph.sh <dir> --grep <pattern>` |
| Impact analysis | `callgraph.sh <dir> --grep <pattern> --depth N [--guess]` |
| String literal / constant usages | `callgraph.sh <dir> --strings <pattern>` · `--const <pattern>` |
| Filter by call category | `callgraph.sh <dir> --category model_use,orm_relation` |

### What does my change affect: `impact`

After editing, one call lists the changed symbols of the git diff (working tree + index vs HEAD; `--staged`;
`--diff main...HEAD`; `--diff -` reads a unified diff from stdin) with their callers, the routes / Inertia pages / FormRequest
rules of a changed controller method, and the tests that call them (`?` = name-only match):

```
$ callgraph.sh impact --depth 2
root: /work/shop
impact: 2 changed symbols in 2 files · 2 callers · 1 route · tests: 1 file
app/Http/Controllers/OrganizationsController.php
  OrganizationsController::destroy()  L94-99  (changed L96)
    route DELETE /organizations/{organization} (organizations.destroy)
    callers: none in code (route entry)
    tests: tests/Feature/OrganizationsTest.php::test_can_delete_organization
app/Models/Organization.php
  Organization::contacts()  L20-23  (changed L22)
    callers: OrganizationsController::edit L71 · ContactsController::index L20?
```

`--compact` is one line per symbol, `--format json` a structured object; MCP: the `impact` tool.

### Where to start: `locate`

More on the website: [callgraph.eu/locate](https://callgraph.eu/locate/).

Give `locate` the names and domain terms from the task in one call (function, class and file names, column names,
routes); it answers from the project map, without reading the source, with a short ranked list of files to start
from, each with the reason:

```bash
bash ~/.claude/skills/callgraph/callgraph.sh locate RefundController processRefund refund payment_status checkout.vue --project myapp
```

```
root: /home/me/myapp
locate: 5 terms · 14 matches in 6 files · start here ↓
1. app/Http/Controllers/RefundController.php  ★★★
   class RefundController  L6-16  ← "RefundController", "refund" (exact class)
   store()  L14  calls RefundService::processRefund  ← "processRefund" (call)
2. app/Services/RefundService.php  ★★
   RefundService::processRefund()  L6-9  callers: 2 (RefundController::store, RefundJob::handle)  ← "processRefund", "refund" (exact method)
…
```

A match counts more the stronger it is: exact definition, then file name, then a part of a name (`refund` ~
`RefundJob`, `refunds_table`, singular / plural), then a string literal, then a call. A file that matches several
different terms ranks above one that matches a single term many times, and files with an exact definition or file
name always come before files that only match strings (translations, build output). By default 5 files are shown
(`--all`: every match); terms without a match and terms that are too general are listed at the end. Paths are always
relative to the `root:` line. Plain text search (an exact message or config value) is still a job for grep; `locate`
answers "where do I start?".

Special terms:

- **A phrase**: a quoted argument with spaces (`"Organizer's other events"`) is one term. It is matched as a whole
  (case-insensitive) against string literals, such as UI labels and translations, and is never split into words.
- **A route name**: `route::events.show` lists the route definition first (`->name('events.show')` in
  `routes/*.php`), then every place that uses the name: `route('events.show', …)`, `to_route(…)`,
  `redirect()->route(…)` in PHP, and `route('events.show')` in JS / TS / Vue (Ziggy). If nothing matches, it says
  what was searched.
- **A CSS custom property**: `locate --orange-500` searches for the variable (no `--` separator needed); the known
  options (`--all`, `--project`) stay options.

```bash
bash ~/.claude/skills/callgraph/callgraph.sh locate route::events.show "Organizer's other events" --project myapp
```

### Output formats (`--format`)

| Format | Gives you |
|---|---|
| `outline` (default) | structure + calls by category |
| `api` | public contract + docblocks, no implementation |
| `flow` | `if` / `match` / `switch` branches with line ranges (condition → what it calls) |
| `summary` | one line per file |
| `hotspots` | top 20 methods by in/out degree |
| `coverage` | undocumented public methods |
| `stats` | category statistics |
| `mermaid` / `dot` | diagrams of inheritance and call edges |
| `json` / `jsonl` | the raw graph |
| `props` | Vue and React: props a parent passes vs what the child declares (missing required, unknown, unknown slot) |
| `livewire` | Livewire components: class, template and uses (`<livewire:x>`, `@livewire`, routes), `wire:click` / `wire:model` names checked against the class, events, validation rules (see [docs/LIVEWIRE.md](docs/LIVEWIRE.md)) |
| `filament` | Filament admin panels: resources with model, pages (URIs under the panel path), form fields, table columns, filters, actions, relation managers, plus pages, widgets and panel providers; field / column / relationship names checked against the model and its migration (see [docs/FILAMENT.md](docs/FILAMENT.md)) |
| `routes` `middleware` `validation` `jobs` `events` `providers` `magic` `di` `views` | framework views (run on a directory; `routes` also reads vue-router and Hono / Express tables) |

Large results are capped (above 400 lines a directory outline turns into a summary, a single file into a method
index); `--full` lifts the cap. Full reference: `callgraph.sh --help` and [`skill/SKILL.md`](skill/SKILL.md).

### Project profile

More on the website: [callgraph.eu/profile](https://callgraph.eu/profile/).

In an unfamiliar project, start with `bash ~/.claude/skills/callgraph/callgraph.sh profile [--project alias]`. From
folder and file names (and the framework found in `composer.json` / `package.json` / `Cargo.toml`) it tells you the
architecture (Laravel / Yii layered MVC, DDD / hexagonal, Vue / React frontend, SwiftUI MVVM, Rust web), the layers
with their folders and file counts, the design patterns (Repository, Factory, Strategy, Observer…), the folders
without a clear role, and how the layers call each other. The code graph confirms it: `extends Controller`,
`implements *RepositoryInterface`, `defineStore`, and the direction of the calls between layers. About 15 lines;
`--full` gives the per-folder details. Every file gets a role with a confidence (high / medium / low), or stays
"unknown" — it never guesses. MCP: the `project_profile` tool, and a compact profile is sent on connect.

The layers are listed by file count, so the main layer is always on top. A role found in both the backend and the
frontend is shown apart, e.g. `controller (php)` and `controller (js)` for PHP controllers next to AngularJS ones, and
the call direction keeps the two apart. Third-party code copied into the project (a subfolder with its own
`composer.json`, `package.json` or `LICENSE`, folders like `vendors/`, `third_party/`, `extensions/`, `libs/`, or a
copied framework core: CodeIgniter `system/`, Yii `framework/`, Kohana `system/`) and build output (`dist/`, `build/`,
`*.min/`, minified files) do not count: one line says how many files were skipped and where (`profile --with-vendor`
counts them anyway); your queries still see these files. `event`, `listener`, `job`, `mail` and `notification`
layers need proof in the code (an Event / Listener base class, Laravel's `Dispatchable` or `ShouldQueue`, a
`handle(…)` method in a `Listeners` namespace, `extends Mailable` / `extends Notification`) — a folder that is just
named `Event` is not an event layer. An enum never gets a role from its name (`PaymentProvider` is not a provider);
an `Enums` folder is shown as `enum`. The `flow:` line only links layers that really call each other; a side branch
follows after `;`, e.g. `flow: controller → service → model; command → service`.

A large subtree the profile should not look at at all (an old copy of the whole app, a bundled legacy tool such as
`sn_monitoring/`) can be left out with a path line in `.callgraphignore` (`sn_monitoring/`); note that it then
disappears from every query too.

Use the layers in queries (all opt-in, the default output does not change):

```bash
bash ~/.claude/skills/callgraph/callgraph.sh app --layer service                     # only the service files (name,name...)
bash ~/.claude/skills/callgraph/callgraph.sh . --layer controller:js                 # one ecosystem only: php, js, swift, rust
bash ~/.claude/skills/callgraph/callgraph.sh app --format summary --layers           # summary grouped by layer
bash ~/.claude/skills/callgraph/callgraph.sh app --grep 'Repo::find' --depth 2 --by-layer   # callers grouped by layer
```

`--by-layer` puts the layer closest to the called method first (model → repository → service → controller) and
starts each group with a header such as `[service]  3 calls`, in the short and the long `--grep` view alike (with
`--depth`: in every level). The layer switches classify the files exactly like `profile` (with the same code proof,
read from the project map); without the map (`CALLGRAPH_NO_GRAPH=1`) a folder that needs proof, such as `Event`,
gives the next role (`app/Services/Event/X.php` → `service`).

Folder names that say nothing (or are not English)? A commit-able `.callgraph-layers` file in the project root maps
them: `service = app/Szolgaltatasok, app/Logic`, `ignore-role = app/Legacy`.

### Language

Terminal output and help are in English by default; Hungarian is available:

```bash
bash ~/.claude/skills/callgraph/callgraph.sh set-lang hu    # save (back: set-lang en)
bash ~/.claude/skills/callgraph/callgraph.sh set-lang       # show current language and its source
CALLGRAPH_LANG=hu bash ~/.claude/skills/callgraph/callgraph.sh app/Models/Order.php   # one run only
```

### Use with other AI tools (MCP)

Step-by-step setup per client (Claude Code, Claude Desktop, Cursor, VS Code): [callgraph.eu/mcp](https://callgraph.eu/mcp/).

**One command:** `callgraph setup [--client <list>] [--project <dir> | --user] [--dry-run] [--uninstall] [--yes]`
detects Claude Code, Cursor, Codex CLI, VS Code and Windsurf (`--client claude,cursor,codex,vscode,windsurf` overrides)
and, per client, writes the MCP entry (`<this binary> mcp`) plus a short "use callgraph first" rule:

| Client | MCP entry | Rule |
|---|---|---|
| Claude Code | `.mcp.json` (`--user`: `~/.claude.json`) | `.claude/rules/callgraph.md` |
| Cursor | `.cursor/mcp.json` (`--user`: `~/.cursor/mcp.json`) | `.cursor/rules/callgraph.mdc` (`alwaysApply: true`) |
| VS Code | `.vscode/mcp.json` (`--user`: the user profile `mcp.json`) | `.github/copilot-instructions.md` block |
| Codex CLI | `~/.codex/config.toml` (`[mcp_servers.callgraph]`) | `AGENTS.md` block |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` | `AGENTS.md` block |

Existing config is merged, never replaced; every changed file gets a `.bak` copy; a second run changes nothing;
`--uninstall` removes only what setup wrote. The project files contain the path of this machine's binary, so add them
to `.gitignore` unless every teammate has callgraph at the same path. Restart the client afterwards.

Besides the Claude Code skill (unchanged, fully supported), the same binary is also an
[MCP](https://modelcontextprotocol.io) server on stdio, so any MCP client can use it: `callgraph mcp`.
Tools: `locate`, `outline`, `method_body`, `find_callers`, `search`, `framework_view`, `trace`, `impact`, `notes`, `projects`, `guide`, `project_profile`. They return
the same compact text as the CLI, with the same output cap; read-only, paths are confined to the project root, and
queries never use the network (only the once-a-day update check below does).
On connect the server sends the client a short usage guide in your language (which tool to use when, how to find
callers, how to read the output); Claude Code puts it into the agent's instructions. The `guide` tool returns the core
skill manual (or one topic file with `topic`). Both come from the same source as `SKILL.md`, so they always match.

Claude Code defers MCP tools (it lists only their names), so by default it keeps reaching for Grep / Read first. Add this
to your project's `CLAUDE.md` so it uses callgraph first:

```markdown
# Code navigation
Use the callgraph tools instead of Grep / Read: `locate` with all names from the task, then `outline` of the top
files; `method_body` only for the one or two methods you must read, never for a whole module. Grep only for exact
text; Read only for a known line range.
```

(The skill install writes the equivalent rule to `.claude/rules/callgraph.md` for you.)

The installer can register it for Claude Code for you: `bash install.sh` asks (if the `claude` command is available),
`bash install.sh --mcp` does it without asking, `--no-mcp` skips it. Remove it with
`claude mcp remove -s user callgraph`. By hand:

```bash
# Claude Code, macOS / Linux (picks the binary for your platform):
claude mcp add -s user callgraph -- \
  ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph mcp --auto-update
```

```powershell
# Claude Code, Windows (PowerShell):
claude mcp add -s user callgraph -- "$env:USERPROFILE\.claude\skills\callgraph\bin\windows-x86_64\callgraph.exe" mcp --auto-update
```

Claude Desktop, Cursor and VS Code use a JSON entry with `"command": "<absolute path to the binary>", "args": ["mcp", "--auto-update"]`.
**Recommended: `--auto-update`** — at start (at most every 6 hours) the server installs a newer release exactly like
`callgraph.sh update` (SHA-256 checked, your settings kept) and restarts itself, so the client always talks to the
latest version; if anything fails it just starts the current one. During a session (with or without the flag) a
one-line "newer version available" note is added to a tool answer, at most every 4 hours. It writes only into callgraph's own folder; opt
out of all update checks with `CALLGRAPH_UPDATE_CHECK=0`.
Recipes, tool parameters and safety notes (Hungarian): [`docs/MCP.md`](docs/MCP.md).
While it runs, the MCP server watches the projects it has loaded and refreshes changed files by itself.

### Keeping the project map fresh

After a `git pull` or many edits, `bash ~/.claude/skills/callgraph/callgraph.sh refresh [--project alias]` (add
`--background` to return at once) updates the project map in advance, so the next query does not have to re-analyse.
Optional Claude Code hook: `bash install.sh --hooks` (or `callgraph.sh hook install`) refreshes every file Claude
edits in the background; it adds one entry to `~/.claude/settings.json`, keeps everything else and writes a
`settings.json.bak` backup first. Remove it with `bash ~/.claude/skills/callgraph/callgraph.sh hook uninstall`.
Details (Hungarian): [`docs/PROJECT-GRAPH.md`](docs/PROJECT-GRAPH.md).

### Grep / Read hint (optional hook)

`bash install.sh --nudge-hook` (default off; `--remove-nudge-hook` removes it) adds a Claude Code `PreToolUse` hook
(`callgraph hook install-nudge`) to `.claude/settings.json` (project install) or `~/.claude/settings.json` (user
install). When the agent greps for a code identifier or reads a whole source file in an indexed project, the hook adds
one non-blocking line pointing to `locate` / the outline; it never blocks or fails a tool call. Existing settings are
kept and a `settings.json.bak` backup is written first.

### Session-start check (optional hook)

`bash install.sh` asks once (default yes; non-interactive: `--session-hook`) whether to add a Claude Code
`SessionStart` hook (`callgraph.sh hook install-session`). At the start of a new session it checks, offline, whether a
recommended setting is off — the refresh hook above, the MCP server with `--auto-update`, opting in to the shared
detailed usage counts — or a newer callgraph is out, and if so shows one short note and asks your agent to ask you. Nothing is
changed without your yes; detailed telemetry can only be turned on by you in a terminal. Each item at most every 2 days and 3
times in total (the usage-counts suggestion up to 10 times, never after you said no); `callgraph.sh hook never hook|mcp|telemetry` silences one (`hook reset [item]` brings it back),
`CALLGRAPH_RECOMMEND=0` all; never in CI.
Remove: `callgraph.sh hook uninstall`.

### Local usage stats

callgraph keeps a small usage summary on your computer: how often each command or MCP tool ran, whether it
failed, how long it took and how big its output was, in ranges, how often a successful call returned nothing, and
which options were used (names from a fixed list, never values). For `locate` over MCP it also notes whether the
file the agent opened next was the first result, and per day which command followed which (with the gap and whether
the target was the same file, folder or project, and whether the next call's file / symbol appeared in the previous
call's output — only its position band), session-length bands, and the target file's language and size band.
`stats --events` shows the local per-call log (kept 14 days, never sent; it also has no names). It never records
paths, file or symbol names, search terms, project names or error texts. See it with
`bash ~/.claude/skills/callgraph/callgraph.sh stats [--days N]` (last 7 days by default). It is kept in
`~/.claude/skills/callgraph/stats/` (an MCPB bundle: its own `stats/`; a hand-placed binary: the platform's user data
folder), one small file per month, for about 90 days; turn it off with `CALLGRAPH_STATS=0`, delete it with
`stats --clear` (telemetry settings are kept). It is also off in CI. The first time it records on a machine, one line
on stderr tells you so. `telemetry` commands themselves are not counted.

Errors are split in two columns: **user err** (wrong usage, a file that does not exist, an unsupported file) and
**internal** (a fault of callgraph). Since 0.5.1 user mistakes are only counted, not logged to `errors.jsonl`; the
internal errors are also in `errors.jsonl` with an error id.

### Telemetry

There is no identifier of any kind, and the values are coarse (ranges computed on your machine). Never sent: code,
names, paths, search terms, option values, project names, repository URLs, git user, hostname, e-mail address or
environment values (not hashed either). Controller: Makra Gergő (mgeri1993@gmail.com).

**The notice.** Before any statistics packet is sent you see this once, on a real terminal (from the installer,
`setup`, or after a command's output; never from the MCP server, a hook, a pipe or CI):

```
callgraph sends anonymous usage statistics once a day: version, platform,
which commands and options ran, and how well the results worked (rates and
ranges computed on your machine). Never code, names, paths or search terms.
A daily count (version, platform, activity ranges) is sent as well.
Turn off: callgraph telemetry off  (or DO_NOT_TRACK=1)
See exactly what is sent: callgraph telemetry preview
Details: https://callgraph.eu/privacy
```

The first packet goes the day after. Where nobody saw the notice, only the daily count below is sent.

`callgraph.sh telemetry preview` prints exactly what would be sent (or why nothing would be), `telemetry status`
shows the tier, the notice day, the last day sent and whether the ping and the packet are on, `telemetry off` stops
everything including the daily count, `telemetry reset` returns to the default, `telemetry notice` shows the notice.

#### The daily statistics packet

Once a day, in the background, to `https://telemetry.callgraph.eu/v1`: the schema version, the callgraph version, the
OS / architecture and at most the last 7 closed days (only days from the notice day on). Each day has:

| field | content | values |
| --- | --- | --- |
| `day`, `batch` | the date; a new random number per day, only to drop duplicates on the server | |
| `commands.<kind>.calls` | calls of a command kind | `1-10`, `11-50`, `51-200`, `200p` |
| `…err`, `…empty` | share of calls that failed; share of successful calls with no result | `0`, `lt5`, `5-20`, `20-50`, `50p` (%) |
| `…lat` | median run time | `lt50ms`, `50-200ms`, `200ms-1s`, `1-5s`, `5sp` |
| `…size` | median output size in characters | `lt1k`, `1-4k`, `4-16k`, `16kp` |
| `opts.<kind>.<option>` | calls that used an option (names from a fixed list, at most 60) | as `calls` |
| `quality.used`, `.reask` | share of calls whose target was in the previous output; share repeating the previous command kind without using its output | as `err` |
| `quality.rank` | typical position of the result the next call used | `1`, `2-3`, `4-10`, `10p`, `none` |
| `quality.session` | median calls per session | `1`, `2-5`, `6-20`, `20p` |
| `order.<prev>><next>` | the 20 most frequent command pairs | as `calls` |

**Detailed counts (opt-in).** `bash ~/.claude/skills/callgraph/callgraph.sh telemetry on` asks for a y/N confirmation
in a terminal (an agent cannot answer it) and sends, instead of the packet above, the closed days' counts from
`stats`, including the command-order counts and session bands (still no paths, names, search terms or code). If you
had turned this on earlier, you keep exactly that. On the server the raw daily records are kept for 90 days, then only
monthly totals.

Off: `telemetry off`, `DO_NOT_TRACK=1`, `CALLGRAPH_TELEMETRY=0`, `CALLGRAPH_STATS=0` (no packet), and never in CI.
`CALLGRAPH_COUNT=0` and `CALLGRAPH_UPDATE_CHECK=0` also stop the packet, unless you turned the detailed counts on.
Development and check builds send nothing by default.

#### Anonymous daily count

Once a day, on the first real use (a command that reads, analyses or edits code, or an MCP tool call), callgraph sends one request to
`https://check.callgraph.eu/v1/check` with only: its version (`v`), the OS / architecture (`p`), CLI or MCP server
(`via`), three yes/no flags from a local date file (first use on this install `n`, first this week `w`, first this
month `m`), the kind of install (`inst`: skill, mcpb or manual), the install's age (`age`: `0`, `1-7`, `8-30`,
`31-90`, `90+`, `old`), how many of the last 7 and 30 days it was used (`d7`: 0-7, `d30`: `0`, `1`, `2-5`, `6-15`,
`16-30`) and the number of calls on the previous day callgraph was used (`c`: `0`, `1-10`, `11-50`, `51-200`, `200+`; left out without local stats).
In CI only `v`, `p` and `ci=1` are sent, which does not count as an active install. The server stores no IP addresses, only daily
totals. Update checks and downloads go through `https://update.callgraph.eu` (redirects to GitHub; straight to GitHub
if it is down). Off: `telemetry off`, `CALLGRAPH_COUNT=0`, `DO_NOT_TRACK=1`, `CALLGRAPH_UPDATE_CHECK=0` or
`CALLGRAPH_TELEMETRY=0`. `CALLGRAPH_COUNT=1` turns the daily count back on despite `DO_NOT_TRACK` (the count only).

### Suggested next step (opt-in)

With `CALLGRAPH_NEXT=1` (or `--next`; MCP: `callgraph mcp --next`) a result may end with one line, e.g.
`↪ r7 possible next: [1] OrderService.php::refund --body  [2] callers of refund  [3] outline OrderService.php`.
`bash ~/.claude/skills/callgraph/callgraph.sh next r7 1` (or `next r7 1,3`; MCP: the `next` tool) runs the stored
command exactly. The suggestions are only read-only navigation built from names in that output; nothing is shown when
nothing is clear. `CALLGRAPH_NEXT_LEARN=1` (separate opt-in, local only) re-orders or drops them from your own
acceptance log, and `callgraph next --eval` reports how that would have done offline. The agent instructions say: use one only if it fits the task, otherwise ignore the line.

### Feedback from agents

Every error message carries an `[error-id: …]`. Agents (or you) can attach a note to it, which makes broken
cases easy to collect and fix:

```bash
bash ~/.claude/skills/callgraph/feedback.sh add <error-id> "what I expected, what happened"
bash ~/.claude/skills/callgraph/feedback.sh list --open
```

## How it works

```
files ─► FileWalker ─► LanguageRegistry ─► Language::analyze ─► FileGraph ─► JSONL cache / project index ─► query formats
         (.gitignore,    (by extension)     (mago · oxc · raffia ·   (one shared
          vendor, …)                         pulldown-cmark · syn ·    schema)
                                             tree-sitter-swift ·
                                             tree-sitter-kotlin-ng ·
                                             tree-sitter-python ·
                                             tree-sitter-go)
```

- Every language is a module under `src/lang/<language>/` that maps its AST into one shared `FileGraph` schema; the
  query layer (`src/query/`) never needs to know which language a file was.
- Parsers: [mago](https://github.com/carthage-software/mago) (PHP), [oxc](https://github.com/oxc-project/oxc)
  (JS / TS / Vue), [raffia](https://github.com/g-plane/raffia) (CSS / SCSS),
  [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (Markdown), [syn](https://github.com/dtolnay/syn) (Rust), [tree-sitter-swift](https://github.com/alex-pinkus/tree-sitter-swift) (Swift), [tree-sitter-kotlin-ng](https://github.com/tree-sitter-grammars/tree-sitter-kotlin) (Kotlin), [tree-sitter-python](https://github.com/tree-sitter/tree-sitter-python) (Python), [tree-sitter-go](https://github.com/tree-sitter/tree-sitter-go) (Go).
- Results are cached per file in JSONL (keyed by mtime); "who calls this?" uses an incremental project index (mtime + size) under
  `.callgraph/`.

Design and coding rules: [`ARCHITECTURE.md`](ARCHITECTURE.md) · query layer: [`docs/QUERY.md`](docs/QUERY.md) ·
per-language mapping: [`docs/LANG-JS.md`](docs/LANG-JS.md), [`docs/LANG-CSS.md`](docs/LANG-CSS.md),
[`docs/LANG-DOC.md`](docs/LANG-DOC.md), [`docs/LANG-RUST.md`](docs/LANG-RUST.md), [`docs/LANG-SWIFT.md`](docs/LANG-SWIFT.md), [`docs/LANG-KOTLIN.md`](docs/LANG-KOTLIN.md), [`docs/LANG-PYTHON.md`](docs/LANG-PYTHON.md), [`docs/LANG-GO.md`](docs/LANG-GO.md) (the detailed docs are currently in Hungarian).

## Development

Only Docker is needed locally; the toolchain (Rust stable, rustfmt, clippy, musl target, python3, php) lives in the
dev image (`docker/dev.Dockerfile`):

```bash
bash tools/dev.sh check     # fmt --check + clippy -D warnings + tests (debug profile, like CI) — run before every commit
bash tools/dev.sh build     # release binary: ~/.cache/callgraph-dev/target/release/callgraph
bash tools/dev.sh test      # tests only
bash tools/dev.sh skill     # dist/callgraph-<version>.tar.gz (skill package, Linux)
bash tools/dev.sh shell     # shell inside the container
```

The build output is shared by all checkouts / worktrees (`CALLGRAPH_DEV_TARGET`, default
`~/.cache/callgraph-dev/target`; `CALLGRAPH_DEV_TARGET=local` keeps a per-checkout `target/docker/`), so a new branch
doesn't rebuild every dependency. `check-release` runs the same checks with the release profile (LTO, slow).
With a local toolchain the usual `cargo build --release` / `cargo test` work too. CI
([`.github/workflows/build-*.yml`](.github/workflows), one workflow per platform) builds and tests macOS (arm64, x86_64),
Linux (arm64, x86_64, static musl) and Windows on every push, and publishes a GitHub Release on `v*` tags.

### Bugs and feedback

Found a bug or have an idea? [Open an issue](https://github.com/GeRiY/callgraph/issues/new/choose) — the bug form asks for `callgraph --version`, the command and the output (with its `[error-id: …]` line).

### Contributing

Issues and pull requests are welcome. Before opening a PR, run `bash tools/dev.sh check`.
Adding a language is one new module plus one registration line: see [`docs/UJ-NYELV.md`](docs/UJ-NYELV.md).
Refactors must keep the output byte-identical (`tools/identity_check.sh`).

### Security

Please report vulnerabilities privately through
[GitHub Security Advisories](https://github.com/GeRiY/callgraph/security/advisories/new), not in public issues — see [`SECURITY.md`](SECURITY.md).

## Listed on

<div align="center">

[![M8ven Score](https://m8ven.ai/badge/mcp/geriy-callgraph-96dgjx?v=dd506132eff002dd067b90a1092601d3)](https://m8ven.ai/mcp/geriy-callgraph-96dgjx?s=readme) [![M8ven Live](https://m8ven.ai/badge/mcp/geriy-callgraph-96dgjx?variant=verified)](https://m8ven.ai/mcp/geriy-callgraph-96dgjx?s=readme)

[![callgraph MCP server](https://mcprush.com/badge/callgraph-mcp/card.svg)](https://mcprush.com/to/callgraph-mcp?ref=badge)

[![GeRiY/callgraph MCP server](https://glama.ai/mcp/servers/GeRiY/callgraph/badges/score.svg)](https://glama.ai/mcp/servers/GeRiY/callgraph)

</div>

## Author

Created and maintained by **Gergő Makra** — [LinkedIn](https://www.linkedin.com/in/gergomakra/).

## License

[MIT](LICENSE)
