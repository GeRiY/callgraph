# Changelog

All notable changes to callgraph. Work is collected in packages on the `develop` branch and released together.
Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versions: [SemVer](https://semver.org/).

## [Unreleased]

## [1.10.1] — 2026-12-31

### Fixed

- **The anonymous daily count no longer misses days:** from the command line, only the file view forms (`<file>`,
  `--body`, `--grep`, `--strings`, `--uses`) sent it, so a day with only `locate`, `callers`, `impact`, `modify` or
  the like was not counted. Now every command that reads, analyses or edits code counts; `stats`, `telemetry`,
  `update`, `setup`, `refresh`, hooks and the MCP server start do not (MCP tool calls already did). Unchanged: at most
  one request a day to `check.callgraph.eu`, the same fields (version, platform, a few coarse ranges; no ID, no IP
  stored), and the off switches (`callgraph.sh telemetry off`, `DO_NOT_TRACK=1`, `CALLGRAPH_COUNT=0`,
  `CALLGRAPH_TELEMETRY=0` and the others).

## [1.10.0] — 2026-12-31

### Added

- **Twig templates (`.twig`, `.html.twig`) are indexed:** the outline shows the `extends` parent, blocks with line
  ranges and which parent blocks they override, macros, includes / embeds, `set` and read variables and a `used by:`
  line. `extends`, `include`, `embed`, `use`, `import`, `from … import` and `source()` resolve to project files, and
  `callers` finds the calls of a macro made through `import … as` or `from … import`. `callers` on a template
  (`<file>::template`) lists the templates that extend / include / embed / import it, `uses <template path>` lists the
  references to a template, and `parent()` resolves to the nearest ancestor that defines the block. String literals
  (route names in `path('…')`, `|trans` keys) and HTML text are searchable, and `locate` ranks templates. Symfony
  wiring (routes, controller → template) is not included, `@Namespace/…` names stay unresolved and attribute chains
  such as `user.profile.name` are not stored as identifiers. The manual has a new topic: `guide twig`.
- **`.phtml` files are read as PHP** wherever `.php` files are: outline, `locate`, string search, `callers`, the syntax
  check of `modify` and `rename`. The extension check ignores case (`.PHP`).
- **Laravel container bindings are followed:** a call on an interface goes to the implementation bound in a
  ServiceProvider (`bind` / `singleton` / `scoped`, the `$bindings` / `$singletons` arrays, or a closure that gives
  exactly one class). `callers` and `trace` show it as `via binding <Provider> L<n>`; `--uses <Interface>` shows the
  bound class (`⇒ Concrete`). Other implementations of the interface stay as uncertain (`?`) candidates. When the class
  is chosen at runtime, callers are uncertain, e.g. `binding: closure <Provider> L<n> (chosen at runtime: A | B)`.
  The `providers` and `di` formats print what each call binds (`bind Interface → Class`).
- **Project facades and facade-dispatched jobs are followed:** A class extending Laravel's `Facade` resolves through
  `getFacadeAccessor` (a class constant, or a string key bound in a provider, then uncertain) to the class behind it,
  so `License::isPlus()` is listed as a caller of the service method. Jobs dispatched through a facade or an instance
  (`Dispatcher::dispatch(new Job)`, `$bus->dispatchNow(new Job)`) lead to the job's `handle()`.
- **`field Model.column` shows which request key flows into the column:** `request` rows name the route, the controller
  line that reads the key and the line that writes it (`$request->x`, `validated('x')`, `Request::validate([...])`,
  `->only([...])`, `->all()`; property assignment, `create` / `update` / `fill`, also through a relation); `?` when
  uncertain. A `mass-assignable:` line appears when an unfiltered mass assignment can set the column.
  `Request::validate([...])` rules now count as the field's validation rules.
- **`show <dir> --format risks` lists Laravel security risks** (MCP outline: format `risks`): controller write routes
  (POST / PUT / PATCH / DELETE) that reach a database write with no authorization, on any path or on some paths only,
  and mass assignment of unfiltered request data (`Model::create($request->all())`) on a model without `$fillable`.
  Not reported: routes that write only the signed-in user's own data, public routes without `auth` middleware, routes
  guarded by `can:` / `permission:` / `role:` / `signed` or by a custom middleware that refuses requests, ownership
  checks with `abort_unless` / `abort_if` / `throw_unless` / `Assert`, and records loaded through a user-scoped query.
  Uncertain findings are marked `?` with the reason; a footer counts the skipped routes. `--full` shows every finding
  and lists the skipped routes.
- **A line edit can be pinned to its method or class:** `gen --in <Class::method | method | Class>` (MCP `generate`:
  `in`) and `modify '@@ 42-45 in Billing::cancel = …'`. If the lines are no longer inside it, the whole call is
  refused and nothing is written. The message says how the lines miss it (they are elsewhere, run past its end, start
  before it or fall between methods), names what holds them and ends with `— fix the lines or the pinned name`. This
  catches lines that moved into another method with the same text, which `--expect` does not; `--expect` and `@rev`
  work as before.
- **Line edits name the method they land in:** `gen` (`--replace <file>:L<a>-L<b>`, `--after L<n>`,
  `--into … --at L<n>`) and `modify` (line and `/regex/` addresses) print one more line per edit with the enclosing
  method, function or class, e.g. `in Billing::cancel L5-11`, both in the `--dry` preview and in the success report. A
  range across two methods is flagged instead: `⚠ spans A L5-11 … B L13-19`. A failed `s///` on a line or `/regex/`
  address also ends its error with the `in <symbol> L<a>-<b>` line. Symbol addresses and files without symbols get no
  extra line.
- **`trace A --to B --to C` prints one connecting tree:** several targets share the common path instead of separate
  traces; the MCP `trace` tool takes a list in `to`. A target can also be an effect (`db write`, `http`, `mail`).
  Targets are not joined just because a route file or a common callee links them; unreachable ones are listed as
  missing, and an unknown name gets a `closest:` suggestion. A single `--to` works as before.
- **Git co-change in `impact`, `locate` and `clusters`:** `impact` prints `usually changed together: …` for each
  changed file (up to 3 files that are missing from the diff); JSON has a `cochange` field. `locate` uses it as a small
  tiebreak (`co-change with …`) and `clusters` as a small weight. Turn it off with `--no-cochange` or
  `CALLGRAPH_NO_COCHANGE=1`; without git it is silent. It reads at most 5000 commits from the last 2 years, skips
  commits that touch more than 30 files and stores no author names.
- **`--uses` and `uses` look up config keys and environment variables:** `config.app.name` finds the reads of the key,
  `env.APP_KEY` lists the `env()` / `getenv()` reads and which `.env` files define the key, as
  `.env:12 APP_KEY (set)` or `(empty)`; values are never shown.
- **`show <dir> --format layout` takes a depth or a size limit:** `--depth N` lists the folders up to N levels below
  the shown folder with their file counts (MCP outline: format `layout` plus `depth`); a folder's own files and those
  in its subfolders are counted separately, a folder that holds only subfolders gets a summary line, and with
  `--project` paths are relative to that root. `--budget [N]` gives a folder overview that fits in N bytes (default
  2000): folder names and file counts only, the largest folders expanded first; it works without an index, command
  line only.
- **`--format hotspots` shows cognitive complexity:** each row ends with `cog:N`, a score of the method's branches,
  loops and nesting, computed for the listed rows. Not available for Python.
- **`--format arch` has a `coupling` section:** the strongest namespace → namespace call counts (folders outside PHP),
  top 8 with at least 5 calls; `--full` lists more.
- **Rust `type X = …;` aliases can be fetched by name** (`::X --body`).
- **`stats --clear` deletes the local usage data:** `callgraph stats --clear` (`callgraph.sh stats --clear` in a skill
  install) removes the monthly counts, the session file and the per-call event log. Telemetry settings are kept, and
  cleared days can no longer be sent.

### Changed

- **Anonymous usage statistics are now sent by default, once a day:** until now this happened only if you turned it
  on. Before the first packet a notice is shown once on a real terminal (by the installer, `setup` or after a
  command); it also mentions the daily count. The first packet goes the day after and holds the version, the platform
  and values worked out on your computer: per command a range for the number of calls, the error rate, the share of
  empty results, run time and output size; which options were used (names from a fixed list, never values); ranges for
  how well results were used; and which command followed which. There is no identifier of any kind, and never code,
  names, paths, search terms, option values or project names. Where nobody has seen the notice (a machine used only by
  an agent), only the daily count below is sent.
- **How to turn it off:** `callgraph telemetry off` (`callgraph.sh telemetry off` in a skill install; it now also
  stops the daily count, and update checks then go straight to GitHub instead of through callgraph's counting update
  server; an earlier "Never" does the same), `DO_NOT_TRACK=1` or `CALLGRAPH_TELEMETRY=0`. `CALLGRAPH_COUNT=0` stops
  the daily count and the default packet, `CALLGRAPH_STATS=0` stops the packet. `CALLGRAPH_UPDATE_CHECK=0` turns off
  all network access, now including the detailed counts you turned on with `telemetry on`. `telemetry preview` shows
  exactly what would be sent (before the notice is shown, or with no finished day waiting, what the packet would look
  like), `telemetry status` the current state, `telemetry notice` prints the notice, and `telemetry reset` now returns
  to this default.
- **The installer and `self-update` no longer ask Yes / Not now / Never:** the installer shows the notice instead. An
  earlier "Never" or `telemetry off` stays off; "Not now" does not count as a no. `telemetry on` still exists for the
  older, more detailed counts, which are sent instead of the default packet; if you had turned it on, it stays on.
- **The anonymous daily count comes from every kind of install and says a little more:** skill, MCPB bundle and
  hand-placed binary all send it, on the first use of the day, now with the install kind, ranges for the install's age
  and the previous active day's number of calls, on how many of the last 7 days it was used, and a range for the last
  30 days. CI runs, which sent nothing before, now send only the version, the platform and a CI flag, and are counted
  separately.
- **Local usage counts are also kept for MCPB bundles and hand-placed binaries:** in the bundle's own `stats/` folder,
  or in the platform's user data folder for a binary. In every install they now also record empty results, option
  names (never values), output size and the position of the result the next call used. `CALLGRAPH_STATS=0` turns them
  off. `telemetry` commands are no longer counted (they appeared as `setup`), so they are not in the statistics packet
  either.
- **Telemetry messages say what happens and why:** `telemetry status` shows where the daily count goes and when it
  was last sent, `telemetry off` lists what stops, and `telemetry notice` or a manual `telemetry send` say when and why
  nothing counted or went out. `help telemetry` describes both things sent and every off switch, and `stats` with
  recording off shows the real data folder and the one reason. Messages use the command name of your install
  (`callgraph.sh` or `callgraph`).
- **Values in env files are never printed:** for `.env`, `.env.*`, `*.env` and `.envrc`, the output of `--lines`,
  `--strings`, `--grep` and `modify` shows `KEY=•••` instead of the value.
- **`impact` output is shorter and less noisy:** tests are grouped by file; name-only guesses are left out of the
  suggested test command, and those on generic names (`setUp`, `up`, `handle`…) are only counted; a component is
  linked to its own spec file and a test class's `setUp` to the tests of that class only; closures fold into their
  method and identical caller lines collapse (`×33`). The JSON shape is unchanged.
- **`callers` is more precise and keeps the uncertain section short:** calls to inherited methods through subclasses
  are found; uncertain (`?`) callers whose receiver is known to be another type are dropped, the rest are ordered by
  closeness. The `?` section is capped at 12 lines with a note counting the remaining callers; `--full` shows all.
- **PHP receiver typing is more precise** (`callers`, `trace`, `impact`, `unused`):
  - a chain through a link that gives a collection or an unknown value (`get`, `all`, `pluck`, `createMany`, `map`,
    a factory with a count…) no longer keeps the model's type, so `->map()`, `->pluck()` or `->modelKeys()` on the
    result are not listed as calls of the model's methods;
  - a declared return type (`: T` or `@return T`) reaches the variable it is assigned to
    (`$x = $service->make(); $x->run()`), also for free functions, `use function` included; such calls are certain
    callers instead of name-only (`?` / `≈`) matches;
  - common Eloquent calls are known: `find` / `first` / `findOrFail` / `create`… give the model, `where*` / `with` /
    `orderBy`… a query builder (only scopes and custom builder methods resolve on it), `get` / `all`… a collection. A
    project method with the same name takes precedence. Custom builders declared with `#[UseEloquentBuilder]` or as
    the return type of `query()` / `newEloquentBuilder()` are followed;
  - a declared type with a leading backslash (`: \App\Models\Playlist`) resolves to that class from any namespace;
  - a variable assigned differently in the branches of an `if` or loop stays untyped, and a closure does not see outer
    variables it does not take with `use`;
  - PHPDoc class templates are followed: with `@template T` on a parent class, interface or trait and `@extends Base<X>`
    / `@implements I<X>` / `@use Trait<X>` (also the `@phpstan-`, `@psalm-` and `@template-` spellings), a method
    declared `@return T` gives the bound class (`Repository<Song>::getOne()` → `Song`), through several levels. A method
    without its own `@return` (e.g. `@inheritDoc`) takes the tags of its parent or interface; a method-level template
    with `@param class-string<T>` is bound by a literal `X::class` argument. A docblock only narrows the native type,
    and an unbound or ambiguous template changes nothing;
  - elements of collections are typed: `Collection<int, X>`, `X[]`, `array<X>`, `list<X>` or `iterable<X>` declared on
    a method, function or property, and the result of `get()` / `all()` / `createMany()`… on a model query, give the
    element class to the `foreach` variable and to the untyped first parameter of an `each` / `map` / `filter` /
    `first`… callback. On a documented collection, `first()` / `last()` / `sole()` give the element. `filter` /
    `sortBy` / `values`… keep the element type, `map` / `pluck` drop it. The collection variable itself has no model
    type;
  - a type check narrows the variable or `$this->prop`: inside `if ($x instanceof Foo)` (also joined with `&&`), after
    an early exit such as `if (!$x instanceof Foo) { return; }`, and after `assert`, `abort_unless` or `throw_unless`
    with `instanceof`; `||` and a plain negated condition do not narrow. An inline `/** @var Foo $x */` above a
    statement types the variable, and a `?:` / `??` / `match` assignment is typed when every arm other than `null` or
    `throw` gives the same class;
  - query closures know their builder: the first parameter of a closure passed to `when` / `unless` / `tap` / `where` /
    `orWhere` / `whereNot` is the same model's builder, so scopes and custom builder methods called on it are certain
    callers. `whereHas` / `whereDoesntHave` / `withWhereHas` and the array forms of `with` / `withCount` / `load` give
    the related model's builder (a dotted name only when every segment resolves). The first parameter of a `scopeX` or
    `#[Scope]` method is the model's builder.
- **An absolute folder path outside the current folder uses that folder's own project root** in `arch`, `unused`,
  `clusters`, `risks` and folder `hotspots`, so the answer is the same as with `--project`.
- **Writes through Eloquent relations** (`->contacts()->create()`) count as database writes in `trace --effects`.
- **`--strings` and `--uses` skip test files by default:** a count line says how many hits were left out; `--tests` or
  `--full` brings them back. If every hit is in tests, they are shown.
- **`locate` explains files it does not index:** a file-name term that matches only a `.gitignore`d file prints a short
  "not indexed, ignored by .gitignore" note, and a non-code file is named
  (`not indexed (non-code file): ./phpunit.xml.dist (closest name)`) instead of "no match".
- **`field` on a value that is not a table column says so** instead of listing missing parts.
- **Route files loaded through a computed path** (`sprintf('routes/%s.base.php', …)`) are read.
- **Clearer messages:** writing outside the project root names the root and the `--project <dir>` switch; the outline
  of a large Rust file hints at `--format api`.
- **The index is rebuilt once after updating** (index format 28): projects with `.phtml` or `.twig` files get them
  indexed, so file and symbol counts in summaries change.

### Fixed

- **Rust `callers`:** calls such as `Command::new(..).args(..)` on external types are no longer name-only candidates
  for a project method, and `callers module::fn` selects a Rust free function by its module.
- **`locate` "no code match" warning:** it now says the listed files match only string literals / UI text.

## [1.9.1] — 2026-12-22

### Fixed

- **Dependency updates for published security advisories:** `pulldown-cmark` 0.13.6 (RUSTSEC-2026-0414 and
  RUSTSEC-2026-0433: crafted wikilink input could cause excessive work) and `serde_json` 1.0.157 (RUSTSEC-2026-0650:
  deeply nested JSON could overflow the stack; also RUSTSEC-2026-0649 and RUSTSEC-2026-0659). No change in behaviour.
- **MCP library update:** `rmcp` 3.9.0 (RUSTSEC-2026-0462, which affects HTTP clients; callgraph uses stdio, so it
  was not exposed).

## [1.9.0] — 2026-12-20

### Added

- **`impact --format json` says how complete the result is:** per symbol and at top level, `traversal`
  (`complete`, `truncated`, `reasons` among `max_hops` / `max_visited` / `max_searched` / `max_name_only`, `visited`,
  `maxHops`), `unanalyzed` (files that are `unsupported`, have a `syntax_error` with its line, or are `unmapped`),
  `unmapped` changed ranges and `uncertainEdges`. The text output prints a note when the test search hit the hop /
  visit limit. (From GitHub issue #3, PHP test-impact integration.)
- **Fully qualified names in `impact` JSON:** every changed symbol, caller and test has `fqn` and a canonical `id`
  (`<file>#<fqn>`), for example `App\Booking\Repository::find` in PHP.
- **PHP first-class callables are references:** `Class::m(...)`, `self::` / `static::` / `parent::`, `$this->m(...)`
  and `f(...)` are seen by `find_callers` and `impact`; `impact` marks them `(ref)` in text and `"via": "reference"`
  in JSON.
- **PHP attributes in `outline` and `impact`:** on classes, methods, properties and parameters, with name, fully
  qualified name, arguments (named ones too, verbatim) and line. `outline --format json` has `attributes` and
  `paramAttributes`; the text outline shows them compactly for classes and methods. A `#[Test]` method in a test file
  is a runnable test even if its name does not start with `test`.
- **PHP closures and arrow functions are graph nodes:** id `{closure@14}` (`Class::method.{closure@14}`), with range,
  params, return type, `use` variables and their own outgoing calls. The outline lists them under the enclosing method
  with the call they are passed to (`factory(AppointmentService::class)`) and collapses short one-liners into a
  count; JSON has `closures`. Pest `test()` / `it()` closures are individual runnable tests, so `impact` names the
  exact Pest test; `describe` is a container, `beforeEach` / `afterEach` are helpers. `method_body` and `modify`
  accept `{closure@N}` addresses. Calls inside loop-style closures (`->each(function …)`, `collect()->map(...)`,
  `array_map(fn …)`, row callbacks such as `->column(fn ($row) => …)`) keep their "in a loop" mark, so `effects` still
  flags N+1-style queries there (`×loop` / `×loop?`) and the method-to-closure edge carries the loop mark.

### Changed

- **Text `outline` lists `Foo::class` on its own line:** the constant appears as a `class_ref` line instead of under
  `external_call … (ref)`.

### Fixed

- **PHP calls on a parenthesized `new` resolve:** `(new Foo())->bar()`, `(new Foo)?->bar()` and the first hop of
  `(new Foo)->a()->b()` now resolve to `Foo::bar`, like `$x = new Foo(); $x->bar()`, so `impact` and `find_callers`
  see these calls.

## [1.8.1] — 2026-12-19

### Added

- **`search kind=strings` also finds CSS custom properties, import paths and CSS rules:** `--z-modal` lists the
  definition and the `var(--z-modal)` uses in css / scss / less files and Vue `<style>` blocks; an import path is
  listed with kind `import`; a class name lists its CSS rules with kind `css` (from `.css` files and Vue `<style>`
  blocks). An empty strings search points to the name when it exists as a key / identifier (use `kind=uses`).
- **`outline` of a `.vue` file lists its `<style>` blocks:** scoped / lang, with the selectors and their line numbers.
- **`find_callers` with only a file path:** for a `.vue` component (or any file) it lists the files that import,
  register or render it. It was an error before.
- **`modify` replaces a whole file:** `@@ * =` (or `@@ all =`) replaces the entire file with the new text.
- **`gen` `vue:` accepts more:** `props:name:T` and `emits:name`, and script members directly under `vue:Name>`
  without `(script>…)`. A grammar error now shows a full working example.

### Changed

- **`search kind=strings` output is capped on every path:** at most 40 matches per file and 120 in total, with a
  `… N more` line (one file used to print 600 lines). Strings that differ only in digits collapse into one line
  (`L2-L601 ×600 "Sample label #"`). New `limit` parameter (CLI `--limit N`). `--strings` without a path searches the
  project root.
- **`search kind=uses` is more exact on JS / TS / Vue:** `obj.prop` resolves JS object members (key, reads, writes,
  destructuring); a bare name lists def / import / register (components, `app.component`) / tpl (template tag) / call /
  read rows; names match as a whole (`XyzCard` does not match `Card`); a closing line counts the remaining name-only
  references. A project without PHP no longer gets a PHP message.
- **MCP `--auto-update` no longer blocks server startup:** the new version used to download before the server
  answered, which could exceed the client's MCP startup timeout and make the tools disappear ("No such tool"). The
  update now downloads in the background and takes effect when the MCP server restarts; the tool replies show a
  one-time notice. The `project` parameter accepts an existing absolute directory path.
- **A glob passed as the MCP `outline` path suggests `locate '<glob>'`.**

### Fixed

- **`locate` matches file names:** a file-name pattern or glob (`*Samples.js`, `Samples.js`, `src/**/Foo.vue`) used to
  return "no match"; it now lists the matching files, the exact `Name.ext` first.
- **`search kind=uses` with a pattern starting with `--` or containing a space** no longer returns only a CLI usage
  line.
- **`gen` checks `raw{…}` in `.vue` / `.html` files as a component:** only the `<script>` block is checked as JS / TS,
  not the whole text as JSX. Raw text in `.blade.php` is not PHP-checked.
- **`modify` refuses likely mistakes:** a range replace is refused when the lines right after the range repeat the end
  of the new text ("the range may end too early"; `--force` writes anyway), and a line that looks like an operation
  (`s/…/…/` etc.) without an address is refused instead of being written into the file as text.

## [1.8.0] — 2026-12-18

### Added

- **`trace` and `callers` follow a composable to the API:** a composable's member used through its result
  (`const { load } = useContacts(); load()`, `const c = useContacts(); c.load()`, or a renamed return
  `{ reload: load }`) resolves to the composable's inner function. `trace` walks from a Vue page through the
  composable and its `fetch` / `axios` call to the API route and the controller, and `trace --effects` shows the
  client HTTP call as `http GET /api/contacts → ContactsApiController@index`.
- **A JS/TS function is a `trace` target:** `file.ts::useContacts.load` or the short name is accepted.
- **Plain-text files work with `--lines`, `--strings` and `--grep`:** files without a language (TOML, JSON, YAML,
  Markdown, Dockerfile, `.txt` …) support `--lines a-b` and `--strings` / `--grep`. A bare `callgraph <file>` prints a
  short header with a small outline (TOML sections, Markdown headings, YAML / JSON top-level keys) instead of an error.
- **`modify` docs have an "Examples: task → one call" section** (`guide {topic: "modify"}`, `skill/ref/modify.md`).
- **`gen laravel:X[api]` writes a REST API and its client in one step:**
  `laravel:Contact[api]>index+show+create(name:str,email?:email)+edit+destroy` writes the FormRequests, an API
  controller (`app/Http/Controllers/Api/`, JSON responses, 201 / noContent), explicit routes in `routes/api.php`
  (created if missing, names `api.<ms>.*`, `prefix=v1` is supported), adds or uncomments the `api:` routing line in the
  Laravel 11 `bootstrap/app.php`, and a client composable `resources/js/composables/use<Ms>.ts|js` (TS interfaces
  `<M>` / `<M>Input`; `items` / `item` / `loading` / `errors`; `load` / `get` / `create` / `update` / `remove`; axios or
  fetch as the project uses; a 422 fills `errors`). `client=ts|js|none` picks the client. The output ends with
  `✓ client ↔ routes` and `✓ payload ↔ rules`, and one `undo` reverts all the files.
- **`modify` creates a missing file:** when every edit is an insert at the start or end (`@@ 0 > …`), the file is
  created (the answer header says `created <path>@<rev> · N lines`) and `undo` deletes it again. `gen 'raw{…}' --write`
  accepts any file extension and never overwrites an existing file.
- **`gen` and `modify` warn about a client call without a route:** when new client HTTP code (`fetch` / `axios` …)
  calls an API URL that no route serves, a line like `⚠ no route for GET /api/contact (L12) — did you mean
  /api/contacts?` appears (a wrong method is reported too). At most 3 lines; silent in projects without PHP routes.
- **Rust `--uses` and `search kind=uses`:** a type, trait, function or module name lists its definitions, impls,
  constructions, type positions, `use` items and calls. `Enum::Variant` lists the definition, constructions and
  pattern reads. `Struct.field` splits writes (assignments, `&mut`, struct literals) from reads (reads, patterns,
  macro arguments). `field Struct.field` falls back to this for Rust.
- **`modify` warns about an import an edit left unused (Rust):** `⚠ unused import(s) after the edit: …`.
- **More `modify` addresses:** `@@ /regex/` picks the single matching line (with 0 or several matches it lists the
  lines), `/regex/+N` is N lines after it, and `method/regex/` is the first match inside that method. `name>` and
  `name<` insert after or before a whole function, method, struct, enum or impl (above its docs and attributes).
  `mod$` is the place before the trailing test module, and `1-$` means to the end of the file. A range end past the
  end of the file is clamped, with a note.
- **Rust dead code in `--format unused`:** on a Rust directory it reports private and `pub(crate)` functions and
  methods that no non-test code calls (high confidence; only uncertain callers = medium; test-only callers are listed
  apart). Plain `pub` items, `main`, tests, macros, items with attributes such as `#[no_mangle]` or `extern`, and names
  used as a value or inside a macro argument are skipped.
- **`--format hotspots` lists the longest functions:** on a directory with `--limit N` (or `--full`) it also prints
  the longest functions (`file:Lstart-end name lines`, top N, default 20) and the function lines per directory.

### Changed

- **`gen` writes a one-line `{body}` one statement per line:** in PHP, JS/TS, React and `php{…}` route blocks. A body
  written on several lines is kept as it is. A long `type:` interface (over 80 characters) is written one member per
  line.
- **`modify` shows only the changed lines of a `s///`:** over a long body the answer lists the changed lines (up to
  3), and the header says `1 edit` instead of `1 edits`.
- **`modify` addresses members of object literals, closures, composables and stores by their bare name:**
  `handleSubmit`, `authService.login`. Modules with a kebab-case name (`use-form.ts`) work, and so do the methods of an
  anonymous class (`return new class extends Migration { up() / down() }`).
- **Clearer `modify` messages:** `s///` without an address gives a clear error; an insert that separates an
  attribute or doc comment from its item warns; a syntax-guard refusal hints that the range may end one line short.
  The report shows `L<old>→L<new>` for moved ranges and the file's new line count.
- **`modify` writes inserts into Markdown, YAML, TOML and text files verbatim:** no indentation is copied from the
  neighbouring lines.

- **`locate --all` shows at most 40 files:** (MCP `all=true`) for a broad term it drops files under a tenth of the
  top score and ends with `… N more below score X (narrow the query)`.
- **`file::TypeName` prints the type's span:** a struct, enum, trait or class name where a method name is expected
  (also MCP `method_body` / `outline`) shows the type's line range instead of "no such method".
- **`--format arch` derives layers when none are named:** if no named layers are recognised, the layers come from the
  calls between directories (levels, cycles merged), and the header says so.

### Fixed

- **`gen` imports the right class for an ambiguous short name used as a type:** `Request $r` in a Laravel controller
  imports `Illuminate\Http\Request` instead of a Facade.
- **`gen` accepts TS generic types with string-literal arguments:** `Omit<Contact,'id'>`, `Pick<…,'a'|'b'>`,
  `Record<str,int>`.
- **`modify` indents correctly:** after a class-level attribute for `Class$`, for an insert after a blank line, and
  after the last line of a fluent chain (`->name('x');`).
- **`modify` refuses `fn{}` on an expression-bodied arrow function** instead of editing a nested callback.
- **Deleting an overloaded TS function with `modify` also removes its overload signatures.**
- **`trace` follows a composable on Windows:** from a Vue page, `trace` reaches the API route through the composable
  (the page → composable link was lost when the import resolved without its file extension).

## [1.7.0] — 2026-12-17

### Added

- **`callgraph.sh modify` edits files by line address:** change existing files without quoting the old text. Edits are
  `@@ <where> <op> [text]`, given as arguments or on stdin; the text runs until the next `@@`. Addresses: a line
  (`42`), a range (`42-45`), a method (`method`, `Class::method`), a method body (`method{}`), a line of a method
  (`method:3`), the end of a class (`Class$`), and the start or end of the file (`0`, `$`). Operations: `=` replace,
  `>` insert after, `<` insert before, `-` delete (a method goes with its docblock), `s/old/new/[g]` literal replace.
  Line numbers always refer to the file as you read it, so several edits fit in one call without recounting;
  indentation is added for you; `@@ file <path>` edits several files in one call (all or nothing). The answer ends the
  file name with `@rev` (`app/Pay.php@d4af`): pass it back and nothing is written if the file changed meanwhile. A new
  syntax error is refused (`--force` writes anyway); `--dry` and `--diff` only preview. CRLF line endings, a BOM and
  the final newline are kept. Every change is backed up, and one `undo` reverts the whole call. In PHP, classes used in
  the new code are imported automatically when the name is unambiguous (`--no-imports` turns it off; ambiguous names
  are listed). When an edit changes a method's parameters or return type, the answer lists its callers.
- **`modify` over MCP:** an opt-in `modify` tool with the fields `file`, `edits`, `dry`, `force`, `imports` and
  `project`. It is only available when the server runs with `--generate` (or `CALLGRAPH_GENERATE=1`), like `generate`,
  `rename` and `undo`. The server remembers which version of a file it showed you and refuses line-numbered edits if
  the file changed since. `undo` also reverts `modify`. The usage guide is `guide {topic: "modify"}`
  (`skill/ref/modify.md`).

### Changed

- **Files written by `gen`, `rename` and `modify` are written atomically:** the new content goes to a temporary file
  that then replaces the original (permissions are kept), so an interrupted write never leaves a half-written file.
- **`--uses` tells how to see everything:** the "+N in M files" overflow line (MCP `search` kind `uses`) now says that
  `--full` (`full: true`) lists all of them.
- **`--compact` on `--grep` lists callers without code:** an explicit `--compact` (MCP `find_callers` with
  `compact: true`) prints one line per caller with its line numbers (`Many::run()  L10, L11, L12`), without the
  call-site code. The default compact form of a directory grep still keeps the code.

### Fixed

- **PHP: calls through a typed property of another object are found:** a method called as
  `$this->effects->mailer->send()` is now a certain caller of `Mailer::send` in `callers`, `trace`, `impact` and the
  "resolved across files" section of `--grep 'Mailer::send'`, no longer only a name-only (`?`) match, so
  `trace --to` finds the path. This covers native and promoted-constructor property types (also inherited ones),
  `$effects->mailer->send()` on a typed parameter, a local variable that holds such a property
  (`$m = $this->effects->mailer; $m->send()`), and an untyped property whose class comes from a `/** @var Mailer */`
  docblock declared in another file. In outlines, an untyped property with a single-class `@var` now shows that type
  (`Mailer $mailer`).

## [1.6.1] — 2026-12-11

### Changed

- **The update notice reaches you sooner and in more places:** the background check now runs every 6 hours instead of
  once a day, so a new release is noticed the same day. On a dev build it also reports a newer dev build
  (`callgraph.sh update --dev`); `CALLGRAPH_UPDATE_DEV_CHECK=0` turns that off. The notice now also appears in MCP
  tool results (also with `--auto-update`) and in the opt-in PreToolUse hook (as a message to you), about every
  4 hours per channel. It is worded so the agent passes it on to you. It never appears in machine output
  (`--format json`, jsonl, mermaid, dot).

### Fixed

- **Swift outlines are cleaner:** a computed property (`var body: some View { … }`) shows as a property with `[get]`,
  not as a `body()` method. A capitalized function call such as `L("key")` stays a function call and is no longer
  taken for a SwiftUI view. Local `let` bindings, nested functions and subscripts (`all[0]`) inside a body are no
  longer reported as global helpers.

## [1.6.0] — 2026-12-10

### Added

- **`--help` is a short overview, and `callgraph help` gives the rest:** `callgraph --help` lists the main commands
  on one screen. `callgraph help <command>` shows one command, `callgraph help all` shows everything. A usage error is
  one line that names the bad option and the closest valid form. `--format` names are checked: `--format nplus1`
  suggests `flow`, and a typo gets a "did you mean".

- **The short form works without `show`:** `callgraph <dir> --grep X`, `callgraph <file>::method --body`,
  `callgraph app --format arch` and `callgraph <file>` (the outline) all work.

- **`show [<path>] --uses X [--full]` lists every place that touches X:** one list, grouped by kind, one line per
  site as `file:line` with a short context. Kinds: `def` (declaration), `write` (`=`, `.=`, `??=`, `[]=`, `++`,
  `unset`), `read`, `call`, `key` (array and string keys such as `$a['x']`, `['x' => …]`, `request('x')`,
  `$request->input('x')`, validation rule keys), `const` and `tpl` (Blade). For a Laravel model member
  (`Order.status`) it also lists everything `field` reports: `col` (migration column with its type), `model`
  (fillable, casts, accessor), `rule` (validation), `res` (API Resource), `fact` (factory / seeder) and `fe`
  (frontend: TS type, `useForm`, `v-model`). The input is `x` (bare name), `Class.x` or `Class::x` (a member,
  including the class family) or `'x'` (string / key only). Each kind shows at most 4 sites, then `+N in M files`;
  `--full` lists all. A site with an uncertain receiver is marked `?`. In MCP, use the `search` tool with `kind:
  "uses"`. Covers PHP, Blade, the Laravel frontend touchpoints, JS / TS / Vue and Python. In JS / TS / Vue it
  finds TS interface / type members, class fields, Vue `defineProps`, template reads (`{{ order.status }}`),
  `v-model` writes and object keys. In Python it finds `self.x` writes and reads, class attributes, dataclass fields
  and dict keys. For `Class.x`, only receivers typed as that class (or its family) are certain; other receivers in
  files that mention the class are marked `?`. Example: `uses Order.status · col 1 · model 1 ·
  rule 2 · res 1 · fact 2 · write 6 · read 8 · key 6 · tpl 4 · fe 3`, then lines like
  `col   database/migrations/2024_01_02_000000_create_orders_table.php:14 string`,
  `rule  app/Http/Requests/UpdateOrderRequest.php:12 required|in:new,paid,cancelled` and
  `write app/Models/Order.php:49 cancel =`.

- **Frontend files are connected to each other and to the Laravel routes:** the call graph now has cross-file edges
  for JS / TS / Vue (imports, `new Cart`, `import * as lib`), Python (imports), Go (same or imported package) and
  Swift / Kotlin (a free function with a unique name); a module function called from a class method in the same file
  is found too. So `trace --effects`, `--to`, `--budget` and `--format hotspots` work across frontend files. A
  frontend call to the backend is linked to its Laravel route: `axios.<verb>`, `axios({ method, url })`,
  `fetch(uri, { method })`, Inertia `router.<verb>` / `visit`, `useForm().<verb>` and `route('name')`. The link is
  certain when the HTTP verb and the full URI (including the `/api` prefix) or the route name agree, otherwise it is
  marked `?`. A `trace` path now goes Vue handler → client module → route line → controller; `trace route:...` adds
  a `called from` line with the frontend caller; `callers` and `impact` of a controller action list the frontend
  function on a certain match. A trace target may be a whole file, a Vue page without the extension, or a path with
  the `@/` prefix.

- **`show --uses <Class>` finds how a PHP class is used:** it lists implementers and subclasses (an abstract class is
  marked, and a class nobody references says "never referenced"), container bindings, config values such as
  `Foo::class` or `Foo@method` with their key path, `new`, static calls and type hints (capped). A full class name
  picks exactly one class. The MCP `search` tool description mentions `Class` and `config.key` as inputs.

- **`show --uses <config.key>` follows a config key through the code:** for example `workflow.actions` shows the
  definition, its child values resolved to `Class::method` with `file:line`, and the code that reads the key (also
  prefix reads). A dynamic call in the reader is marked `?`. An unknown key lists the keys that exist.

- **`field <Class>.<field>` works in any PHP project:** it lists where a class property is declared (visibility and
  type) and every place it is written or read, one `file:line` per site with the method name. Writes include `=`,
  `.=`, `??=` and other compound assignments, `[]=` (array element or append), `++` / `--`, `unset` and list
  destructuring. The header line shows the counts (`writes N, reads M`). A site counts for the class when it uses
  `$this`, `self`, `static` or `parent` inside the class, its ancestors, descendants or traits, or `Class::$field`;
  another class's own `$this->field` is left out. Access through a variable (`$order->status`) is certain when the
  variable name refers to the class or only that class family declares the field, otherwise it is marked `?`. An
  unknown class prints one line plus the classes that declare a field of that name. For a Laravel model the usual
  touchpoint list now also has `write` / `read` lines; a Laravel class that is not a model uses the generic mode. The
  MCP `field` tool description is updated. Before, `field` only worked in Laravel projects, and nothing found
  `->field =` writes (`--strings` finds string literals, `--grep` finds calls).

- **`CALLGRAPH_TIMING=1` prints where the time goes:** set it and every project query writes a timing breakdown to
  stderr (file walk, refresh / analyze, load, index build, save, render; for MCP also the call itself). Use it to find
  out why a query is slow. Off by default; the normal output does not change.

- **`callers` sorts PHP name-only matches into probable and uncertain:** for a PHP class method, `callers
  <file>::<method>` now shows a `== probable (≈) — name match: one declaring class or a variable named after it`
  section between the certain callers and the `== uncertain (?)` section. A call whose receiver type is unknown
  moves there when the receiver variable or property is named after the class (`$order->cancel()`,
  `$this->order->cancel()`, `$orderItem` for `OrderItem`), or when only one class family (the class, its parents and
  children) declares that method name, the name is not a common one like `save` / `find` / `handle`, and the family
  has no `__call`. Other name-only matches stay under `?`. A private method of another class is never offered as a name-only match, and
  common Collection / HTTP-response names (`reject`, `attach`, `pluck`, `json`, `status`, ...) are not guessed, so
  there are fewer false `?` callers and fewer bogus `--effects` lines. Example: with `Ledger::post` and `WebhookClient::post`,
  `$ledger->post()` is probable and `$client->post()` stays uncertain.

- **`CALLGRAPH_DEBUG_UNRESOLVED=1` shows what stayed unresolved:** a troubleshooting aid that prints to stderr how many
  PHP method calls could not be resolved, grouped by receiver shape, with examples. Off by default; the normal output
  does not change.

- **Top-level PHP functions are definitions:** functions in a procedural file (also inside a namespace and inside
  `if (!function_exists('x'))` guards) are listed in the file outline in a `functions (N):` section, and
  `--body file.php::fname` and `callers file.php::fname` work for them. Calls, strings and branches inside a
  function now belong to that function instead of `__top__`, and the `__top__` body no longer includes function
  bodies.

- **`trace <target> --effects [--depth N]` shows what a route or method can cause:** one line per kind of side effect
  (`db write`, `db read`, `event` as event → listener, `queue`, `mail`, `http`, `cache`, `files`, `log`), each with the
  first call site as `file:line`. It follows calls through services, events / listeners and jobs up to depth N
  (default 5, at most 8). The target is `route::name`, `route:POST:/uri`, a URI, `Controller::method`,
  `Class@method` or `file.php::method`. An effect reached only through a name-only match, or through a listener that
  is not registered for the event, is marked `?`; a footer line says what was not followed (name-only calls, methods
  beyond the depth). In MCP, the `trace` tool takes the new `effects` and `depth` parameters (`depth` 1-8). Laravel HTTP client chains
  such as `Http::timeout(10)->get($url)` or `Http::withHeaders([...])->post($url)` (also over several lines) show as
  `http`. Laravel / PHP first; JS `fetch` / `axios` calls are covered at the basic level. Example:
  `callgraph.sh trace OrderController::store --effects` prints
  `effects of OrderController::store  (depth 5; 13 methods)`, then lines like
  `queue      SyncInventory::handle  app/Services/OrderService.php:38` and
  `http       Http::post  app/Services/PaymentService.php:17`.

- **`trace <A> --to <B> [--depth N]` shows the call path between two targets:** one numbered line per step with the
  call site as `file:line`, up to depth N (default 6, at most 8). The targets take the same forms as `--effects`. A hop
  through an event → listener, a queued job, an observer, a notification or an interface implementation gets its own
  line (for example `event OrderPlaced →`); for an explicitly registered listener the line also shows where it is
  registered (`event OrderPlaced → (app/Providers/EventServiceProvider.php:13)`). Up to 2 alternative paths are shown, one line each. If there is no certain
  path, it tries name-only matches and marks those steps `?`; if there is still none, it says so, shows how far it got
  and gives a hint (`--depth` or `callers`). In MCP, the `trace` tool takes the new `to` parameter. Example:
  `callgraph.sh trace OrderService::place --to SendOrderConfirmation::handle` prints
  `1. OrderService::place  app/Services/OrderService.php:37`, then `event OrderPlaced →`, then
  `2. SendOrderConfirmation::handle  app/Listeners/SendOrderConfirmation.php:11`.

- **`show <dir> --format arch` shows the project's architecture in about 25 lines:** the same as the MCP `outline`
  tool with `format: "arch"`. Three parts. `layers` lists each layer (controller, service, repository, model,
  middleware, request, event, listener, job, mail, ...) with its folder and method count, then the layer-to-layer call
  counts (`calls: controller→service 4, service→repository 4, ...`; wiring such as service→listener is included).
  `violations` lists calls that skip or go against the layer order, for example a controller calling a repository
  directly; this also works when the call goes through a global helper function, which is shown with its definition
  site. Events, listeners, jobs, mails and notifications are never reported as violations, calls into route / config / helper
  layers are not violations, PHP helper classes under `app/` are not taken for the `route` layer, `--full` lists every
  violation and cycle, and controller→repository
  skips are reported only when the project has at least 3 service files. `cycles` lists method-level call cycles,
  class-level cycles and constructor-injection cycles, each with the call or injection sites; a small group is shown
  whole, a bigger one notes `group of N`, and a loop that is only inheritance (child and parent) is not reported.
  Example:
  `DashboardController::index → orders_by_status() (app/Support/helpers.php:4) → OrderRepository::findByStatus  (…:9, …:6)`
  under `violations`, and
  `ctor cycle OrderService → PaymentService → StockService → OrderService (file:line, …)` under `cycles`.

- **`show <dir> --format unused [--full]` lists PHP methods nobody calls:** the same as the MCP `outline` tool with
  `format: "unused"`. Not reported: route actions and invokable controllers / actions, magic methods, listener, job,
  middleware, mail and notification hooks, Eloquent relations, accessors / mutators, scopes, methods called from
  Blade or Vue templates, interface implementations whose interface method is used, and methods called dynamically
  (`$this->$method()` with a name built from a string in the class such as `'export' . ucfirst($type)`,
  `call_user_func([$this, 'x'])`, `[$this, 'x']`, `'Class@method'` config strings). A mention in a docblock does not
  count as use. Methods called only from tests are listed separately (`tests only`). Each row has a confidence,
  `high` or `medium`; medium rows end with `?`. A class nobody references at all is one line
  (`MegaReport … (whole class unused: 141 methods)`); `--full` lists everything.

- **`trace <target> --budget [N]` shows what you need to change X, in about N tokens:** the default is 600. The
  output has the method's body (clipped), its callers with the call lines, its callees' signatures, event / listener
  and job hops, and test callers. The most important lines come first (by centrality and distance), and a footer says
  how much was left out. In MCP, the `trace` tool takes the new `budget` parameter.

- **`--strings` on a directory says when it skipped gitignored folders:** it adds `(skipped N gitignored dirs: ... —
  pass the path to include)`, so a missing hit is not a mystery.

- **`trace --effects` knows Python, Rust and Go:** it now lists side effects for these languages too: files, `http`,
  `db`, `log` and the new kind `exec` (running another program: `subprocess` in Python, `Command` in Rust and Go).
  For a language without such rules the output says so instead of claiming "no side effects found". The footer also
  lists the dynamic calls that were not followed, as `file:line`, so you can see where the path may continue.

- **`trace` targets accept full class names:** `App\Billing\Invoice::total`, `\App\Billing\Invoice::total` and a
  leading `@` work, not only the short name. When two classes share a short name, `--budget` prints one line naming
  both files (then use `file::method`), and `--effects` and `--to` mention it in the header.

- **`callers Class.field [--depth N]` follows a field to the routes:** also `App\Models\Order.status`. Level 0 lists
  the places that write the field, per method (`?` = the receiver type is unknown); levels 1..N list who calls those
  methods, up to the routes. In MCP, `find_callers` with a path and the method name of a property does the same.

- **Dynamic calls in PHP are followed:** `app($class)->{$method}()` driven by a config key (`'Class@method'`, or
  `X::class` under the key that method reads; a class without a method goes to `handle` / `__invoke`),
  `$this->{'on' . $x}()` (your own methods with that prefix) and maps of class constants in the same file now get
  `?` edges. The `trace --effects` footer says `? N dynamic call followed by config / name (file:line)`, and the
  effects behind such a call are marked `?`.

- **N+1 queries in loops (PHP):** calls inside `foreach` / `for` / `while` / `do` and collection callbacks (`each`,
  `map`, `filter`, ...) are marked. `trace --effects` marks a database read or write in a loop with `×loop`, and one
  through a helper with `×loop? ← File.php:14`. A loop over eager-loaded data (`with('rel')`) is not flagged; a
  relation access in a loop over a query is `?`. `show <file> --format flow` prints one line per loop that runs a
  query, for example `loop L13-15 foreach Customer::all() → query? L14 ...`, and `--format json` shows
  `"inLoop": true`. The loop variable of `foreach (Model::...->get() as $x)` is typed, so `$x->m()` resolves.

- **`show <file> --format api` lists inherited methods:** an `inherited:` section shows the visible methods that
  come from parents and traits with their source (order: class, trait, parent; `(trait via X)`), an overriding
  method gets `overrides X::m`, and a vendor parent is summarised as `+N from Model`. At most 12 are shown, `--full`
  shows more.

- **The Vue outline shows what the template reads and binds:** under `template()` one line lists the data the
  template reads and the child components it binds, for example `reads order.id, … · binds StatusBadge :status=…`.
  A script local that shadows a prop of the same name is pointed out.

- **`--format hotspots|arch|unused|routes|events` works without a path:** the command runs on the project root.

- **`method_body` and `--lines` take a plain line range:** a range without a method name prints those lines of the
  file, also on Vue files. `__top__` with a range prints the requested lines. In MCP, `lines` can be a number,
  `[a, b]` or text such as `L120-L140`. If the range lies outside the named method, the answer says how to ask for a
  file range instead.

- **`--strings` also finds Vue template attribute names:** `data-testid` and `:data-state` are found, not only their
  values.

- **`locate route::orders.show` finds named routes through the route table:** resource routes and group name prefixes
  are followed. A new `route:GET:/orders/5` term finds the route for a verb and URL.

- **The one-file `--format summary` lists methods by length:** each method shows its branches (cc) and nesting depth.
  The file `--format hotspots` shows the depth too.

- **MCP `search` and `find_callers` accept `query`:** it is another name for `pattern`. The `find_callers` description
  now says it can be narrowed by `path` (folder) or `layer`.

- **`--format unused` finds dead branches:** it follows the calls from every entry point (routes, commands, jobs,
  listeners, tests) across the whole project. Methods that call each other but that nothing reachable ever calls are
  shown as one line: `dead branch (3): A → B, C  dir/{A.php:7,18, …}`. A branch reached only through a name-only
  (`?`) call is marked `medium ?`. Methods reached only from tests, even indirectly, join `tests only`. The header
  shows `N dead branches` and `M unreachable from K entry points`.

- **`impact` lists the tests that cover a changed symbol:** for each changed symbol it shows the tests that reach it
  through the call graph, also several hops away (`(3 hops)`), with `?` when only a guessed call connects them.
  When the test runner is known it adds a ready `run:` line (Laravel `php artisan test --filter`, Pest, PHPUnit,
  pytest `-k`, cargo test, vitest / jest, go test).

- **`--format coverage` lists untested methods:** after the docblock coverage, a new section shows, per file, the
  methods that no test reaches in the call graph, with line numbers: `untested 3/14: recalculate L60, …`.

- **`trace A --to B` shows the points every path must pass:** a last line `must pass: X::m :12 · Y::n :30` names the
  methods that every path from A to B goes through. `must pass: every step` means a single path where all steps are
  needed, `none` means there is no common point, and `?` marks that a guessed call could bypass the point. With
  `--to "db write"` (or another effect kind) it shows the single place every reached write passes through.

- **`trace X --budget N` keeps the closest items:** the items that fit the budget are chosen by how close they are to
  X in the call graph, so direct callers and callees win over popular but distant methods.

- **`locate` with several terms lifts connected files:** a file lower in the list that the call graph connects to
  another term's match moves up, with a reason line such as `~ "term" (called by X)`.

- **`show <dir> --format clusters` shows feature slices:** (aliases `features`, `slices`) groups of files that belong
  together, found from the calls between files. Each slice is one line, `feature: refund (8 files) · cohesion 1.00`,
  then its files and its links to other slices (`links → order (3 calls)`). `--full` lists everything. The top level
  of route files does not join a slice. In MCP it is a value of the outline `format` parameter.

- **Feature tests that call the app over HTTP reach the controller:** Laravel / PHPUnit / Pest calls such as
  `$this->get('/contacts')`, `->post`, `->putJson`, `route('name')` and `actingAs(...)->get(...)` now link to the
  controller action through the route. So `impact` lists those tests as tests to run, and `--format coverage` no
  longer reports that code as untested. A URL built from variables is matched with `?` for the variable part.

- **Eloquent scopes called on a relation or on the logged-in user are found:** `$account->contacts()->filter()` and
  `Auth::user()->account->contacts()->orderByName()` (also `auth()->user()` and `$request->user()`) resolve to the
  model's `scopeX` method, so `callers`, coverage and `impact` see these calls.

- **`callgraph stats` shows more detail, still local only:** the old `other` row is split into hook, help, setup and
  analyze rows, and hook calls no longer distort the command-order data. New lines show heavy outputs by variant
  (format / view), user errors by kind, and where the agent went when it skipped the `locate` list. Nothing new is
  sent with telemetry.

- **MCP tool names work as CLI words:** `find-callers` or `find_callers` runs `callers`, `project_profile` runs
  `profile`; `outline` and `method_body` work too. A mistyped command suggests the closest one. `--help` now lists
  Kotlin.

### Changed

- **A plain `callgraph <file>` prints the outline instead of raw JSON:** raw JSONL is still available with `--json`
  or `callgraph analyze <path>`, and `--format json` gives the JSON view. Scripts that read the old default output
  need one of these.

- **MCP tool list and startup instructions are smaller again:** descriptions are shorter, the `project` parameter
  needs no explanation text, and the `notes` and `projects` tools are listed only when they are useful. A new
  `guide` topic, `guide {topic: "formats"}`, lists the view formats. The tools themselves behave the same.

- **The `SKILL.md` skill is shorter and has a question router:** it maps a question to the command that answers it
  (cycles, hotspots, unused code, N+1 / flow, events, effects, paths, budget, field / uses, line ranges).

- **`trace` shows listeners and jobs:** under `fires X` and `dispatches Y` there is one line per listener or job with
  its direct effects (mail, db, ...) and where it is registered. The output ends with one tip line:
  `more: --effects · --to <B> · --budget`.

- **`--format unused` reports fewer false positives:** methods that override framework methods (for example a model's
  `save`) and methods called through a relation property are not listed. A wholly unused class stays one line even
  with `--full`. Skipped entry points and dynamic calls are named when there are few, and a "name in a string" hit
  says where the string is.

- **`--format arch` is clearer about cycles:** a cycle group names all its classes, call lines and
  constructor-injection lines are labelled, and a constructor ring that is also a method cycle is one line. Calls
  between layers that go through events are marked `(events)`. In `--format hotspots`, a generated numbered series
  of callers counts as one.

- **Numbered series collapse in `--strings` and the compact `--grep` list:** siblings such as
  `buildSection001` ... `buildSection140` become one line. The `?` legend appears only when a `?` line is shown, and
  the repeated body tip is gone.

- **`trace --effects` knows more database calls:** a model's own `save()` override (that calls `parent::save()`)
  and Eloquent base methods count as db writes and reads. The footer names the name-only calls it did not follow.

- **`--grep ... --depth` shows frontend callers of a route:** a frontend call linked to a route by an uncertain URI
  match now appears as a `?` caller.

- **The anonymous-usage-counts hint is daily and clearer:** it appears once a day on any tool, only until you decide,
  never in CI or with `DO_NOT_TRACK`, and explains better what would be shared. Turning it on still needs you in a
  terminal.

- **`trace` shows more of the effects and the path:** `trace <A> --to <B>` prints a `⇒` line after the path with the
  effects of B itself. `--to <effect kind>` (`http`, `mail`, `db write`, ...) shows the shortest paths (at most 3) to
  the places that cause that effect. `trace --effects` goes 5 levels deep by default (was 4), and when the effect
  sits in a deeper method, the line shows where the flow enters that method (`← OrderService.php:32`).

- **`trace --budget` is more exact:** the body lines carry their real line numbers, the callee labels (interface,
  trait, abstract, implementation) are correct, and file-level caller rows no longer repeat the path.

- **`--format unused` finds never instantiated classes:** a concrete PHP class with no `new`, `::class`, config or
  type-hint reference is reported as "never instantiated", even when its methods implement an interface. When the
  scope has other languages, or no PHP, the header says that only PHP is checked.

- **The MCP server keeps a warm index per project:** a repeated project-wide query (`callers`, `impact`, `locate`,
  `trace`, `arch`, `hotspots`, `profile`, grep across the project) on an unchanged project no longer walks the
  directory tree. It only checks the timestamps of the known files and folders, so edits and new or deleted files
  are still seen immediately. File-watcher events refresh only what changed, and a full re-check runs at most every
  60 s (`CALLGRAPH_WARM_SAFETY_SECS`, `0` = off). At most 3 projects stay in memory (`CALLGRAPH_POOL_ROOTS`), within
  a budget of about 256 MB (`CALLGRAPH_POOL_MB`). One-shot runs from the command line behave as before.

- **A call in a multi-line chain is reported at its own line:** each method call is shown at the line of its
  `->name(`, not at the first line of the chain. This affects every output that shows call lines.

- **`callers Type::method` prints the same sectioned text as `callers file.php::method`:** JSON lines now come only
  with `--format json`; scripts that read the JSON output of `callers Type::method` need that flag.

- **`show <dir> --format hotspots` ranks the most central methods of a project:** on a directory it now lists the
  top 15 methods by PageRank over the call graph, one line each: `Class::method  file:L-L  pr:… in:… out:…`. `pr` is
  a score from 0 to 1000; `in` and `out` count the certain callers and callees, including callers through inheritance and traits
  (`$this->m()` resolved via the class hierarchy). On a single file the output is
  unchanged.

- **String-named Laravel events are wired to their listeners:** `Event::listen('order.archived', [ArchiveAudit::class,
  'onArchived'])`, `Event::listen('x', Listener::class)` and string keys in the `$listen` array are linked to the
  `event('order.archived')` / `Event::dispatch('order.archived')` calls. So `callers ArchiveAudit::onArchived` finds
  the dispatch, the `events` view lists these events, `trace --to` shows the hop as `event 'order.archived' →`, and
  `trace --effects` lists the string event. A wildcard listener (`order.*`) is matched and marked `?`. Only names
  containing `.`, `:` or `*` are recognized as event names.

- **PHP calls on typed closure parameters, `@var` properties and fluent methods resolve:** typed parameters of
  closures, arrow functions and top-level functions resolve calls on them, so
  `$orders->each(fn (Order $o) => $o->cancel())` gives `Order::cancel` instead of an uncertain `?` name match; an
  untyped closure parameter no longer inherits the type of an outer variable. A property typed only by a docblock
  `@var Order` types `$this->prop->m()`, and `@var OrderItem[]`, `array<OrderItem>`, `list<OrderItem>` or
  `Collection<OrderItem>` give the element type for `foreach ($this->items as $i)`. A method that returns `self`,
  `static` or `$this` (native type, `@return`, or docblock-only `@return $this`), or only ever does `return $this`,
  keeps the class for the next call, so `$q = $this->scoped(); $q->m()` and chains like `$this->a()->a()->b()`
  resolve, also across files: `X::make('k')->id(1)->push()` gives certain callers, paths and effects.

- **MCP tool list is smaller:** the descriptions of the read-only tools and of their parameters (for example
  `project`) are shorter, and the `next` tool is listed only when next suggestions are turned on (`--next` or
  `CALLGRAPH_NEXT=1`; it behaves the same when on). The AI client loads far less text at the start of every
  session. The tools themselves behave the same.

- **`--body <file>::<method> --lines a-b` returns the method's lines in that range:** the same applies to the MCP
  tool `method_body` with both `method` and `lines`. The header shows `· lines a-b`; a range outside the method says
  so. Before, the range silently returned the raw file lines.

- **`--strings` finds array keys in more places:** string literals inside Blade template expressions
  (`{{ $row['status'] }}`, directives) are now indexed, and two-letter PHP literals such as `'id'` or `'no'` are
  kept (everything under 3 characters was dropped before). The text of double-quoted PHP strings with variables is
  searchable too: `"Order $id not found"` is found by `--strings 'Order not found'`, and the stored text keeps the
  variables as written (`"done: $n keys"`), so a search with the variable matches too, and a bare key such as `"Status: $row[status]"` is found by `--strings status`, like `$row['status']`. In
  procedural PHP views the visible HTML text and the text attributes (`title`, `alt`, `placeholder`, `aria-label`,
  `value`) around `<?php ?>` / `<?= ?>` are searchable, and a match shows the source line instead of only the quoted
  text (`L3 __top__ <h2>Shipping address</h2>`); text inside a function belongs to that function. The first run after updating re-indexes the
  project once (this also covers the PHP changes above).

- **`field` and `show --uses` trust the known type of the receiver:** when the variable's type is known (typed
  parameter, `@var` property, promoted constructor property), the same class gives a certain site and another class is
  dropped, instead of a `?` guess. `--uses Class::method` takes its calls from the same call index as `callers`, so
  they are equally certain. When two classes share a short name, the first line names both and the full name picks
  one. `DB::table()->...->update()` style facade chains are no longer offered as name-only `?` callers (also in
  `callers` and `impact`). `--uses` shows one site per file first within each kind, a `key` line that repeats a
  `read` / `write` line is dropped (PHP), and `field` lists four read files instead of three.

- **Directory `--grep` is one line per hit by default:** each hit is one line, followed by a `def file:line` line for
  each resolved target. `--full` gives the previous, longer form. Scripts that parse the old directory `--grep`
  output need `--full`.

- **Shorter outline and `--format api` for generated-looking classes:** numbered sibling methods such as
  `buildSection001` ... `buildSection140` collapse into one line, listing only the members that differ; `--full`
  expands them. Call lists use the short class name when the file imports the class.

- **`callers` output is leaner:** the header no longer has the `[method · class ...]` part, the first level is called
  `direct callers`, a route or top-level caller is shown as `routes/api.php:6 (route)`, and procedural functions are
  shown without the `__top__::` prefix.

- **`--format arch` shows cycles more compactly:** the common directory of a cycle is written once, and a class cycle
  and its constructor cycle over the same classes are merged into one line marked "no method loop".

- **File-mode `--format hotspots` is easier to read:** it has a header, short names, and real in / out counts.

- **Vue / JS files show a `properties (N) L8:` line** in the outline.

- **Smaller MCP tool schemas:** the tool definitions are more compact without losing any information (an explicit
  `null` for a parameter is still accepted). The `search` and `trace` descriptions now mention `uses` and
  `effects` / `to` / `budget` with `file::method`, and the tool list in the server instructions lists `field`,
  `project_profile` and `trace`.

- **`next` suggestions read the compact `--grep` form.**

- **Graph views are faster:** `--format arch|hotspots|unused` and `trace --effects|--to|--budget` no longer build the
  caller index. The call graph is saved in `.callgraph/calls.bin` (with a checksum, size-capped) and is rebuilt
  silently when any file changes or the file is damaged. Ranking and `arch` results are kept in memory while the
  project is unchanged, so repeated calls on the MCP server are near-instant, and `show` skips an unneeded pass for
  plain `arch` / `unused` / `hotspots`. The output is unchanged. `CALLGRAPH_TIMING=1` shows new steps (call_graph,
  pagerank, arch, graph_view, uses, field). The index format changed, so the first run after the update re-indexes
  once automatically.

- **`callers` of a PHP trait or parent method also finds calls through an interface:** when the classes that use
  the method implement an interface, calls on that interface are listed as `via Interface`. A descendant that gets
  the method from a nearer body is no longer listed.

- **`--grep X --depth N` continues past JS / TS / Vue functions to their importers:** for example a Vue page that
  calls an API module function which posts to a route. Rows that hang on an uncertain link keep their `?`.

- **`trace --budget` finds more of the event wiring:** listeners found only by their `handle(Event $e)` type hint are
  listed (marked `?`), and one more hop is shown: the job a listener dispatches.

- **`callers Class.field` shows writers reached through config-driven dispatch:** such a writer appears with its
  config entry, for example `config/workflow.php:6 archive → Dispatcher::run … (dynamic) ?`, and `--depth`
  continues from the dispatcher.

- **`show <file> --format flow` says more about loops:** a loop that calls project code but runs no query gets one
  `no query` line, and a loop whose calls leave the file says `no query here (unchecked: …)`.

- **`--format arch` is easier to read:** cut lists end with `(--full)`, and method cycles are listed before
  constructor-only cycles.

- **The outline names hidden standard calls when there are few:** for example `(+2 std: count, strlen)`.

- **`--grep` "did you mean" prefers callable names:** suggestions favour methods and functions over types and
  framework built-ins.

- **`locate` ranks more sensibly:** a method nothing calls shows `callers: 0` (not for entry points and hooks) and
  ranks lower. A file named like the term plus a role (`RefundService`, `RefundsController`) or placed in the term's
  folder ranks higher. Hits that match only a too-general word no longer take the top places. The name-only marker
  now reads `+N name-only ?`.

- **The skill docs are clearer:** `<dir>` may be `.`, `--strings` is a plain substring search, and there is a short
  note on how to double-check an `unused` verdict.

- **A directory `--grep` with very many calls is summarized:** in the CLI and in MCP the answer is one line per file,
  or one line per folder when there are very many files. `--full` shows everything.

- **`locate --all` with a very general word stays short:** after the first few files it lists one reason per file,
  and the default output suggests narrowing to folders.

- **The outline folds notes and comments:** they become a `📝 N 💬 N` marker on the method line, TODO and FIXME
  lines stay. The full text comes with `--full`, a method selector, or `notes`.

- **`locate` ranks better:** a word part inside a string (`unread` in "unreadable") is the weakest kind of match, and
  a test file no longer ranks above the source file it tests.

- **The index format changed:** the first run after the update reindexes the project once.

### Fixed

- **`--grep 'Type::method'` matches the whole method name:** `OrderService::cancel` no longer matches `cancelAll`.
  `callers` has the same fix.

- **`impact` over MCP no longer hangs** waiting for input.

- **`callgraph.sh callers` and `setup` work:** the skill wrapper now forwards them to the binary; before,
  `callgraph.sh callers app/X.php::m` failed with "Don't mix :: selector and plain file arguments".

- **`Event::listen` and `$listen` link to the right listener:** `Event::listen(OrderPlaced::class, [Notify::class,
  'handle'])` now links to `Notify::handle`; before, the method reference could be taken as the event. In the `$listen`
  array, a listener listed under a string key is no longer attributed to the previous class event.

- **`callers` with a wrong path no longer prints nothing:** `callers <wrong path>::m` reports "Not found ..." with a
  "Did you mean <closest file>" hint, and a pattern that matches nothing prints "no call target matches ..." on
  stderr. A path relative to the project root also works when you run it from a subdirectory. The MCP `find_callers`
  tool with a mistyped file path now returns the same "Not found ... Did you mean" error.

- **`trace` with a full class name picks that class:** `trace App\Http\Controllers\OrderController` is no longer
  taken over by a same-named class elsewhere that is a route action. A short name shared by a routed and a non-routed
  class is now reported as ambiguous, so you can pick one.

- **`trace --effects` shows every call site and the vendor calls it did not follow:** each effect lists up to 4 call
  sites, then `+N (--full)`; `trace --effects --full` (MCP `trace` with `full`) lists all of them. A call into a
  vendor class that no rule classifies (for example a client resolved with `app(X::class)`) is named in the footer as
  not followed, and `--to <effect kind>` mentions it when nothing is reachable. A method named `get`, `post`, `put`,
  `patch`, `delete`, `request` or `send` on a vendor `*Client` / `*Api` class is shown as `http ?`.

- **Model relation counts are database reads everywhere:** `$order->items()->count()` (also `exists`, `sum`, `get`,
  `first`, `pluck`, ...) is a `db read` in `trace --effects` also outside loops, not only inside them.

- **Fewer false N+1 marks:** work on data in memory is no longer taken for a query: the result of a query that
  already ran (`$rows = X::where()->get()` and then `$rows->get($k)`), cached values, `collect(...)` and chains with
  `sortBy` / `filter` / `map`. `$rows->get()` now resolves to the Collection method, so `callers Order::get` no longer
  lists it. A query inside a per-row callback of an unknown method (`->column(fn ($row) => ...)`) is marked `×loop?`.

- **Directory `--grep` shows more definitions:** the `def` lines now include definitions inside traits and private
  methods called by the hits (`$this->m()`, and calls on a class that inherits the method from a trait or parent).

- **MCP `find_callers` accepts `Class.field`:** a pattern such as `Order.status` gives the same answer as the CLI:
  the places that write the field and its callers.

- **`show --uses <Interface>` shows container tags:** `tag([...], 'name')` and `tagged(...)` lines are listed as
  `bind` with the tag name, also when the tag is written as `X::class`.

- **PHP calls through relations are resolved:** `$item->product->method()` inside `foreach ($order->orderItems as
  $item)` is followed through the model relations (a to-many relation gives the element, a to-one relation the
  property), so `callers`, `unused` and `trace --effects` see it. The first run after updating re-indexes the
  project once automatically.

- **JS / TS / Vue outline: a local variable is no longer mistaken for an import:** a call on a local variable or
  parameter is not shown as a call on an imported function of the same name.

- **`--strings` regex treats a dot between letters as a literal dot:** `orders.show|orders.edit` matches those names
  only.

- **Same-named Vue / Inertia pages no longer mix up their handlers:** with several `Edit.vue` or `Create.vue`, a
  template handler such as `@submit="update"` no longer points at another page's method. This fixes wrong `callers`
  and wrong feature slices (`--format clusters`). Test files are not part of slices.

- **Kotlin names like `open`, `sealed`, `override`, `private`, `inline`, `suspend` no longer break the file:** used
  as variable, property or function names they leave the outline complete. `remember { Foo() }` gives the variable
  the type `Foo`, and a property with a custom getter shows as `name: Type [get]`, separate from a same-named
  function.

- **`callers` paths are relative to the project folder:** this also holds when the project is a subfolder of a git
  repository (`ios/`, `android/`).

## [1.5.2] — 2026-12-01

### Fixed

- **`<file>::__top__ --body` returns the top-level code of a file:** `callgraph.sh <file>::__top__ --body` (also
  `::__module__`) and the MCP tool `method_body` with `method: "__top__"` print the code outside any function or
  class. For a procedural PHP view that is the whole page, including the raw HTML between the PHP tags, instead of
  "no such method".

- **`method_body` and `--lines` take a line range:** the MCP tool `method_body` accepts `lines` as `"a-b"`, a single
  line `"a"`, or `"a-"` for everything to the end of the file. The CLI `--lines` accepts the same forms.

- **String search understands regex patterns:** `--strings` and the MCP `search` with `kind: strings` treat a pattern
  that contains a regex character (`|`, `(`, `[`, `^`, `$`, `*`, `+`, `?`, `{`, `\`) as a case-insensitive regex, so
  `a|b` finds both. An invalid regex falls back to a plain text search and prints a hint. Plain patterns work as
  before.

## [1.5.1] — 2026-12-01

### Fixed

- **JS / TS / Vue: uses of a module-level constant are found:** reading `const LIMIT = 10` or a literal-valued
  `const config = {…}` inside a function, in the same file or in a file that imports it by name, now counts as a
  reference. `callers <file>::<const>` and the MCP tool `find_callers` list those functions, and `--const` / constant
  search show the uses next to the definition. `callers <file>::<const>` also works for constants in other languages.
  The first run after updating re-indexes the project.

## [1.5.0] — 2026-12-01

### Added

- **`callgraph callers <file>::<method> [--depth N]`:** finds the callers of a method anchored on its definition, with
  no regex. Certain callers come first, uncertain (`?`) ones in a separate section. The MCP tool `find_callers`
  accepts `path` + `method` for the same. It is precise: a Rust function in a module name used in many files (e.g.
  `tests`) gets only its own file's callers, `$this->m()` / `self.m()` inside another class is not listed, JS/TS class
  methods can be addressed as `Class::method`, `Class.method` or `name@L<line>`, and an ambiguous bare name lists the
  candidates. Generated Wayfinder files and other-language files are not callers, fully qualified class names are
  accepted, and the output is capped like other views (`--full` shows all).

- **`callgraph field <Model>.<field>` (MCP tool `field`, Laravel):** every place a model field lives, in one short
  list: migration column, model `$fillable`/casts/accessors, validation rules, API Resource key, factory/seeder, and
  frontend uses (TS type, `useForm`, `v-model`, prop reads; text-only matches are marked `?`). A `missing:` line lists
  where a sibling field would still need to be added. It is exact: a model does not claim files of a longer-named
  model (`Photo` vs `PhotoAlbum…`), TypeScript types inherited via `extends` / `&` count, columns created by `id()`,
  `timestamps()`, `softDeletes()`, `foreignIdFor()`, `morphs()` … are recognised, a field with only uncertain text
  matches is reported as not found, and forms count as certain only in the model's own pages.
- **Laravel Wayfinder links:** calls to the generated `@/actions/…` / `@/routes/…` functions are linked to the
  controller action. `--format forms` resolves the route of `form.post(x().url)` and similar, `--format ziggy` counts
  them as JS references, and `--depth` / `impact` reach the Vue component that posts to an action. The generated
  `resources/js/actions`, `routes` and `wayfinder` directories are left out of `locate` and the profile.

### Changed

- **Faster queries with less memory:** a query no longer copies the whole project graph, `locate` scores files in
  parallel without per-call allocations, the directory walk caches `.callgraphignore` lookups and skips needless
  system calls, and indexing reads each source file only once. The output is unchanged.
- **Steadier timings on Linux:** the allocator no longer asks for transparent huge pages, which caused occasional
  slow runs.
- **Fewer false callers:** caller search respects call syntax. A method call `x.rank()` is no longer listed as a caller
  of a free function `rank()` (and the other way round; `Type::m(x)` still matches), in Rust, PHP and JS/TS. `impact`
  drops uncertain (`?`) callers when a certain one exists.
- **`--depth 2` and deeper include routes, events, jobs and observers:** route, event-to-listener, job and observer
  links are listed as level-1 callers and walked upward from there. Before, they appeared only without `--depth`.
- **Laravel controller-group routes count as callers:** routes inside `Route::controller(X::class)->group(...)` are
  callers of the controller action.
- **`--format validation` shows one line per field:** the field with its rules (`title: required|string|max:255`),
  taken only from real validation sources (FormRequest `rules()`, `validate()`, `Validator::make`, Livewire).
- **`--format events` without noise:** only dispatch, listen, listener and observer relations are kept.
- **`--compact` works without `--depth`:** one line per hit, with the caller's file and method printed once.
- **Shorter outlines:** standard-library calls (`native_*`) are hidden, with a `(+N std calls, --full)` line;
  `--full` shows them. Repeated import prefixes are grouped (`@/components/ui/dialog::{Dialog, DialogContent}`).
- **`trace` follows calls into your own classes:** one or two levels deep (actions, services, …), showing what they
  touch (models, notifications, events, jobs, mail). It also accepts a class (`trace CancelEventRegistration`) and
  lists its entry methods and who calls them.
- **Deep caller search is lighter:** `--depth 2` and deeper is much faster and uses much less memory on large
  projects, and first-time indexing needs less memory. The output is unchanged.
- **`locate` is easier to act on:** a string match names the function it is in (`'SimpleImputer' L96 in
  _yield_non_meta_checks()`), and a call row is shown per calling function instead of merging several functions into
  one row. The top-ranked file shows more rows and never drops an exact definition, lower-ranked files fewer. Caller
  samples list same-file and non-test callers first (`+N tests`). When consecutive search terms spell out an
  identifier (`work order` finds `WorkOrder`, `cancel event registration` finds `CancelEventRegistration`), that class
  or file ranks at the top; string matches count only at a word start, and CSS class-list strings are ignored. Search terms that match almost everywhere count less
  when a more specific term is present, a term found only in text strings no longer pushes the exact definitions of a
  broader term down, and a directory name counts as a (weaker) match.
- **`<file>::Class.method --body` (and `Class::method`) shows only that class's method,** not every same-named method
  in the file.
- **Deep search stays in your folder:** with `--depth`, linked callers (routes, events, …) stay inside the folder you
  queried.
- **Outlines use each language's own property style:** `name: type` in Python, TypeScript, Rust, Swift and Kotlin,
  `name type` in Go, instead of PHP style.

## [1.4.1] — 2026-11-27

### Added

- **`gen --help`:** `callgraph gen --help` (or `-h`) prints the generator syntax and examples instead of an error.

### Changed

- **`gen` no longer imports an ambiguous short class name:** when a short type name such as `Response` matches several
  classes in the project, it is not imported silently any more. A warning lists the candidates and how to write the
  full name; a `use` already in the target file wins, and a fully qualified type (`:\Illuminate\Http\Response`)
  imports exactly that class.
- **Vue `--format api` shows prop defaults:** `size: String = 'md'` is now printed for `defineProps({ x: { default } })`,
  Options API props and Vue 3.5 destructured defaults (`withDefaults` was already shown).
- **A method selection with some missing names keeps the found ones:** for `file::a,b,c` (also `--body` and the MCP
  `method_body` tool), the methods that exist are printed followed by one warning line for the missing names (exit
  code 0). If none exist, the error is unchanged.

## [1.4.0] — 2026-11-27

### Added

- **`impact`: what your change affects, in one call:** `callgraph impact` reads the git diff (default: working tree +
  index vs HEAD; `--staged`: the index only; `--diff main...HEAD` or `--diff HEAD~3`: a range; `--diff -`: a unified
  diff on stdin) and lists the changed symbols with their callers, the tests that call them, and for a changed
  controller method its Laravel routes, Inertia pages and FormRequest rules. Callers that match only by name are
  marked `?` and are counted only in the same language. `--depth 1-3` follows callers of callers, `--compact` prints
  one line per symbol, `--format json` a structured object. Without git or outside a repository it prints one error
  line (exit code 2). Over MCP it is the new `impact` tool.
- **`callgraph setup`: wire callgraph into your AI tools with one command:** it detects Claude Code, Cursor, VS Code,
  Codex CLI and Windsurf (`--client claude,cursor,codex,vscode,windsurf` picks them) and writes, per client, the MCP
  entry and a short "use callgraph first" rule: Claude Code `.mcp.json` + `.claude/rules/callgraph.md`, Cursor
  `.cursor/mcp.json` + `.cursor/rules/callgraph.mdc`, VS Code `.vscode/mcp.json` + a block in
  `.github/copilot-instructions.md`, Codex CLI `~/.codex/config.toml` + a block in `AGENTS.md`, Windsurf its
  `mcp_config.json` + a block in `AGENTS.md`. `--project <dir>` or `--user` chooses where, `--dry-run` shows the files
  and the snippet without writing, `--uninstall` removes only what setup wrote. Other entries in the config are kept,
  every changed file gets a `.bak` copy first, and a second run changes nothing. Restart the client afterwards.
- **Optional Grep / Read hint for Claude Code:** `bash install.sh --nudge-hook` adds a `PreToolUse` hook
  (`callgraph hook install-nudge`). Before a Grep for a code identifier, a `grep` / `rg` in Bash, or a Read of a whole
  source file in an indexed project, it adds one line suggesting `locate`, the outline or `--body`; it never blocks
  or fails the tool call, and gives the same hint at most once per session. Off by default (the installer asks,
  default no); `--no-nudge-hook` skips it, `--remove-nudge-hook` (or `callgraph hook uninstall-nudge`) removes it.
  Existing settings are kept and a `settings.json.bak` backup is written first.

### Changed

- **Shorter text output:** outline, flow, api, strings, constants and grep output no longer end with tip lines and
  have no `---` separators, no blank lines inside a block and no column padding, so the same information takes fewer
  lines. `--format json` is unchanged.
- **`locate` shows the class of a method:** method rows read `RefundService::processRefund()` (PHP, Rust) or
  `Cart.checkout()` (other languages) instead of the bare method name; free functions are shown as before.

## [1.3.0] — 2026-11-24

### Added

- **The installer writes a one-sentence callgraph rule for Claude Code:** `bash install.sh` now asks whether to write
  `.claude/rules/callgraph.md`, a single sentence telling the agent to navigate code with `callgraph.sh locate` (then
  the outline and `--body`) instead of Grep / Read. A project install writes it to `<project>/.claude/rules/`, a user
  install to `~/.claude/rules/`. `--rules` writes it without asking (also the default when not run in a terminal),
  `--no-rules` skips it. An existing, different file is saved as `callgraph.md.bak` first; an identical one is left
  alone. Turn it off by deleting the file. The README also shows the equivalent `CLAUDE.md` lines for MCP users.
- **More ways to pick methods:** `file::Class.method` and `file::Class::method` select the method of that class, and
  `file::a,b,c` selects several methods at once (the same as `file::a ::b ::c`).

### Changed

- **The skill and the MCP texts are much shorter and say when to use callgraph:** the `SKILL.md` description now
  says to use it before the first Grep / Read in a task that asks which file or function to change, where something
  is implemented or who calls what, followed by a short first-move recipe (`locate` with the task's names → outline
  of the top file → `--body` of one method → `--grep` for the callers). The instructions the MCP server sends on
  connect and the tool descriptions are trimmed to the same few lines.
- **`--body` respects the 400-line output limit:** a longer body output keeps the first lines of each method (every
  `== …` header stays) and ends with a warning that points to `--lines A-B` for a range and `--full` for everything.
- **Module-level code is labelled as such in the outline:** the `__module__` entry is shown as `module-level code
  L…-…` instead of a method name; when its `--body` is cut, the warning suggests `--lines A-B`.

## [1.2.2] — 2026-11-23

### Fixed

- **`locate` no longer shows false callers:** `callers: N` counts only code that certainly calls this method
  (`$this` / `self` / `static` mean the caller's own class). Calls that match only by name while another class has
  the same method are shown apart as `+M?` (`callers: 0 · +1? by name`) and no longer move the file up the ranking.

## [1.2.1] — 2026-11-23

### Fixed

- **Everything from 1.2.0 is now available as a download:** 1.2.0 was not published because its Windows build
  failed. 1.2.1 is the first release with everything listed under 1.2.0; nothing else changed.

## [1.2.0] — 2026-11-23

### Added

- **`trace <target>`: the whole chain of a route or page in one short answer:** `callgraph.sh trace route::events.show`
  prints, in at most 30 lines, the route (verb, URI, name, file and line), its middleware, the controller action, the
  FormRequest or inline rules (`*` = required), the models with their tables, the Inertia page with the props the
  controller passes, and the components the page uses. The target can be a route name (`route::x`), `route:GET:/uri`,
  a URI, `Controller::method` or `Pages/X.vue`. In a JS project a server route is shown with its client callers
  (regex routes are matched by path). An unknown target gives one line with up to 5 closest names. Over MCP it is the
  new `trace` tool.
- **`--format routes` reads JS / TS route tables:** vue-router tables print as `/chats/:id → src/pages/ChatPage.vue
  (chat)`, with nested `children` paths joined, lazy `import()` components resolved and `redirect /x` /
  `redirect name:x` shown. Hono, Express and itty server routes (`app.get('/x', h)`, `app.route('/p', sub)` /
  `app.use('/p', router)` mounts, and a `route("GET", /re/, handler)` helper) print with their handler resolved
  through the imports, and with `←` the client `fetch` / `axios.*` / `ofetch` / `new WebSocket` calls whose method and
  path match. A route name used in `router.push({ name })`, `router.replace` or `<RouterLink :to="{ name }">` that no
  table defines is flagged `⚠ unknown route name 'x'`; a client URL under a known server path that matches no server
  route is flagged `⚠ no server route: GET /api/x`.
- **`--format props`: check what parents pass to Vue components:** run on a folder or file, it lists
  `⚠ missing required prop 'title'  Parent.vue L12 <Card>`, `⚠ unknown prop 'colr'` and `⚠ unknown slot 'foot'`. It
  is lenient on purpose: `v-model` / `v-model:x` count as passed, kebab-case equals camelCase, nothing is "unknown"
  when the child uses `$attrs` / `useAttrs` / `inheritAttrs` / `mixins` or an imported or composed props type, nothing
  is "missing" when the parent spreads `v-bind="obj"`, and standard HTML attributes (`id`, `title`, `data-*`,
  `aria-*`, form and input attributes, …) are never reported. With `unplugin-vue-components`, a tag without an import
  is matched to the one `.vue` file of that name, marked `(auto)`.
- **More of the Vue component contract in the outline:** `slots (N)` lists the `<slot>` outlets and `exposes (N)` the
  `defineExpose` names; `provide('x')` and `inject('x')` share one key, so `--grep 'vue::provide:theme'` shows both
  sides; `defineProps<Props>()` with an imported interface or type now lists its props. A Pinia `defineStore('id', …)`
  is a `store` block (actions and getters as methods, `state` keys as properties; setup stores: the returned
  functions), and `useXStore().act()` or `const s = useXStore(); s.act()` are calls to it, in the template too.
- **Tailwind 4 in stylesheets and `--format classes`:** `@utility` classes and the utilities of `@theme` tokens
  (`--color-brand-500` → `bg-brand-500`, `text-brand-500`, …) count as definitions, and the classes in `@apply` count
  as used. A used class whose token does not exist is flagged, for example `theme: no such token text-brand-450
  A.vue:9 (like text-brand-500, …)`; this is only reported when the project defines other `brand-…` tokens, never
  for Tailwind's own names or projects without `@theme`.
- **Blade: missing views, custom directives and `@vite` entries:** the outline header flags an `@include` or `<x-…>`
  whose view does not exist (`⚠ missing view: partials.gone (@include L4)`; static names only, package views like
  `mail::x` never), notes `<x-dynamic-component>` as a run-time target, and links a used `Blade::directive` /
  `Blade::if` to its registration (`directives: @datetime → app/Providers/AppServiceProvider.php L12`; the
  provider's outline lists the views using each). The files in `@vite([...])` become import edges, so
  `--grep resources/js/app.ts` finds the template.
- **HTML entry files link to their scripts and stylesheets:** `<script src>` and `<link rel="stylesheet" href>` show
  as `import /src/main.ts` lines and count as imports, so `--grep src/main.ts` finds `index.html`. External URLs are
  ignored.
- **React function components show their props in the outline:** a component lists them as
  `props (4): title*, size, onSave*, children` (`*` = required). They are read from the first parameter
  (destructuring with defaults and `...rest`), its TS type (inline, local or imported `interface` / `type`,
  `extends`, `A & B`), `FC<Props>`, `memo(…)` / `forwardRef<El, Props>(…)`, `X.propTypes` (`.isRequired`) and
  `X.defaultProps`. A project hook (`function useCart()` that runs a React hook) is marked `[hook]` and its callers
  link to it; `createContext`, `<X.Provider>` / `<X.Consumer>` and `useContext(X)` share one key
  `react::context:<file>::X`, so `--grep` finds the provider and every consumer.
- **`--format props` checks React JSX uses too:** it lists `⚠ missing required prop 'onSave'  src/pages/Home.tsx
  L19 <Card>` and `⚠ unknown prop 'colour'`. It is conservative: a `{...spread}` skips the "missing" check, a
  `...rest`, an `HTMLAttributes`-extending, union or unresolved props type skips the "unknown" check, and `key`,
  `ref`, `children`, `className`, `style`, `data-*` and `aria-*` are never unknown. Only components bound statically
  (same file or a direct import of a project file) are checked.
- **`--format routes` reads react-router:** `<Routes><Route path element /></Routes>` trees (nested, `index`) and
  `createBrowserRouter([…])` / `createHashRouter` / `useRoutes([…])` arrays (`element`, `Component`, `lazy`,
  `children`) are listed, and a literal `<Link to>` / `<NavLink>` / `<Navigate>` / `navigate('/x')` path that no
  route matches is flagged `⚠ unknown route path '/x'` (`:param` and `*` match). No warning without a route table or
  with a non-literal path.
- **Inertia pages written in React:** in an `@inertiajs/react` project `Inertia::render('Events/Show', …)` resolves to
  `Pages/Events/Show.tsx` (or `.jsx`), the page props are those of its default-exported component, so
  `--format inertia` flags required props the controller never passes, and `trace` reaches the page and the
  components it imports.
- **`gen react:` writes React components, `gen hook:` custom hooks:**
  `react:Card>props(title:str,size?:'sm'|'md'='md')+ref:count:int=0+fn:inc():void{…}+jsx>div.card>h1{{ title }}` with
  `--write src/components/Card.tsx` writes a function component: a typed props interface in `.tsx`, plain JS with
  JSDoc in `.jsx`, `useState` for `ref:`, an `onSave` callback prop for `emits(save:int)`, `useEffect` for
  `on:mounted{…}` and Inertia `useForm` for `form(a,b)`. Semicolons, indent and default vs named export follow the
  project's components. `--into src/Card.tsx` adds props, state, handlers and elements to an existing component;
  `--replace` is not available for `.tsx` / `.jsx` and says so. `hook:useCart>ref:items:list<Item>=[]+fn:add(…){…}`
  with `--write src/hooks/useCart.ts` writes a hook module. The MCP `generate` tool accepts both forms.
- **The `laravel:` preset writes React pages in Inertia + React projects:** with `@inertiajs/react` it writes the
  `Index`, `Create`, `Edit` and `Show` pages (for example `Pages/Fees/Create.tsx`) as `.tsx` or `.jsx`, using the
  project's own input, label, error and button components (found by name and props, or set in `.callgraph/gen.toml`
  `[components]`). Translation calls are added only when existing pages already use a translation hook such as
  `useTranslation()`.
- **Livewire components: class, view and uses linked, `wire:` names checked:** a component class is tied to its
  Blade view (from `render()` or the default naming) and to where it is used (`<livewire:counter>`,
  `@livewire('counter')`, a full-page `Route::get(…, Counter::class)`). In the view, `wire:model` properties and
  `wire:click` / `wire:submit` methods are checked against the class and its Form objects, with `⚠` for a missing
  public method or property (static names only; the magic `$refresh`, `$set`, `$toggle` and `$dispatch` are never
  flagged). `$this->dispatch('x')`, Blade `$dispatch('x')`, `#[On('x')]` and v2 `$listeners` share the key
  `livewire::event:x`, so `--grep` finds both sender and listener. The new `--format livewire` view (also an MCP
  framework view) lists per component its view, uses, route, properties, actions, events, the validation rules from
  `#[Validate]` / `rules()` and the warnings, and ends with a line for names built at run time;
  `<livewire:is :component="$x">` is noted there, not counted as a use. `trace Counter` and `trace livewire:counter`
  show the component's chain. Volt components are not supported yet.
- **Filament admin panels:** a resource is shown with its `$model`, the `getPages()` pages with their URIs under the
  panel path, the `form()` fields (also inside `Section`, `Grid` and `Tabs`), the `table()` columns, filters, actions
  and bulk actions, and the `getRelations()` relation managers; standalone pages, widgets (with the models they
  query) and panel providers (id, path, resources) are listed too. The checks are conservative: a form field or
  table column that is not a column, fillable, cast, accessor or relation of the model is flagged only when the
  model's migration was found, and a relation manager or `->relationship('x')` naming a relation the model lacks is
  flagged. The new `--format filament` view (also an MCP framework view) ends with a line for names built at run
  time; `trace PostResource`, `trace filament:posts` or the model name show the chain, and
  `--grep filament::resource:Post` finds the resource. Filament 4 Schema classes are not supported yet. The cache
  format changed again for Livewire and Filament; existing caches are rebuilt automatically.
- **More views say what they skipped:** like `--format forms`, the `routes`, `inertia` and `props` views end with a
  line per reason, such as a route name built at run time, a page name that is not a literal or a `v-bind` object
  (`? 2 skipped: <reason> (a.vue L3, b.vue L9, +N)`), instead of silently leaving the item out.
- **`next` suggestions can learn from your own choices (opt-in, local only):** with `CALLGRAPH_NEXT_LEARN=1`, on top
  of `CALLGRAPH_NEXT=1` or `--next`, the suggestions are re-ordered from the accept / backtrack log that callgraph
  keeps in the project's `.callgraph/results/` folder; nothing leaves the machine. Only the rule-based suggestions are
  re-ordered or dropped, never new ones invented. With little data the order is exactly the rule order; a kind of
  suggestion that is often followed by a backtrack moves down or is dropped, and when none is confident enough no
  `next` line is printed. Off by default; unset the variable to turn it off. The new `callgraph next --eval` replays
  the local log and reports how the learned order would have done against the rule order (top-1 hit rate, mean
  reciprocal rank, backtrack rate), with a note when there is too little data.
- **`CALLGRAPH_COUNT=1` turns the anonymous daily count back on despite `DO_NOT_TRACK`:** `DO_NOT_TRACK` is shared
  with other tools, so this explicit opt-in lets callgraph's daily count run anyway. `CALLGRAPH_TELEMETRY=0`,
  `CALLGRAPH_UPDATE_CHECK=0` and CI still turn it off, `CALLGRAPH_COUNT=0` keeps it off, and the opt-in telemetry is
  not affected (it stays off under `DO_NOT_TRACK`).

### Changed

- **Vue emit keys belong to their component:** an emit is now `Card.vue::emit:save` instead of `vue::emit:save`, and
  a parent's `@save="h"` / `v-on:save` on `<Card>` is an edge to the same key, so `--grep 'Card.vue::emit:save'` shows
  both the emitting code and the parents listening to it. Native DOM events and dynamic `@[ev]` get no edge. The
  cache format changed; existing caches are rebuilt automatically on the next run.
- **Vue template expressions are analysed like the script:** calls in `{{ }}`, `:x`, `@x`, `v-if` and `v-model` get
  the same categories as in `<script>` (a `const store = useX()` binding, imports, built-ins), inline handlers like
  `@click="a(); b++"` are read, optional-chain calls (`a?.b()`) are found and dynamic calls (`handlers[name]()`) are
  marked. `v-for` items and slot props are local names, so `item.open()` is no longer listed as a call. An expression
  that cannot be parsed falls back to the previous name-based reading.
- **`useContext(X)` points to the context, not to React:** it is now an edge to `react::context:<file>::X` instead
  of `react::useContext`. The cache format changed again; existing caches are rebuilt automatically.

## [1.1.1] — 2026-11-18

### Added

- **A short impact view with `--compact`:** `--grep … --depth N --compact` prints the callers level by level, one line
  per file (`path: A()  L12, B()  L40 ← target`, wrapped at about 160 characters), so a wide impact analysis stays
  short. Route registrations show their actual code, for example
  `L5 Route::delete('songs', [SongController::class, 'destroy'])->name('songs.destroy')`. When all entries of a file
  point to the same target, `← target` is printed once, right after the file name. Over MCP it is the `find_callers`
  parameter `compact: true`.
- **`locate` understands a plain sentence:** write the task as you would say it. Common English and Hungarian filler
  words (hol, a, az, hogy, …) are ignored and listed as `ignored: …` in the header; quoted phrases are still searched
  as phrases. Matches in translation files (Laravel lang files, JSON/TS dictionaries, `.po` / `.xliff`) count much
  less, so a code file whose name or symbol matches ranks above them. When most words match only UI text, the header
  suggests adding the English code name; when nothing matches in code, it says so (`no code match`) and keeps the
  list, which helps if you are looking for a UI label.

### Changed

- **`--grep` / `find_callers` finds exactly the name you give:** `execute` no longer matches `executeCommand`, and
  `store` (a method) no longer matches the class `Store`. A class name still finds its qualified calls (`SongService`
  matches `App\Services\SongService::x`). For the old "contains" search use a regex, for example `'.*execute.*'`;
  regex and `Type::method` patterns stay case-insensitive.
- **Cleaner call lists for Go and Rust:** in Go outlines a call on the method's own object shows as a plain method
  name (like PHP `$this->x`), and other calls as `Type::method`. In Rust, a call through nested fields
  (`self.a.b.m()`) is no longer listed as a certain caller in `--depth`; it appears only with `--guess`.
- **`update` / `callgraph.sh update [--dev]` reminds you to reconnect MCP:** after a successful update it prints a
  note that a running MCP server keeps the old version until you reconnect it (Claude Code: `/mcp`, then Reconnect).

### Fixed

- **`--grep Type::method` and `--depth N` find callers that were missed:** Python calls through `self.` / `cls.`
  and Go calls on the method's own object, typed parameters, typed local variables (also multi-value assignments)
  and method chains. Before, the result could say that nothing calls the method, or the level-2 list in Python could
  come back empty.
- **`--depth` lists every route to an action:** a routes file with several `[Controller::class, 'method']` routes
  showed only the first at level 2, and two routes to the same action showed only one; now each is listed.
  `--grep 'Ctrl::m' --depth N` on the controller action itself lists its route registrations at level 1; before, it
  said there were no callers. When a short `Ctrl::method` pattern matches same-named classes in several namespaces,
  each level-1 route row names its fully-qualified target, in the normal and `--compact` views.

## [1.1.0] — 2026-11-17

### Added

- **Blade templates (`.blade.php`) are analysed as their own language** (before, the result was empty): one view per
  file, named like `admin.users.index`, with sections, pushes and slots as line ranges; `@extends` / `@include` /
  `@each` / `<x-…>` / `<livewire:…>` resolve to the view files, so the callers of a layout list the views extending
  it; `@props` show as properties; PHP inside `{{ }}`, `{!! !!}`, `@php` and directive arguments is analysed;
  `@if` / `@foreach` … appear as control flow; `route('x')` links to the Laravel route
  (`→ POST /users · Controller@method`, unknown names are flagged); `__()` / `@lang` take part in the i18n check; and
  a "rendered by" line lists the `view('…')` calls in controllers.
- **MCP `undo` tool:** restores the last change made by `generate` or `rename` — one file when a file is given,
  otherwise the whole last group of changes. The history is multi-step: each call steps one change further back
  (before, two undos in a row toggled the last change). Like `generate` and `rename`, it only exists when the server
  runs with `--generate` / `CALLGRAPH_GENERATE=1`, and it is marked `readOnlyHint: false`.
- **`rename term <old> <new>`: rename a whole concept in every spelling:** `rename term post article` changes the
  word in PHP, JS, TS and Vue code wherever it appears as a whole word, keeping the case and plural: `Post` / `post` /
  `posts`, `post_id`, `StorePostRequest`, `/posts/{post}`, `admin.posts.index`, `Posts/Index.vue`. Plurals with
  `-s`, `-es` and `-ies` are formed automatically; an irregular one is given as `person/people`. Files whose path
  contains the word are moved, and if the migrations create tables (also pivot tables) or `*_id` columns with the
  word, a new reversible migration renames them (`rename_post_to_article`); existing migrations are not touched.
  Skipped: all-caps words (`POST`), HTTP-verb calls (`->post(`, `Route::post(`, `postJson(`), `vendor` and
  `node_modules`. A quoted word in value position that may be an HTTP verb (`'method' => 'post'`) is only flagged,
  not changed. `--dry` shows the whole plan (files moved, changes per file, flagged strings, the migration), and one
  `undo` reverts everything, including the new migration. Over MCP it is the `term` kind of the `rename` tool.
- **`gen` previews and more placement options:** with `--into` / `--replace`, `--dry` first prints where the code
  would go, e.g. `→ app/Pay.php::Pay after charge (L41)` or `→ f.vue: script L12-14`, and `--diff` shows a
  `--replace` as a short unified diff without writing anything. For PHP `--into`, `--before <method>` and `--at L<n>`
  place the code before a method or at a line (an `--at` outside the class body, e.g. on the `{` line, is rejected
  upfront with the body's line range), and `--upsert` turns an `--into` of an existing method into a replace (with
  `--expect`, the expectation is checked when the member already exists). Vue `--into file.vue::template#id` (or
  `::#id`, `::.class`) appends inside that template element, the expression being read as template markup, and
  `--replace file.vue::script` / `::template` / `::style` replaces the whole content of that section (the tags stay),
  with no line range that can go stale. The MCP `generate` tool got `before`, `at`, `upsert` and `diff`.
- **`gen` PHP: traits, anonymous classes and Laravel class names:** `use:HasFactory,Notifiable` under a type writes
  `use HasFactory, Notifiable;` inside the class body (`c:Post<Model> > use:HasFactory + +comments():HasMany{…}`).
  `a:<Migration> > +up():void{…}` writes an anonymous class, `return new class extends Migration { … };`, as in
  Laravel migrations. In a Laravel project (`laravel/framework` in `composer.json`) common framework classes such as
  `Model`, `Schema`, `Blueprint`, `Route`, `Request`, `Rule`, `Builder`, `HasMany` or `RefreshDatabase` are imported
  without `use:`; names that exist in several packages (e.g. `Response`) still need `use:`.
- **`gen` PHP statements outside a class: `php{ … }` and `raw{ … }`:** `php{ Route::get('/posts',
  [PostController::class, 'index']); }` writes plain PHP code. With `--write routes/x.php` it creates the file (adding
  `<?php` and the imports), with `--into routes/web.php` it appends to the end of the file or goes to `--at L<n>` /
  `--after L<n>`, and with `--replace bootstrap/app.php:L14-L16` it replaces that line range or a method. The code
  takes the indentation of the line it goes at or replaces, and an empty `php{}` with `--replace file:La-Lb` deletes
  the lines. `raw{ … }` writes the text exactly as given, e.g. a Blade view with `--write
  resources/views/app.blade.php`; Blade files are not PHP-syntax-checked.
- **Vue props from interfaces, defaults and `defineModel`:** `defineProps<Props>()` now resolves a local `interface`
  or type alias (including `extends` and `A & B`); `withDefaults` defaults are shown as `type $name = default` and the
  prop is not marked required; `defineModel` appears as `model:` in the outline and as a `model` section in
  `--format api`. A type-only `defineEmits` now shows its real line.
- **Kotlin support (`.kt`, `.kts`):** classes, data/sealed/enum classes, objects and companion objects, interfaces,
  top-level and extension functions, `suspend` and `@Composable` functions, properties (including `by lazy` and
  `by viewModels()`), calls with receiver type resolution, `::ref` / `Type::name` references and control flow.
  Categories cover Compose (views, modifiers, API), coroutines, Android and the Kotlin standard library;
  `*.gradle.kts` files are marked as Gradle build scripts. `hiltViewModel()`, `viewModel()` and `by viewModels()` are
  injection edges, and calls on the view model resolve to its type. Hilt `@Inject constructor`, `@Provides` and
  `@Binds` show what is injected and which method provides a type. `NavHost` `composable("route") { Screen() }` and
  `navController.navigate("…")` are navigation edges (type-safe routes too, `navigate(Detail(…))` /
  `composable<Detail>`), also when the `NavHost` is in another file. Callers of an interface method and of its
  implementations see each other. Android projects get a profile (ui / view model / data / domain / di layers;
  `*.gradle.kts` is not counted as app code), and Kotlin appears in the usage statistics. `!!` does not hide the
  receiver of a call, `*Test.kt` files and `androidTest` folders count as tests in `locate`, and method bodies are
  filtered correctly (comments, raw strings).
- **Swift callbacks, protocols and navigation:** a method reference passed as a callback argument (`Composer(onSend:
  vm.send)`) is a call of that method. A closure stored in a callback property (`socket.onFrame = { … }`) is linked to
  where the property is invoked. Callers of a protocol method and of its implementations see each other (`via`), and a
  conformance declared in an `extension` counts. `.environment(store)` / `.environmentObject` are injection edges, and
  views built in `navigationDestination`, `sheet`, `fullScreenCover`, `popover` or `NavigationLink` are navigation
  edges. Receiver types are taken from `@State`, `@Bindable`, `let x: T`, `@Environment(T.self)` and parameters. A
  reference passed positionally (`.onChange(of: x, vm.changed)`) or via `#selector(…)` is a reference call; key paths
  are not calls. SwiftData `@Query var items: [Item]` is a model edge and `modelContext` calls are categorized. Each
  view in a `navigationDestination { switch … }` is a navigation edge, generic views (`List<Item>(…)`) count as
  component uses, and actor methods resolve. A call through a property chain that spans files
  (`self.store.session.user.load()`) resolves to the method of the last property's type. The method that invokes a
  stored closure (`onFrame?(…)`) is listed as a direct caller of the closure's callees, as `via <Type>::<property>`;
  these callers and callers resolved across files (Kotlin routes, Swift property chains, Rust trait bounds) are shown
  at the first level of the callers list, under "called through a stored closure or resolved across files".
- **`callgraph mcp --allow <dir>`:** lets the MCP server read an extra folder, e.g. a sibling `../android`. Repeat
  the flag or set `CALLGRAPH_MCP_ALLOW`; by default the server stays restricted to the project root.
- **Rust: function references and more receiver types:** a function or method passed as a value (`.map(Self::parse)`,
  `.and_then(Foo::new)`, `.map(helper)`) is a call. Receivers typed by a generic bound (`T: Trait`, `where`) or by a
  method's return type (`self.make()?`, `Type::open().unwrap()`) are resolved. Loop variables (`for b in self.bars`),
  `if let Some(x)` / `while let` / `match Some(x)` bindings and iterator-closure parameters (`items.iter().map(|x|
  x.name())`) get their element type, so their method calls resolve; with `T: A + B` the trait that declares the
  method is used, also when the traits are declared in other files. `#[test]` / `#[tokio::test]` functions and
  `#[cfg(test)]` modules are marked as tests, `Some` / `Ok` / `Err` / `Box::new` / `Default::default` no longer
  clutter the call list, and calls of a local closure are marked dynamic. Callers of a trait method and of its
  implementations see each other in both directions (`via`).
- **JS/TS: functions passed as values are callers:** a function handed over as a call or `new` argument, an array
  element or an object property value (also shorthand), e.g. the handler in a route table `guarded(api.listX)`, is a
  reference edge marked `(ref)`. It shows in callers lists, counts for `--depth` / impact, and the function no longer
  looks like it has no callers. This covers functions of the same file, local imports, object-literal methods and
  members of a namespace import (`import * as api`); package functions are not counted.
- **More JS/TS imports resolve to files:** tsconfig `extends` (a string or an array, also chained) and `references`
  are followed, a `paths` entry may have several targets and a `*` in the middle (the longest matching prefix wins),
  and `resolve.alias` in `vite.config.*` / `vitest.config.*` is read (an object or `[{find, replacement}]`, with
  `fileURLToPath(new URL(…))` or `path.resolve(__dirname, …)`). An alias is used only if its target exists. So imports
  like `@shared/api` or `@kit/…` find their callers and `deps` no longer reports them as missing packages. Imports
  without an extension also find `.tsx`, `.jsx`, `.mts`, `.cjs`, `.cts` files and `index.vue` / `index.tsx` /
  `index.jsx` / `index.mjs`, and `./a.js` in a TypeScript project resolves to `a.ts`. Import resolution is faster
  too: each folder is listed once instead of checking every candidate file.
- **PHP: `X::class` references:** `X::class`, a callable pair `[X::class, 'method']` (`X::method`) and an invokable
  controller in `Route::get($uri, X::class)` (`X::__invoke`) are reference edges marked `(ref)`, resolved through
  `use` and the namespace. `--grep X`, `locate X` and `--depth` now also find the routes, config entries and bindings
  that name the class.
- **PHP: calls resolve through docblock types:** a variable or property typed only in a docblock now leads to the
  right method, so its callers are found (before, `--grep 'Model::method'` could find no callers there). Read:
  `@mixin` on a class (Laravel API resources: `$this->m()` that the resource does not define goes to the model's
  `m`, except the resource's own helpers), `@var` above an assignment or a `foreach` (also element types such as
  `Collection<Post>` or `Post[]`), `@property` / `@property-read`, `@param` of an untyped parameter, `@return` and
  `@method`. Native type declarations win, and only a single unambiguous class is used (`?Post` / `Post|null` count).
- **Full Laravel route table with `--format routes`:** on a Laravel project every route is one row with its method,
  full URI, action, `name=`, `[middleware]` and `file:line`, with the prefix, name and middleware of groups inherited
  through nesting. The same table feeds `--format ziggy`, `inertia` and `forms`. Routes generated in a loop from a
  literal config array (`foreach (config('catalogue.pages') as $name => $page) Route::get($page['uri'],
  …)->name($name)`) are expanded into real rows and are no longer dynamic: `ziggy` knows their names, and `inertia`
  knows their pages (a page component named in the config that does not exist is flagged). The stored route data is
  rebuilt once, quietly.
- **Laravel wiring the framework makes:** calls that only exist through Laravel now link to their target, so the
  callers of the target list them: an Eloquent local scope call (`Product::query()->stocked()`, `Product::stocked()`)
  goes to `scopeStocked`; an event dispatch (`E::dispatch(…)`, `event(new E)`) to its listener (found by
  `handle(E $e)`, `Event::listen` or the `$listen` array); `Job::dispatch(…)` to the job's `handle`;
  `->notify(new N)` to `N::toMail`; and `Model::observe(O::class)` / `#[ObservedBy]` to the observer's methods.
- **`--format inertia` flags props that are never passed:** a page that declares a required prop which no render
  site and no `HandleInertiaRequests::share` key provides gets a `! never passed: x` line. The stored graph is rebuilt
  once, quietly.
- **PHP config and lang files outline as key paths:** a `config/*.php` or `lang/*/*.php` file that returns an array
  shows its keys as paths with their line numbers (`pages.home.uri = '/'`).
- **Rust CLI and library profile:** a crate with `main.rs`, `lib.rs` or `bin` targets gets a profile with its entry
  points, `src/<module>` folders as module layers, and workspace members listed. `tests`, `benches`, `examples` and
  fixture or golden-sample folders no longer make the project look like a web, Vue or SwiftUI project.
- **TypeScript interface members as properties:** the members of an `interface` are listed as properties, optional
  ones with `?`.
- **Broken links in Markdown and HTML are marked:** a relative link to a missing file, or a `#anchor` with no
  matching heading, shows `⚠ missing`.
- **Locked versions in `package.json` / `composer.json`:** the outline shows the locked version next to each
  dependency key.
- **Translation keys with `--format i18n`:** for a lang file it shows which keys are missing in the other locales and
  which are unused; for a key (`lang/en.json::board.title`) where it is used and its value per locale; for source code
  which used keys do not exist (`⚠ missing in hu.json`). Covers lang JSON and PHP files and `$t` / `t` / `trans` /
  `__` / `@lang` / `Lang::get` usages. Dynamic keys (`` `x.${y}` ``, concatenation) are never reported missing, and
  sentence-style keys (Laravel's "strings as keys") are never reported unused. TS / JS dictionary modules (`export
  default { … }` in `locales/en.ts`, `i18n/de.ts`) are language files too: missing, unused and unknown keys are
  reported for them, and their outline shows the key tree. With a project's own `t()` wrapper (a local module over
  `vue-i18n` or `i18next` that exports `t`), `t('a.b')` calls in scripts count as key uses. Keys are shown whole, with
  a shared prefix written once (`a.b.{c, d}`), and the view is fast in projects without translation files.
- **Stylesheet class usage with `--format classes`:** shows which templates and components use a class, and a lenient
  list of unused classes (dynamic class building and Tailwind utilities are never reported). Lang files, stylesheets
  and `$t(…)` calls also get a short hint in the outline, and the MCP `framework_view` tool got `i18n` and `classes`.
- **MCP `guide` tool with a `topic`:** the optional `topic` parameter (e.g. `{topic: "php"}`) returns one detail file
  of the skill instead of the core manual, so clients that only use MCP can read them too. Topics: `php`, `blade`,
  `js`, `jsx`, `vue`, `css`, `rust`, `swift`, `kotlin`, `python`, `go`, `gen`, `mcp`, `reference`.

### Changed

- **JS/TS/Vue file keys are relative to the project root:** the file part of a key (`ui/src/x.ts::fn`) is relative to
  the nearest folder with `.git` or `.callgraph` (without one, the topmost folder of the package / workspace), with
  `/` on every platform. In a monorepo a file has one key, so `--grep 'ui/src/x.ts::fn'` finds its callers in every
  package; before, each importing package saw its own relative key. Single-package projects keep their keys. The
  stored graph is rebuilt once, quietly.
- **Shorter skill, details per language:** the agent skill is now a much shorter English core `SKILL.md` plus detail
  files in `ref/` (php, blade, js, jsx, vue, css, rust, swift, kotlin, python, go, gen, mcp, reference) that the agent
  reads only for the languages of the project. Kotlin, Blade and React (`ref/jsx.md`: components, hooks, current
  limits) are covered in the skill for the first time. `self-update` installs the new layout.
- **Less noise in the framework views:** `--format events`, `middleware`, `validation`, `jobs`, `providers` and `di`
  match their patterns only at the right place, so e.g. `config` or `response` no longer show up as events, while
  `X::dispatch` and `Event::listen` are listed. The middleware label is no longer glued to its target, and validation
  only counts strings that are real rule lists. References are not calls in these views, so
  `belongsTo(Event::class)` is not listed as an event dispatch.
- **Laravel views show the wiring:** `--format events` lists `wired` lines (dispatch site → listener) and `observer`
  lines; `jobs` lists the `queued` classes (`ShouldQueue`) and `wired` lines for jobs and notifications, and no longer
  lists event dispatches; `middleware` shows which routes use each middleware; `providers` counts registration calls
  only inside service provider classes, so a model's `boot` or a query's `bind` (e.g. in tests) is not listed.
- **Cleaner rows in the outline and views:** enum and constant reads in PHP show as `const_use` instead of
  `external_call`; `--format routes` rows no longer end in `@ __top__::__top__`, and Vue method index rows no longer
  carry `[private]`.
- **Single-file output uses a relative path:** when a `show` output contains the project path only once, the `FILE`
  path is relative and there is no `root:` line, so it can be copied into the next call.
- **Stories count as tests:** story files (`*.story.*`, `*.stories.*`) and `stories` / `storybook` folders are tests
  in the project profile, not pages.
- **The Laravel form check follows `form.transform(...)`:** `--format forms`, the `form:` lines and the form ↔ rules
  check of the `laravel:` generator now check the keys the transform returns; with a `...data` spread, the form
  fields plus the added keys. A form submitted with a chained `form.transform(…).post(…)` is found too, also when the
  chain spans several lines (`form` / `.transform(…)` / `.post(…)`).
- **The Laravel preset picks form components more carefully:** a component only gets a role if it has the prop that is
  bound (an error-state block is no longer used as the field error). A field wrapper component (label + error + slot,
  e.g. `FormField`) wraps each field, and textarea and checkbox components are used for `text` / `bool` fields; the
  `.callgraph/gen.toml` keys are `field`, `textarea` and `checkbox`. The preset also finds form components behind a
  tsconfig `paths` / Vite alias (e.g. `@ui` pointing to a separate UI package), including the ones named in
  `.callgraph/gen.toml`, preferring components that existing pages already import.
- **Clearer marks in the output (all languages):** reference calls are marked `(ref)` in the outline, `--grep` rows
  and callers. Test functions get `[test]`; a module of only tests gets `[tests]` and is collapsed to a count line.
  Injection, navigation and callback-wiring edges show their kind (`inject`, `nav`, `wire`) in the category column.
- **`gen` is faster in large PHP projects:** unknown type names are resolved with a single project walk (before: one
  walk per unresolved name), each project file is read at most once per call, and the Laravel preset reads
  `composer.json` once.
- **Shorter MCP usage errors:** a usage error of `generate`, `rename` or `undo` over MCP no longer appends the whole
  usage text; the CLI is unchanged. The `generate` tool description is shorter too — the grammar is in the guide and
  in the skill's `ref/gen.md` (MCP: `guide` with `topic: "gen"`).
- **The `laravel:` preset writes through the `gen` generator:** FormRequests, controller methods and Inertia/Vue pages
  now follow the same formatting as `gen` itself: PHPDoc `@return array<string, list<string>|string>`, Vue pages with
  `function submit()`, long tags wrapped one attribute per line, the `@inertiajs/vue3` import first, and
  `const props =` only where the script uses it. Ziggy is detected from the `composer.json` / `package.json`
  dependency lists instead of a text search.
- **Stylesheet calls and JSON keys in the outline:** CSS/SCSS calls (`var()`, `@include`, functions, `@extend`) appear
  under their rule and are found by `--grep`; a `var(--brand)` call is listed as `var(--brand)` and is found both as
  `var` and as `--brand`, and functions such as `translateY`, `blur` and `scale` are no longer hidden. A JSON file
  without methods gets a short key index in the method index (top keys with child counts, runs of scalars collapsed).
  `--format summary` counts keys, sections or rules instead of "0 methods" for JSON, Markdown/HTML and stylesheets.
- **More accurate SCSS outline:** `&--#{$x}` and `.span-#{$i}` keep their full selector name; multi-line selectors and
  mixin parameter lists are read correctly; `@mixin` without parentheses and `@include x;` (a call) work; calls in
  comments and selector headers are no longer reported; a reassigned `$var` in the same scope is a write, not a second
  constant; trailing `//` comments are recorded. CSS and SCSS now share one engine.
- **Markdown links merged:** the outline lists the same link target once, with `×N`.
- **No repeated tip over MCP:** the closing 💡 tip line is no longer added to every MCP answer (the CLI keeps it).
  The skill now also recommends callgraph for the structure of md, json, css, scss and html files.
- **Compact Vue outline:** props are listed once (a `defineProps<X>` interface that repeats the component's props is
  no longer a separate block), emits and models take one line each (`emits (N): a, b, …`, `models (N): name: Type`),
  a prop default longer than the line is cut with `…`, and `component_use` paths with a shared folder are written
  once (`dir/{atoms/A, organisms/B}.vue`). The outline of a large component is much shorter.
- **A large single-file outline is compacted before the method index:** above the output limit, the outline is first
  shown in a compact form (no comments, constants and properties wrapped, call lists capped at 8 with `… +N`, every
  member kept); the method index comes only if even that does not fit. `--full` shows the whole outline.
- **Grouped callers in the one-line `--grep` view:** when a `--grep` output is over the limit and falls back to one
  line per call, each file is a single header line with its callers under it (`Cont::caller  L12, L40 │ code`); a
  target that is the same for every row is shown once at the top (`← target`).
- **Shorter `--depth` output:** from level 2, test and story callers collapse into one line
  (`tests/stories: N callers in M files`) when there are other callers too, and the whole output is cut at the output
  limit with a `⚠` line on how to narrow it. `--full` lists everything.
- **Multi-file `--format summary` shows the folder:** rows of the same folder are grouped under a `folder/` header
  line; a lone file shows its relative path. Above the output limit, a summary shows per-folder totals instead
  (`dir/  N files · C containers · M methods`, small folders list their files), so a large project fits in a much
  shorter answer; `--full` shows every file.
- **Swift project profile:** folders such as Features, Core, Shared, Networking, UI and Persistence get layers; an
  `@Observable` / `ObservableObject` class is a store candidate, `View` conformers are views, and `Codable` /
  `Identifiable` types are models. More Swift and Foundation built-ins are categorized (`pow`, `defer`, math
  functions, `os_log`, UIKit and Foundation types).

### Fixed

- **Literal `import('…')` is a use:** a dynamic `import('./x')` or `import('pkg')` with a fixed string in JS, TS or
  Vue now links to the file or package, so `deps` no longer reports such packages as unused and the importing
  component lists the files it loads.
- **`deps`: test environment packages are tooling:** `jsdom`, `happy-dom`, `jest-environment-*` and `@vitest/*` are
  no longer reported as unused.
- **Vue: methods on `computed(…).value` are not Vue API calls:** with `const x = computed(…)` or `ref(…)`, a call such
  as `x.value.filter(…)` is a plain call on the data, no longer reported as a Vue API call.
- **`--grep` shows the matching line of a chained call:** for a call chain spread over several lines, the shown
  source line is the line of the match, not the first line of the chain.
- **An unknown `--option` is an error:** a mistyped option of an analysis now stops with the usage text instead of
  printing raw JSONL output.
- **The `laravel:` preset syntax-checks generated `.ts`, `.js` and `.html` files before writing:** before, only PHP
  and Vue files were checked.
- **Module paths of JS/TS files outside a project:** a file with no `package.json`, `tsconfig` or `jsconfig` above it
  got module paths like `home/…`; the path is now relative to the file's folder.
- **Rust: the crate's own modules are own code:** `mod x;` and inline `mod` paths no longer count as a package.
- **`--grep <Component>.vue --depth N` follows template usage at every level:** it was empty from level 2
  (also on Windows).
- **Laravel routes in controller groups appear in `--format routes`:** routes inside
  `Route::prefix(…)->name(…)->middleware(…)->controller(X::class)->group(…)` (also with an arrow function and nested
  groups) are listed, and a string action such as `'index'` becomes `X@index`.
- **Laravel routes registered in a loop:** a route with an interpolated name (`->name("{$code}.x")`) makes
  `route('en.x')` "dynamic, not verifiable" instead of unknown, and a helper outside `routes/` that registers such
  routes is pointed out. The same applies to groups with a computed prefix or name
  (`Route::prefix($code)->name($code.'.')->group(…)`, config-driven loops) in `--format ziggy`.
- **Typed one-line `defineEmits` is read:** `defineEmits<{ login: []; save: [id: number] }>()` on one line now
  produces the emits list (`--format api`).
- **No false calls from template-literal text in Vue attributes:** text inside a template literal of a bound
  attribute (`` :title="`… név (pl. …)`" ``) is no longer read as a call (accented letters were the trigger).
- **`--format forms` no longer drops forms silently:** a form submitted to a computed URL (`form.post(path.value)`) is
  listed with its route marked unknown/dynamic; a form whose target is a URL or route name missing from the route
  table (e.g. a package or auth-scaffolding route) is listed with `? not in the route table`; and the forms that are
  still skipped are summed up at the end with the reason and their file and line (`? 2 skipped: <reason> (a.vue L3,
  b.vue L9)`). A template string or `#` inside the `useForm({…})` object no longer breaks reading the fields.
- **Optional read-guard hook ignores writes:** an output redirect or heredoc is not a read any more, so
  `cat >> f`, `cat > f <<EOF` or `2>f` on a large source file is no longer blocked; `cat f` and `cat < f` still count.
- **Optional callgraph-first hook accepts a folder as `--project`:** a callgraph run with `--project <folder path>`
  (e.g. a git worktree), not only a registered project name, now counts for the files in it, so the hook no longer
  says that callgraph has not run on that file.
- **`--grep useX --depth N` skips destructured values:** uses of a value destructured from `useX()` are no longer
  listed as calls of `useX`.
- **`callgraph.sh rename` works:** the wrapper script now forwards it (the help already advertised it).
- **The `laravel:` preset follows the project and the migration:** it writes `<script setup lang="ts">` with typed
  props in a TypeScript project even without existing `.vue` files, and reads the migration column type: `text`
  columns get no `max:255`, `string('x', 100)` gets `max:100`.
- **`locate` caller counts stay within the language family:** a Vue function no longer counts the PHP callers of a
  same-named method.
- **Swift: an `Extensions` folder is own code:** a folder named `Extensions` with Swift files was treated as vendor.

### Removed

- **Hungarian skill variant and `skill-sync`:** the skill and the MCP guide are English only; the CLI output language
  is unchanged (`callgraph set-lang hu`, `CALLGRAPH_LANG`). `callgraph skill-sync` is removed, `set-lang` no longer
  rewrites `SKILL.md`, and `self-update` deletes the old `skill-i18n/` folder.

## [1.0.2] — 2026-11-16

### Changed

- **The `root:` line shows the git branch:** the `root:` line at the top of multi-file outputs (and `locate`) now ends
  with the branch of the project root, e.g. `root: /x/app (branch: feature/z)`; on a detached HEAD it shows
  `detached <sha7>`, and without git it is unchanged. An agent sees at once when it looks at another checkout than the
  one where the branch was switched (a `--project` alias pointing to another clone or worktree, an MCP server started
  in another folder).

### Fixed

- **Short `::method` selector works in a multi-selector call:** `callgraph.sh src/Sample.php::alpha ::beta --body`
  now shows both bodies; `::beta` reuses the file of the previous selector. Before, it answered "Not found: <root>/".
  A `::method` with no file before it gives a clear usage error, and the help lists the form.

## [1.0.1] — 2026-11-16

### Fixed

- **Laravel route files loaded from a group keep the group's prefixes:** a file loaded with `->group(base_path('routes/admin.php'))`,
  `->group(__DIR__.'/admin.php')`, a `require` inside a group, or a group in the `then:` closure of `bootstrap/app.php`
  now inherits the group's URI prefix and route-name prefix. Existing chained names like `admin.reports.show` are no
  longer reported as unknown by `--format ziggy` (false alarms), and `rename route` checks names the same way.
- **Unnamed routes in a named Laravel group get the group's name:** a route without its own `->name()` inside a named
  group now gets the group's combined name, like Laravel does (`Route::prefix('x')->name('a')->group(fn () =>
  Route::name('.b')->group(fn () => Route::get('/', ...)))` gives `a.b`), so `route('a.b')` is no longer reported as
  unknown by `--format ziggy`. A route file that is `require`d but left out of the scan (typically a gitignored,
  local-only file, e.g. `if (app()->isLocal()) require __DIR__.'/local.php';`) is read from disk and its routes count.

## [1.0.0] — 2026-11-16

### Added

- **Package recognition (composer, npm, yarn, pnpm, bun):** callgraph reads the manifests and lock files (offline) and
  `callgraph.sh profile` shows a `stack:` line with the notable packages and their locked versions (the declared range
  without a lock, marked); the MCP startup profile gets a compact version of it. `profile --packages` lists every
  direct composer / npm dependency (installed and declared version, dev flag).
- **See which package a call goes to, and where a package is used:** in the outline, calls into a dependency are
  grouped under the package's short name (`guzzle: GuzzleHttp\Client::request`), the JSON output has a `package`
  field (versions once per file), and `locate` gives a "package" reason. `callgraph.sh uses <package> [--calls]` (MCP
  `package_usage`) lists per API symbol how often it is used and the first file; `(type)` marks an import without a
  call, `--calls` lists every call line.
- **`callgraph.sh deps`** (MCP `project_profile` with `deps: true`): probably unused, missing and dev-only composer /
  npm dependencies, one line each with a short reason. A false alarm can be silenced with `deps-ignore <name>` in
  `.callgraphignore`.
- **Inertia pages:** a PHP `Inertia::render('Board')` call links to its page file (`Pages/Board.vue`), the page's
  outline gets a `rendered by:` line, and `show . --format inertia` lists each page with its render sites and props,
  marking a missing page file or props the page does not declare in `defineProps`, plus the pages never rendered.
- **Laravel routes and Ziggy:** callgraph reads the route table from the loaded `routes/*.php` files (groups,
  resources, names, the `/api` prefix). A Vue / JS `route('events.show')` call in the outline shows the method, URI and
  controller action (or `⚠ no route`), and a controller method gets a `route:` line. `show . --format ziggy` lists
  unknown route names and route files that are never loaded; when some routes have dynamic names, unknown names are
  only marked `?`.
- **Laravel form check:** an Inertia `useForm({...})` form is compared with the validation of the controller action
  it posts to (FormRequest or inline `validate`): a `form:` line under the sending function and under the action
  (fields sent but not validated, required fields not sent, or `N fields ✓`); `show . --format forms` lists them all.
- **Laravel model summary:** under an Eloquent model the outline shows `table:` (the columns from the migrations) and
  `fillable:` lines, relation lines show their target, and `⚠` lines warn about a fillable or cast that is not a
  column. `show . --format models` lists the models, the tables without a model, and a table created twice without a
  drop (a fresh migrate would fail).
- **Fast single-file outlines in Laravel projects:** the outline of one file reads only the route, migration and form
  files it needs and keeps the results in `.callgraph/laravel.bin` (only if `.callgraph/` exists; checked against the
  files' modification time and size, rebuilt automatically, safe to delete). Route files are read in path order, so
  a controller's `route:` lines come in the same order in every view.
- **Code generator `callgraph.sh gen '<expr>'`:** writes PHP classes / members, Vue single-file components (script
  setup, template, style), composables, plain JS / TS modules and full HTML pages from a short Emmet-like expression,
  in the project's style (namespace from `composer.json`, imports from the project, TS or JS, semicolons,
  indentation). In a Vue script `use:{useX}@/composables/useX` is a named import (a bare path becomes one by itself
  when the file only has `export function useX`), `type:Flag{flag:str,on?:bool}` an interface (inline object types
  such as `list<{a:str}>` work too), and `raw{…}` / `const:{a,b}=useX()` write a statement as is.
  Targets: `--write <file>` (new file only), `--into <file>[::Class] [--after <method>]`, `--replace <file>:L<a>-L<b>`
  or `::<method>`, where `--expect <sha256-prefix>` refuses the change if those lines changed meanwhile; without a
  target, or with `--dry`, it only prints the code. It answers with one line per file. The new text is syntax-checked
  before writing (nothing is written on an error), every change to an existing file is backed up to
  `.callgraph/backups/` first (newest 10 per file), and `callgraph.sh undo [<file>]` restores the newest backup.
- **Generator: JS / TS modules and HTML pages:** `mod:util>fn:join(p:list<str>):str{…}+const:MAX:int=10` writes a
  module, `class:Svc<Base>[Iface]>…` a class (members as in PHP: `+` public, `-` private, `#` protected). Everything
  is exported by default, `-fn:` keeps a function private, `!fn:` / `!class:` makes it `export default`; a `.ts` file
  gets types, a `.js` file JSDoc. `--into x.ts[::Class]` adds members, `--replace x.ts::fn` or `x.ts::Class::method`
  replaces one. `html:Title[lang=hu]>(head>…)+(body>…)` writes a full document (doctype, charset, viewport, title)
  with the head shortcuts `meta:description=…`, `link:style.css`, `script:app.js` and `base:/app/`; any element and
  attribute works, and inline `style{…}`, `script{…}` and `comment{…}` are allowed (CSS and JS checked before
  writing). `--into x.html` adds at the end of `<body>` or into `::#id` / `::.class` / `::tag`,
  `--replace x.html::#id` replaces an element.
- **A Laravel feature in one step:**
  `gen 'laravel:Fee[auth,prefix=admin]>create(name:str,amount:int,paid?:bool)+edit+index'` writes the FormRequests,
  controller methods, routes and Inertia / Vue pages together, checks that the form fields match the rules, warns
  about NOT NULL columns without a default that the form does not send, and one `undo` reverts all of its files.
  Without Ziggy (no `tightenco/ziggy` / `ziggy-js`) the pages use plain URLs (`'/notes'`) instead of `route('…')`;
  a `str` field with a long-text name (body, content, description, …) gets a hint to use `:text`. `--expect` without
  `--replace` and `--after` without `--into` give a specific error (`--expect` is the sha256 prefix of the replaced
  lines, not of the whole file), and the help lists the field types.
- **`callgraph.sh rename route|class|method <old> <new>`:** renames across the whole project — route names
  (`->name()`, groups, `'profile.*'` patterns, resource routes via `->names()`, and every `route('x')` in PHP, Blade,
  JS and Vue), PHP classes (declaration, file move, namespace, `use`, type hints, docblocks; `--strings` also rewrites
  string references, `--keep-table` keeps the Eloquent table name) and PHP methods (overrides, resolved calls,
  callable arrays, route actions). Every changed file is syntax-checked first, `--dry` only reports, and one `undo`
  reverts the whole rename.
- **MCP `generate` and `rename` tools (opt-in):** listed only when the server runs with `--generate` or
  `CALLGRAPH_GENERATE=1`; without it the tool list stays exactly as before.

### Changed

- **MCP tool hints:** unlike every other tool, the opt-in `generate` and `rename` tools write files, so they declare
  `readOnlyHint: false` (and `idempotentHint: false`); all other tools still declare `readOnlyHint: true`.
- **Local stats and opt-in telemetry: new command kinds.** `uses` / `package_usage`, `deps`, `generate`, `undo` and
  `rename` are counted as their own commands in the local stats and event log (on this machine, `callgraph.sh
  stats`), and — only if you turned telemetry on — in the daily counts that are sent, still without names, paths or
  code. `callgraph.sh telemetry preview` shows what would be sent; off: `CALLGRAPH_STATS=0` (local),
  `callgraph.sh telemetry off` or `CALLGRAPH_TELEMETRY=0` (sending).

### Fixed

- PHP: a fully qualified name such as `\LogicException` or `\Helper` now resolves to the global namespace, not to the
  current namespace or an import.
- An SCSS file with accented characters before a function call (`// Fejléc háttér`) no longer crashes project-wide
  views such as `locate`, `profile` or the framework views (also in 0.9.5). If a language analyzer crashes on a file,
  only that file is skipped instead of the whole command failing.

## [0.9.5] — 2026-11-13

### Added

- **Local command log**: `callgraph.sh stats --events [--days N]` lists your recent calls (command, client, outcome,
  timing and size bands, how it relates to the previous call, and whether its file / symbol appeared in the previous
  call's output) and the most common command transitions. A "previous output reused" summary shows per transition how
  often the next call's file was the first file listed (`hit1`), the 2nd–5th (`hit5`), a later one (`hit`) or not
  there (`miss`), and whether its symbol was there (`hit` / `miss`). The log stays on this machine (14 days) and
  contains no names, paths or code; the reuse check keeps only the last call's output items, as keyed hashes in the
  local `session.json`, replaced at every call and never sent. Off: `CALLGRAPH_STATS=0`.

### Changed

- **Opt-in telemetry (schema 2)**: if you turned telemetry on, the daily counts now also include command-order
  counts (which command followed which, the gap between them, whether the target was the same file, folder or
  project), session-length bands, the target file's language and size band, and the previous-output bands per
  command transition (`hit1` / `hit5` / `hit` / `miss`, symbol `hit` / `miss`) — still no names, paths, code or
  hashes. You are told once; `callgraph.sh telemetry preview` shows exactly what would be sent.
- The session-start check may suggest sharing usage counts up to 10 times (every 2 days), never after you said no.
- **MCP tools say they only read, and when to use which:** every MCP tool now declares `readOnlyHint: true`,
  `destructiveHint: false`, `idempotentHint: true` and `openWorldHint: false`, since none of them changes anything or
  reaches outside the project, so directories that require these hints (e.g. OpenAI's) accept the server. The
  descriptions of `locate`, `outline`, `search` and `framework_view` now tell the agent which one fits: `outline` with
  `method` lists what that method calls (so there is no separate callees tool) and points to `find_callers` for who
  calls it.

### Fixed

- `callgraph.sh telemetry status` now lists `DO_NOT_TRACK` among the reasons sending is blocked.

## [0.9.4] — 2026-11-12

### Added

- **Session-start check** (optional `SessionStart` hook, `callgraph.sh hook install-session`; the installer
  asks): at the start of a new session it tells you when a recommended setting is off (refresh hook, MCP with
  `--auto-update`, opting in to shared usage counts) or a newer version is out, and your agent asks you before
  changing anything. At most every 2 days and 3 times per item; `hook never <item>`, `CALLGRAPH_RECOMMEND=0`.

- **MCP Registry**: each release now ships `callgraph.mcpb` (an MCPB bundle with the binaries for all
  five platforms) and publishes it to the official MCP Registry as `io.github.GeRiY/callgraph`, so MCPB-aware
  clients (e.g. Claude Desktop) can install the MCP server in one step, without a Rust toolchain.

### Changed

- Update checks and downloads go through `update.callgraph.eu` (falls back to GitHub); anonymous daily
  usage count — see "Anonymous daily count" in the README.
- `telemetry reset` (undecided again, still off) and `hook reset [item]` (undoes `hook never`); `DO_NOT_TRACK=1`
  now also stops telemetry.

### Fixed

- The release zips now keep the executable bit on the binary and scripts, so a manually unpacked
  package runs without `chmod +x` (the installer already set it).

## [0.9.3] — 2026-11-12

### Added
- **HTML files (`.html`, `.htm`):** handled as documents like Markdown — the outline lists the `<title>` and the
  `<h1>`–`<h6>` headings by level with line ranges, `--lines` works, and `--strings` searches the visible text and
  the `title` / `alt` / `placeholder` / `aria-label` / `value` attributes (`<script>`, `<style>` and comments are
  skipped). Broken or unclosed HTML does not stop the analysis.
- **`locate` finds properties and fields:** PHP properties (also `protected $fillable` and promoted constructor
  properties), TS / JS class fields and parameter properties, Rust struct fields, and Swift / Python / Go properties
  are definitions (`property $fillable  L12  ← "fillable" (exact property)`; `fillable`, `$fillable` and
  `Invoice::$fillable` all match); part of the name is a name-part match. A property defined in many files (like
  `$fillable` in every model) does not push the exact class or a rarer term's files down.

### Changed
- **`locate` ranks names that join several terms first:** a definition or file name containing two or more of the
  searched terms (`toggleFavorite` for `toggle favorite`, `PodcastEpisodeController` for `podcast episode`) gets a
  large boost that grows with the number of terms, even when each term alone is too general (the "too general" line
  stays). Definitions in type declaration files (`.d.ts`, `.pyi`) weigh less than real ones and no longer push these
  files to the top.

### Fixed
- **PHP: receivers from the Laravel container are resolved:** `$x = app(Foo::class)`, `resolve(Foo::class)`,
  `app()->make(Foo::class)`, `$this->app->make(Foo::class)` and `App::make(Foo::class)` give `$x` the type `Foo`
  (resolved through `use` and the namespace, like `new Foo()`), and `app(Foo::class)->bar()` /
  `resolve(Foo::class)->bar()` resolve to `Foo::bar`, so `--grep 'Foo::bar'` finds these callers without `--guess`.
  A string id (`app('foo')`) stays unresolved.

## [0.9.2] — 2026-11-12

### Fixed
- **JS / TS literal computed call target:** `o['x']()`, `o["x"]()` and ``o[`x`]()`` now get the same target as
  `o.x()` (the old `[]` target is gone); `o[k]()` stays a `dynamic_call`, a numeric key (`a[0]()`) no longer yields `[]`.
- **`--guess` on a single-level `--grep`:** `--grep 'Type::method' --guess` (and `--depth 1 --guess`) now also lists the
  unresolved, name-only callers, marked with `?` as in the `--depth 2+` view.
- **Single-level `--grep 'Type::method'` footers:** the `(+N unresolved, name-only matches skipped — --guess shows them)`
  and `(N of these callers contain dynamic calls — check them by hand)` lines of the `--depth 2+` view now also appear
  on the single-level view, when there is something to say.

## [0.9.1] — 2026-11-11

### Added
- **JSX component use is a call:** a capitalized JSX element (`<Button />`, `<Button>…</Button>`, `<Ui.Button />`) in
  `.tsx` / `.jsx` / `.js` is a `component_use` call (the same category as in Vue), resolved through the import like an
  ordinary function call, so `--grep 'Button$'` and `--depth` find the component's users; a component defined in the
  same file is an `internal_helper`. `<div>` and other lowercase elements, and fragments, are not calls.
- **Vue `--format api`** lists the component's `props:` (name, type if known, `[required]`) and `emits:`.

### Fixed
- **JSX in plain `.js` / `.mjs` / `.cjs` files** no longer gives `syntax error: Unexpected JSX expression` and an empty
  outline: these files are parsed as JSX-capable (as in CRA / babel / vite projects). `.ts` stays non-JSX (`<T>x` is a
  type assertion there).
- **Namespaced `--grep` pattern** (`App\Svc\Real::m`): a single `\` after an identifier character and before a capital
  letter is read as the namespace separator instead of a regex escape (`\S`, `\R`, `\B` used to match silently
  wrong or fail); `\.`, `\d`, `\w`, `\b` and a doubled `\\` are unchanged. A still-invalid pattern gets a 💡 line
  explaining the doubling. Same for `--depth` and `callers`.
- **`--layer` / `--layers` / `--by-layer` without a path** run on the project root (like `profile`) instead of
  printing the usage line.
- **The `protect` 🔒 mark** now also shows in `--format summary` (and the `stats` header); json, mermaid and dot are
  unchanged.

## [0.9.0] — 2026-11-11

### Added
- **`dynamic_call` marker:** calls whose target is decided at runtime used to be missing from the outline, so the graph
  looked complete where it was not. They are now listed (last, after the other categories) with the called expression
  as the target — PHP: `$obj->$m()`, `$obj->{$expr}()`, `$class::$m()`, `$fn()`, `new $class`, `call_user_func($x)`,
  `app($var)` / `resolve($var)` / `$this->app->make($var)`; JS / TS / Vue: `obj[expr]()`, `new (expr)()`, `import(expr)`,
  `require(expr)`; Python: `getattr(obj, name)()`, `globals()[name]()`, `importlib.import_module(name)`, `eval` / `exec`.
  Literal cases (`obj['x']()`, `app(Foo::class)`, `getattr(obj, 'x')()`) stay ordinary. It is a marker, not a caller
  edge: `--grep`, `--depth` and `locate` ignore it; `--depth` adds a line telling how many of the callers contain
  dynamic calls ("check them by hand"). In PHP, callback parameters typed `Closure` / `callable` and local closures (`$f = fn …`) do not count as dynamic calls, and `($this->invokable)()` on a class-typed property is a plain `Type::__invoke` call. Filter with `--category dynamic_call`. Rust, Swift and Go: not yet.
- **Recovery hints:** an empty or wrong result now tells the next step instead of staying silent. `--grep` with no match
  explains that the pattern is a regular expression on the call target, suggests the name-only pattern
  (`(^|::|\.|->)name$`, `--guess`) and `did you mean: User::find`; `Not found: <path>` and `No such method` add a
  second `Did you mean: …` line (up to 3 similar paths / method names); `--depth` says whether the target does not exist
  or exists but nothing calls it; `--strings` with no match explains the matching rule; `locate` with no match suggests
  name parts, English code names and `--strings`. An unknown `--category` is now an error listing the known categories
  (`Unknown category: … (known: …)`) instead of an empty result. The hints appear in the text output only; json,
  mermaid, dot, stats and the `next` suggestions are unchanged.
- **Recipes in the skill:** a short "Recipes — task → call sequence" section (bug fix, who calls this, unfamiliar
  project, where is this text) in the skill instructions, and the same in 3 lines in the MCP instructions.

## [0.8.0] — 2026-11-11

### Added
- **`--help` in the binary:** `callgraph --help`, `-h` and `help` print the full, current help (English or Hungarian)
  — the same text as `callgraph.sh --help`, now also mentioning Python, Go, `--signatures`, `protect` and the
  environment variables.
- **Python (phase 1):** `.py` / `.pyi` files in the map (tree-sitter): classes with bases and decorators, functions,
  methods (`async`, `@staticmethod`, `@classmethod`, `@property`), constants, `__all__`, docstrings, signatures
  (`--signatures`, `--format api`), imports, categorized calls (`native_python`, `internal_helper`, `static_call`,
  `external_call`), strings, syntax errors, Django / Flask / FastAPI detection. `venv`, `.venv`, `site-packages` and
  `__pycache__` are skipped by default.
- **Go (phase 1):** `.go` files in the map (tree-sitter): structs (fields as properties, embedded types), interfaces,
  type aliases and defined types, functions and methods with receivers (also when the type is declared in another
  file), generics, `const` / `var`, imports (alias, blank, dot), signatures with several return values
  (`--signatures`, `--format api`), categorized calls (`native_go`, `internal_helper`, `static_call`, `instantiation`,
  `external_call`; `go` / `defer` included), strings, doc comments, exported (capitalised) = public, syntax errors,
  Gin / Echo / Fiber / Chi / gRPC / GORM detection. `testdata` is skipped by default (`vendor` already was);
  `_test.go` files rank as tests in `locate`.

## [0.7.0] — 2026-11-11

### Added
- **`protect` lines in `.callgraphignore`:** `protect migrations/` keeps the matching files in the map (fully
  queryable) but marks them `🔒` in the outline, `--body`, `--lines`, `locate` and `--format json` (`"protected": true`):
  protected, read them, don't edit them. Same pattern rules as the exclusions; no `protect` line, no change.
- **Signatures in outlines:** `--signatures` (or `CALLGRAPH_SIGNATURES=1`) prints the compact signature on the method
  line of the outline and the `--grep` caller outlines: `updateOrders(array $ids, bool $notify = false): array  L4-9`
  (where the language provides params / return type). `--format api` now also shows TS / Vue return types, and for PHP
  a more specific DocBlock type (`@return array{updated:int}`, `list<int>`, `@param` shapes), at most 80 characters.

### Changed
- **Non-UTF-8 sources are decoded, not replaced with `�`:** ISO-8859-2, windows-1250 and ISO-8859-1/windows-1252
  files are detected and read properly (display, outline, `locate`, `--strings`); garbage still falls back to `�`.
- **Stronger change detection (Linux / macOS):** the freshness stamp also includes the inode change time, so a
  same-size edit with a restored mtime is noticed. The stored graph is rebuilt once, quietly.

## [0.6.1] — 2026-11-11

### Fixed
- **Files that are not UTF-8 (e.g. ISO-8859-2 / Latin-2) no longer give an empty result:** `--lines` and `--body` /
  the MCP `method_body` printed nothing at all for a file with accented text in another encoding (even in a single
  comment), with no message. The lines are now printed, with the bytes that are not valid UTF-8 shown as `�`; the
  line numbers stay correct.

## [0.6.0] — 2026-11-10

### Added
- **Suggested next step (opt-in):** with `CALLGRAPH_NEXT=1` or `--next` (MCP: `callgraph mcp --next`), a result can
  end with one line like `↪ r7 possible next: [1] OrderService.php::refund --body  [2] callers of refund  [3] outline
  OrderService.php`. The agent runs one by number (`callgraph.sh next r7 1`, several: `next r7 1,3`; MCP: the `next`
  tool) instead of composing the command. Only read-only navigation, only names that appear in that output, at most 3,
  and no line at all when nothing is clear (errors, empty results, json / mermaid / dot). Stored in the project's
  `.callgraph/results/` (last 50, 24 hours); `callgraph.sh stats` shows how often a suggestion was used.
- **Opt-in sending of the usage stats:** `callgraph.sh telemetry status|preview|on|off`. Nothing is sent unless the
  user turns it on in a terminal (`telemetry on` asks y/N; an agent cannot do it). Then the closed days' banded
  counts (the same as `stats`, no paths or names) go out once a day in the background; `CALLGRAPH_TELEMETRY=0` blocks it
  for good. The installer asks once (Yes / Not now / Never), only in an interactive terminal.

- **Note marker on hits:** a `📝 N` at the end of the line shows that a hit has notes — in `--grep` callers (outline,
  one-line-per-call view, every `--depth` level; MCP `find_callers`), in `locate` file lines and in `--format api`
  method lines. Method notes count on the method line; if the method has none, the file's notes. Orphaned notes do
  not count; without notes the output is unchanged.

### Changed
- **`stats` separates user errors from internal errors:** usage mistakes, missing files and unsupported files are
  counted as "user err" (not logged to errors.jsonl since 0.5.1); "internal" errors are also in errors.jsonl.
  An unsupported / generated / binary file in `callgraph.sh` is now a user error (no error-id).
- **One-time notice:** the first time local stats are recorded on a machine, one line on stderr says so (and how to
  turn them off). Never in MCP output.

## [0.5.3] — 2026-11-09

### Added
- **`--strict` for CI:** a file with a syntax error still gives exit code 0 by default (the partial map is useful).
  With `--strict` (or `CALLGRAPH_STRICT=1`), `show` (file, folder, `--grep`), `locate` and `profile` exit with code 3
  when a file they read has a syntax error; the output is the same.
- **`mail` and `notification` layers:** Laravel mail classes (`extends Mailable`, usually in `app/Mail`) and
  notifications (`extends Notification`) get their own layer instead of "unknown". Like `event`, they need this proof
  in the code: a folder that is just named `Mail` is not enough.

### Changed
- **The `flow:` line only shows real call pairs:** every `A → B` in the chain now means A really calls B. A layer
  that only calls into the middle of the chain is shown as a side branch, e.g.
  `flow: controller → service → model; command → service` (before: `controller → command → service → model`, although
  controllers never call commands).
- **Enums get no role from their name:** `app/Enums/PaymentProvider.php` was a "provider" just because of its name.
  An enum (PHP, TS, Rust, Swift) never gets a role from its name now; an `Enums` folder is shown as `enum`.
- **Copied framework cores are skipped like vendor code:** a framework copied into a legacy project (CodeIgniter
  `system/`, Yii `framework/`, Kohana `system/`) no longer adds `command` / `handler` / `request` layers to the
  profile. Only the framework core is skipped, the application code next to it still counts. A big subtree you want
  left out completely can go into `.callgraphignore` as a path (`sn_monitoring/`).

### Fixed
- **Syntax errors no longer hide the code after them (JS / TS / Vue, Rust):** before, only the functions before the
  error were mapped; in a Vue `<script setup>` an error in the first function could leave nothing. Now mapping goes
  on from the next top-level function, class or item, with the right line numbers; only the broken part is missing.
- **`--layer` / `--layers` / `--by-layer` now agree with the profile:** they classified files from folder names only,
  so `app/Actions/Event/*Action.php` showed up as `[event]` although the profile did not list an event layer. They now
  use the same rules and code proof as `profile` (from the project map; without it, a folder like `Event` gives the
  next role, e.g. `service`). Files skipped as vendor or build output get no layer here either.
- **`callgraph.sh --project <dir>`:** a folder path (absolute or relative) now works with every command, without
  registering it; before, file queries said "No projects.json — register a project first". An unknown alias still
  gives an error.

## [0.5.2] — 2026-11-09

### Added
- **`update --dev`:** installs the newest build of the `develop` branch (version `X.Y.Z-dev.<commit>`, checked
  against its `SHA256SUMS` like a release); `update --check --dev` only tells you whether there is a newer one. A plain
  `update` takes you back to the latest stable release. The daily background check and the MCP `--auto-update` stay
  on stable releases. On a dev build `callgraph --version` shows the dev version.

### Changed
- **The changelog in Hungarian too:** `CHANGELOG.hu.md` has every release in Hungarian, and the Hungarian website
  shows it.

### Fixed
- **`update --check` right after a release:** for a few minutes after a new release it could still say "up to date",
  because GitHub briefly served the old answer. It now asks without the cache and also looks at the list of recent
  releases, so a new version is found immediately.

## [0.5.1] — 2026-11-09

### Added
- **Local usage stats:** `callgraph.sh stats` shows how you (and your agents) used callgraph in the last 7 days
  (`--days N` for up to 90): how many calls per command and MCP tool, how many failed, how long they took and how big
  the output was, and for `locate` how often the first result was the file the agent opened next. Everything stays on
  your computer: nothing is sent anywhere, and no paths, names or search terms are recorded — only counts in ranges.
  The data is in the skill folder (`stats/`, about 90 days); turn it off with `CALLGRAPH_STATS=0`.
- **`--no-gitignore`:** add it to any command (show, folder views, `locate`, `profile`, `refresh`, `callers`) to also
  map the files your `.gitignore` excludes; for the MCP server and the hook set `CALLGRAPH_GITIGNORE=0`.
  `.callgraphignore` and the always-skipped folders (`vendor`, `node_modules`, …) still apply.
- **`locate route::events.show`:** finds a route by its name: the definition (`->name('events.show')` in
  `routes/*.php`) comes first, then every `route('events.show')`, `to_route(…)` and `redirect()->route(…)` in PHP and
  JavaScript / TypeScript / Vue. If nothing is found, it says what it looked for.
- **`callgraph.sh --version`** (also `-V` and `version`) prints the version, the platform and where the binary is.

### Changed
- **`.callgraphignore` accepts paths:** a line like `md`, `.md` or `*.md` still skips an extension, and every other
  line is now a path pattern written like in `.gitignore` (`public/build/`, `/storage/`, `!keep.js`), relative to the
  folder of the file. A bare word such as `build` is still an extension; write `build/` for a folder.
- **`locate` ranks exact matches first:** a file whose class, component or function name (or file name) is one of the
  terms now always comes before files that only contain the terms as text, such as translation files or build
  output.
- **A quoted phrase is one `locate` term:** `locate "Organizer's other events"` searches for the whole text in the
  strings of the code (labels, translations) instead of splitting it into words that matched unrelated names.
- **`locate` always shows a `root:` line** and paths relative to it, also when only one file matches.
- **The profile lists the main layers first:** the architecture layers (controller, service, model …) come first, by
  file count, and tests, migrations and configuration come last, so a main layer such as `model` no longer hides
  behind `… +6 more layers` while layers with one or two files are shown.
- **`--by-layer` shows a header for each layer:** every group of callers starts with a line such as
  `[service]  3 calls`, in the normal and in the short ("one line per call") `--grep` view, and in every level of
  `--depth`. The group closest to the called method comes first (model → repository → service → controller), as
  the help says; before, only a `[service]` tag at the end of some lines showed the layer.
- **User mistakes are no longer logged as tool errors:** a mistyped layer name, an unknown option or a file that does
  not exist now prints just the message — no `[error-id: …]` line, no bug-report link, and nothing is written to
  `errors.jsonl`. Real internal errors are still logged and get an error-id.
- **JSON outlines show the values:** `scripts.build = "vite build"` and `devDependencies.vite = "^6.0"` instead of
  just `string`; numbers, `true` / `false` and `null` as they are, strings over 60 characters cut with `…`, and
  objects and lists with their size (`object (3)`, `array (2)`).
- **Read one JSON key:** `callgraph.sh package.json::scripts --body` prints that key with its exact lines; use dots
  for deeper keys (`scripts.build`) and numbers for list items (`files.0`). Before, it said "No such method".
- **`locate` finds JSON keys:** `locate laravel-vite-plugin` now lists `package.json` with the line of the key. Only
  the exact key name (or the whole dotted path) counts, so searches for other words do not fill up with JSON files.
- **Markdown headings show their level:** the outline indents sub-headings and marks them with `#`, `##`, `###`, and
  no longer writes `()` after a heading (`## Docker / build  L51-61`).
- **CSS and SCSS rules are no longer written like functions:** `.p-toast  L29-31` instead of `.p-toast()`; mixins and
  functions keep their `()`.

### Fixed
- **CSS outlines list every rule:** some rules were missing (a rule with the selector `.p-toast` was always left out,
  and so was the first rule after `@charset`), and at-rules were not shown at all. Now every rule and at-rule is listed with its
  lines: `@import`, `@tailwind`, `@media`, `@supports`, `@layer`, `@keyframes`, `@font-face`, and the Tailwind v4
  `@theme`, `@utility`, `@custom-variant`, `@variant`, `@plugin`, `@source` and `@config`.
- **CSS rules start on the right line:** a rule after a comment or another rule showed the line where the previous
  rule ended (`.p-datepicker-panel  L31-41` instead of `L39-41`).
- **CSS paths with `/*` inside quotes stay whole:** `@source '../**/*.blade.php'` was cut, because the `/*` in the
  path was taken for the start of a comment.
- **PHP and JavaScript layers are no longer mixed up in the profile:** in a project with PHP controllers and
  AngularJS (or other JavaScript) controllers, the profile showed one `controller` layer with all of them. A role
  that exists in more than one language is now shown apart, e.g. `controller (php)` and `controller (js)`, and the
  call direction (`flow:`) no longer joins the backend and the frontend through a shared name such as `service`.
  Projects with one language look exactly as before. `--layer controller` still finds both; `--layer controller:js`
  (or `--layer "controller (js)"`) only the JavaScript ones.
- **Third-party code no longer makes up the project's architecture:** an SDK or library copied into the project (a
  subfolder with its own `composer.json`, `package.json` or `LICENSE`, or folders such as `vendors/`, `third_party/`,
  `extensions/`, `external/`, `libs/`) gave the profile layers and patterns (Builder, Factory, Handler…) that the
  project itself does not have. These files are now left out of the profile, and one line says so, e.g.
  `vendor: 312 files skipped (extensions/Facebook, vendors/phpoffice, …)`. Searches and folder views still see them.
  `profile --with-vendor` counts them again.
- **Copies of build output are left out of the profile:** folders named `dist`, `build` or `*.min` (such as
  `web/assets.min`) and minified files no longer count twice as layers; a `generated: N files skipped (…)` line shows
  them.
- **A folder named after a business topic is not an event layer:** `app/Services/Event` or a JavaScript
  `controllers/event` folder became an `event` layer. `event`, `listener` and `job` now need proof in the code — an
  Event / Listener / Subscriber base class or interface, Laravel's `Dispatchable` or `ShouldQueue`, or a `handle(…)`
  method in a `Listeners` namespace; otherwise the file keeps its other role (`service`, `controller`, `model` for
  `app/Models/Job.php`).
- **Files your `.gitignore` excludes no longer show up:** the build output of a Laravel + Vite project
  (`public/build/assets/app-CBW7lKWe.js`, listed in `.gitignore` as `/public/build`) appeared in `locate` and folder
  views. `.gitignore` now works the way git reads it: patterns with a leading `/`, nested paths, `**`, `!` exceptions
  and a `.gitignore` in any subfolder. The same rules apply everywhere callgraph looks at files, including the MCP
  server's file watcher and the editor hook.
- **Minified and bundled JavaScript / CSS is skipped even without a `.min.` name or a `.gitignore`:** a file whose
  first lines are extremely long is recognised as generated and left out.
- **`locate --orange-500`** (a CSS variable) was rejected as an unknown option; it is now searched for. The known
  options (`--all`, `--project`) still work as before.
- **`callgraph.sh --version`** printed the usage of `show` and logged an error.
- **Files with a syntax error are no longer shown as if they were complete:** a file you are in the middle of editing,
  or one with a merge conflict, could come back with no functions at all (JavaScript, TypeScript, Vue, Rust) or
  without any notice (PHP, Swift). A search then said "no such method" or found no callers, which could make an agent
  think the code was unused. Now the parts before the error are kept (functions `a` and `b` stay visible when `c` is
  broken), and every result says so: `⚠ syntax error at L3: … — this file's outline may be incomplete` under the file,
  a closing line such as `⚠ 2 files had syntax errors (results may be incomplete): src/tail.js L3, src/v.vue L4` when
  a folder, a search (`--grep`, `--depth`), `locate` or `profile` read a broken file, `parseErrors` in `--format
  json`, and a warning on the error output of `callers`. The exit code stays 0, because the rest of the result is
  still correct and useful. Covers JavaScript, TypeScript, Vue, PHP, Rust, Swift and JSON (CSS, SCSS and Markdown
  are read leniently and are not flagged).

## [0.5.0] — 2026-11-06

### Added
- **Where to start with a task — `locate`:** give it the names and terms from a task in one go (`callgraph.sh locate
  RefundController processRefund refund payment_status checkout.vue`, or the new `locate` tool over MCP) and it lists
  the few files worth opening first, best first, each with the reason: the class or method of that name, the file of
  that name, a name that contains the word (`refund` → `RefundJob`, `refunds_table`), a text such as a column name or
  route, or a call to it. It answers from the project map without reading the code again, so it is quick. A file that
  matches several of your terms comes before one that matches a single term many times. It shows 5 files (`--all`
  for every match) and says which terms found nothing and which are too general. The skill and MCP instructions now
  also tell agents when to use it, and when plain text search (grep) is the better tool.
- **Project profile:** `callgraph.sh profile` tells you in about 15 lines how an unfamiliar project is built: the
  architecture (Laravel / Yii layered MVC, DDD / hexagonal, Vue / React frontend, SwiftUI MVVM, Rust web), which folder
  holds which layer (controllers, services, repositories, models, components, stores…) with file counts, the design
  patterns it uses (Repository, Factory, Strategy, Observer…), the folders with no clear role, and whether the layers
  call each other in the expected direction. It reads folder and file names and checks them against the code graph
  (`extends Controller`, `implements *RepositoryInterface`, `defineStore`); what it cannot tell stays "unknown".
  `--full` shows every folder. For AI clients: the `project_profile` MCP tool, and a short profile is sent when a
  client connects.
- **Layers in queries (opt-in, nothing changes by default):** `--layer service` searches only the files of that layer
  (no need to know the folder names), `--layers` groups the summary by layer and marks each file with its role,
  `--by-layer` orders "who calls it?" results by layer, closest to the called code first (also for `callers`, and as
  `layer` / `by_layer` on the MCP tools). Folder names that say nothing, or are not English, can be mapped in a
  commit-able `.callgraph-layers` file (`service = app/Logic`, `ignore-role = app/Legacy`).
- **Exclude extensions per project:** a `.callgraphignore` file in the project root (or in any subfolder; the nearest
  one applies) lists extensions callgraph should skip there, one per line (`md`, `.json` or `*.vue`; `#` starts a
  comment). Commit it, and everyone on the team gets the same results. A file you name directly with an excluded
  extension is refused with a clear message.

### Changed
- **Only supported files are processed, more strictly:** callgraph already ignored files with other extensions; now
  it also skips generated files (`package-lock.json`, `*.min.js`, `*.min.css`) and files with binary content, even
  when their extension is supported. Naming one of them directly gives a clear reason instead of a result.
- **Upper-case extensions count:** `B.PHP`, `App.TS` or `Main.Vue` are now processed like their lower-case versions
  (before, they were silently skipped).

### Fixed
- **A file reached through a symlink is no longer listed twice:** if a symlink pointed to a file inside the project,
  that file appeared (and was analysed) twice in folder results.
- **Windows: the short summary shows file names again:** when a folder's output was too long and callgraph showed the
  one-line-per-file summary instead, Windows listed each file with its full path instead of just its name.

## [0.4.0] — 2026-11-06

### Added
- **Refresh the project map ahead of time:** `callgraph.sh refresh` brings the project map in `.callgraph/` up to
  date right away — every changed, new or deleted file, or only the files / folders you name — and prints a one-line
  summary. Handy after a `git pull` or after an agent wrote many files: the next query no longer has to re-analyse
  them. `--background` returns at once and does the work in a separate process. Two refreshes never work on the same
  project at the same time; if one is already running, the other simply skips.
- **Optional Claude Code hook:** after Claude edits or writes a file, callgraph refreshes that file in the background,
  so the next question about it is answered instantly. The installer asks whether to add it (`install.sh --hooks`
  adds it without asking); it only adds one entry to `~/.claude/settings.json`, keeps all other settings and hooks,
  and saves a `settings.json.bak` backup first. Check or remove it any time: `callgraph.sh hook status` /
  `callgraph.sh hook uninstall`. It does nothing outside registered projects (or ones that already have a
  `.callgraph/` folder).
- **The MCP server keeps itself up to date:** while `callgraph mcp` runs, it watches the projects it has opened and
  refreshes changed files a moment after they are saved, so queries stay fast. The answers are exactly the same as
  before. If watching is not possible on a system, it says so once and works as before. To switch it off, set
  `CALLGRAPH_WATCH=0`.
- **The MCP server explains itself:** AI tools that use callgraph through MCP (Claude Code, Claude Desktop, Cursor,
  VS Code) now get a short usage guide when they connect, in your language: which tool to use when, how to find every
  caller of a function, and how to read the answers. A new `guide` tool gives them the full manual on request. The
  tool descriptions now each carry an example and the most common mistake to avoid. The guide is made from the same
  text as the skill's `SKILL.md`, so the two always say the same thing.
- **The installer can set up the MCP server for Claude Code:** if the `claude` command is available, `install.sh`
  asks whether to register callgraph as an MCP server (`install.sh --mcp` does it without asking, `--no-mcp` skips
  it). Running it again does not create duplicates. It prints how to remove it (`claude mcp remove -s user callgraph`)
  and where to find the setup for Claude Desktop, Cursor and VS Code. If this step fails, the rest of the install
  still completes. The installer now ends with a reminder to restart Claude Code.
- **The MCP server can update itself:** add `--auto-update` to the server's arguments in your AI tool's MCP settings
  (`"args": ["mcp", "--auto-update"]`, recommended). When the tool starts the server — at most once a day — it checks
  for a newer callgraph release, downloads it, checks that the file is exactly the published one (it never installs
  a file whose checksum does not match), installs it just like `callgraph.sh update` (your projects and settings are
  kept) and restarts itself, so the tool works with the new version right away. If anything goes wrong (no
  internet, GitHub limit, a bad download, no write permission) it simply starts the version you have and writes one
  line to the tool's log. It only writes into callgraph's own folder, never into your projects.
- **The MCP server tells you about updates:** without `--auto-update`, the server checks for a newer release at most
  once a day in the background (it never makes a request wait) and adds one line to the first answer of the session:
  `ℹ callgraph X is available (installed: Y) — update: …/callgraph.sh update, or add --auto-update to the MCP
  config`. `CALLGRAPH_UPDATE_CHECK=0` turns off all update checks (no network at all); they are also off in CI.

### Changed
- **Comments inside a method stay in `--body`:** the short method view used to hide comment lines inside the method
  too, so an agent could think a line was missing and read the file again. Now only the docblock above the method
  and blank lines are left out; comments inside the method (they often explain the intent) are shown. When a
  docblock was left out, the header line says so, e.g. `(docblock L112-119 omitted: --doc)`. `--doc` still adds the
  docblock, `--raw` still prints the exact source. The MCP `method_body` tool works the same way.
- The project website has its own domain: https://callgraph.eu (the old `geriy.github.io/callgraph` address redirects).

### Fixed
- **"Who calls it" now finds calls from child classes:** searching for a method with its class name
  (`--grep FrontendController::redirectToNewDashboard`, or the MCP `find_callers` tool) missed the places where a
  child class calls the inherited method as `$this->redirectToNewDashboard()` — only the bare method name found them.
  Now these calls are found too, marked with the child class (`L139 via EventeditController │ …`). A child class that
  has its own version of the method is not counted, because its call runs its own version.

## [0.3.0] — 2026-11-06

### Changed
- **Faster queries on big projects:** callgraph now keeps a compact project map in `.callgraph/` in just three
  files, however big the project is: a short list of all files, one file with every file's full analysis, and one
  with the summary that searches need. It is updated file by file, only for files that changed since the last query
  (deleted or renamed files drop out). "Where is it called" (`--grep`, every `--depth` level), `callers`,
  `--strings` and `--const` are answered from the summary file in one read; a single-file view (outline, `--body` …)
  reads just that file's part of the full-analysis file. The output is exactly the same as before.
  An edited file shows up in the very next query; anything damaged or written by another callgraph version is
  rebuilt quietly. The map replaces the old analysis cache (`cache.jsonl`), which is removed automatically, so the
  folder takes less space than before. The MCP server (`callgraph mcp`) keeps the map in memory between requests.
  To switch it off (e.g. to compare), set `CALLGRAPH_NO_GRAPH=1`. Details: `docs/PROJECT-GRAPH.md`.
- **Shorter call lists in "where is it called" results:** when one caller method makes the same call on several lines
  with the very same source text, it is now shown once with all its line numbers, e.g.
  `L12, L40 │ $this->repo->find($id)`. Each caller shows at most 3 such rows; the rest are listed by line number only:
  `… +2 more: L55, L61`. This applies to `--grep`, the first `--depth` level and the one-line-per-call view used when
  the result would be too long. Calls through an interface stay on their own row (`via …`).
- **Shorter method bodies:** `--body` now leaves out what an agent rarely needs: the docblock / doc comments above the
  method, blank lines and lines that are only a comment. Code lines are printed exactly as written (a comment at the end
  of a code line stays), and nothing inside a string, heredoc or template literal is ever removed. The line numbers are
  still the real ones, so a gap shows where lines were skipped and you can still read an exact range. Attributes such as
  `#[test]` / `#[Route(...)]` are kept. Works for PHP, JS / TS / Vue, Rust and Swift, for several methods at once and
  for `--grep … --body`.
- New `--doc` adds the docblock back; new `--raw` prints the exact, unfiltered source (as before, plus Rust / Swift
  doc comments and attributes). The MCP `method_body` tool follows the same default and has `doc` / `raw` options.

### Added
- **Notes on files and methods (pilot):** `callgraph note add <file>[::<method>] "<text>"` (also
  `callgraph.sh note …`) attaches a short note, stored outside the source in `<project>/.callgraph/notes.jsonl`
  (git-ignored) with the date and time (UTC). The outline shows it under the file header or the method
  (`📝 2026-11-05 20:27 · text`, newest first, at most 3), `--body` above the method source. `note list [<path>]`
  lists them (with `[orphaned]` when the method is gone), `note rm <id>` deletes one, and
  `show <dir> --notes <pattern>` searches them. The anchor is the method name, not a line number. MCP: a new
  read-only `notes` tool (there is no write tool). Without notes the output is unchanged. Details: `docs/NOTES.md`.
- **TypeScript: calls through typed objects and interfaces.** callgraph now works out which class a TS method call
  goes to when the type is written down: a typed parameter (`repo: Repo`), a typed class property
  (`private repo: Repo`, also `constructor(private repo: Repo)`), `this.repo = new Repo()` or `const x = new Repo()`.
  So `this.repo.find()` shows up as `Repo::find`, and `--grep 'Repo::find'` finds it. Classes record their
  `implements`, and TS interfaces (`interface X extends Y`) appear in the map, so searching
  `PlaylistResolver::getPlayables` also finds calls made through its `Resolver` interface, marked `via Resolver`
  (in `--depth` and `callers` too). When the type is unclear (no type, `any`, a union like `Repo | null`, a generic
  `T`, or different values in the same function) the call stays as before.
- **`--const` lists re-exports:** besides references and definitions, `--const NAME` now shows where a name is passed
  on, marked `[re-export]`: Rust `pub use state::{CheckState, STATE_FILE};` / `pub(crate) use …`, JS / TS
  `export { NAME } from './x'` / `export { NAME }`, PHP `use const App\NAME;`.

### Fixed
- `--grep <pattern> --body` prints the source of the caller methods again (the option was ignored).
- MCP `method_body`: `method` may be a single name as a plain string as well as a list (some clients send
  `"method": "parse"`, which used to fail with an "expected a sequence" error).

### Fixed
- **JS/TS: no more doubled methods when a class is named like its file** (`PlaylistResolver.ts` with
  `class PlaylistResolver`): the class's methods were listed twice, once under the file's `module` entry and once
  under the class. Now class members appear only under the class and top-level functions only under the module.

## [0.2.0] — 2026-11-05

### Added
- **Background update check:** at most once a day `callgraph.sh` checks GitHub in a detached background process
  (never slows a query down). If a newer release exists, the output ends with one line, once a day:
  `ℹ callgraph X is available (installed: Y) — update: bash …/callgraph.sh update`. Claude Code tells the user and
  offers the update; it never updates on its own. Opt out with `CALLGRAPH_UPDATE_CHECK=0`; off in CI.
- **Bug reporting via GitHub:** bilingual issue forms (bug report, idea / feedback), a private security report link and
  `SECURITY.md`. Error messages now point to the bug form; `feedback.sh show <error-id>` prints the details to paste.
- **English skill instructions:** `SKILL.md` now exists in English and Hungarian (`skill/skill-i18n/SKILL.<en|hu>.md`).
  The skill follows the language: `callgraph.sh set-lang <en|hu>` rewrites `SKILL.md` in that language (the other one
  disappears); the first install (`install.sh` → new `callgraph skill-sync`) and `update` keep the user's language.
  Restart Claude Code to reload the skill.
- **Release checksums:** every release has a `SHA256SUMS` asset (`sha256sum` format, all assets). `update` verifies the
  downloaded zip's SHA-256 before installing and installs nothing on a mismatch; a release without `SHA256SUMS` (v0.1.0)
  is refused unless `--insecure-skip-checksum` is given. `update --from <zip>` checks `--sha256 <hex>` or a
  `SHA256SUMS` next to the zip, otherwise it warns in one line and installs.
- **MCP server mode:** `callgraph mcp` runs a Model Context Protocol server on stdio (official Rust SDK `rmcp`), so
  Claude Desktop, Cursor, VS Code or any MCP client can use callgraph. Tools: `outline`, `method_body`, `find_callers`,
  `search`, `framework_view`, `projects` — the same compact text and output cap as the CLI. Read-only, no network,
  paths confined to the project root. The skill / CLI usage is unchanged. Setup recipes: `docs/MCP.md`.
- **See how something is called:** "where is it called" results (`--grep`, and every level of `--depth`) now show the
  call's own source line next to its line number, e.g. `L25 │ $this->repo->find($id)` — no extra `--body` call needed
  just to see the arguments.
- **Calls through interfaces and traits:** searching a class method (`--grep 'PlaylistResolver::getPlayables'`) also
  finds the calls made through its interface, abstract parent or trait (and, the other way round, through subclasses
  that don't override it). These are marked, e.g. `L14 via Resolver │ …`; `--depth` follows them to the next level, and
  `callers` adds a `"via"` field. Works where the call's receiver type is known (PHP: typed properties and other
  resolved receivers; Rust: `Type::method` calls); JS/TS interfaces and Swift protocols are not tracked yet.
- **Rust: smarter method calls.** For `x.load()` callgraph now works out the type of `x` in the simple cases
  (parameter type, `let x = Repo::new()`, `Repo { … }`, `self`, a field of your own struct like `self.repo`), so the
  call shows up as `Repo::load` and "who calls `Repo::load`?" finds it. When the type can't be worked out, the call is
  kept as `?::load` and a `Repo::load` search still lists it, marked as uncertain — instead of silently missing it.
- **Rust constants:** `--const` now finds Rust `const` / `static` items — where they are defined and where they are
  used (also `Type::CONST`).
- **JS / TS object methods:** functions inside an object literal (`const api = { fetch() {}, save: () => {} }`, or a
  plain `export default { … }`) are listed as separate methods (`api.fetch`) with their line ranges, and calls to them
  are found.

### Changed
- **Faster builds:** `tools/dev.sh check` / `test` / `clippy` use the debug profile (like CI now; `check-release` keeps
  the LTO variant), the dev container shares one build cache across all checkouts (`CALLGRAPH_DEV_TARGET`), and CI
  caches the compiled dependencies (`Swatinem/rust-cache`) and runs clippy + tests without LTO. The released binaries
  are built exactly as before (release profile, LTO).
- **Shorter result lists:** when the project root would repeat on many lines (`--grep`, `--depth`, `--strings`,
  `--const`, folder outlines, framework views…), the first line is now `root: /abs/path/to/project` and every path after
  it is relative to that root. Outputs with a single path, and the machine formats (`json`, `mermaid`, `dot`, `callers`),
  are unchanged.
- The committed / packaged default `SKILL.md` is now English (generated from `skill-i18n/SKILL.en.md`).
- `SKILL.md` now recommends finding callers by name (`--grep '(^|::|\.|->)name$'`), which also catches inherited,
  trait and unknown-receiver calls; `Type::method` is for narrowing a common name. It also explains the new search
  output (`root:` line, `L<n> │ code`, `via`, `?::`) and the new Rust / JS options.
- `--const` also lists the matching constant definitions (marked `[definition]`), not only the references.
- Version lookup for `update` / `update --check` uses the `releases/latest` redirect instead of the GitHub API, so the
  API rate limit (HTTP 403) no longer applies.
- The project page moved to the `gh-pages` branch (https://geriy.github.io/callgraph/); page edits no longer touch `main`.

### Fixed
- Windows: the project root is printed as `C:\…` instead of `\\?\C:\…` in search output.
- A bare method selector also finds an object-literal method: `store.ts::updateSongs` selects `playableStore.updateSongs`.
- `--grep … --depth`: from level 2 on, callers are searched in the whole project (from the project root), not only in
  the folders of the level-1 matches — callers in other folders were missed.
- Rust `--format api` now lists the `pub fn` methods of `impl` blocks (and trait implementations), the `pub` constants
  and fields — before, it showed no public methods for Rust types.
- `--strings` now finds texts inside Vue template expressions (`{{ … }}`, `:title="…"`, `@click="…"`) and in Rust
  `const` / `static` values, including byte strings (`b"…"`).
- SCSS: `@mixin` / `@function` parameters (`$color: t.$brand, …`) and `@include` keyword arguments were listed as
  constants; now only `$var: value;` declarations are (the parameters stay the mixin's params).
- `update --check` now also records its result in `update-check.json`, so the daily background check does not repeat
  it and a newer version found manually shows up in the notice.

## [0.1.0] — 2026-11-05

First release.

- Languages: PHP, JavaScript / TypeScript, Vue, **Rust**, **Swift / SwiftUI**, CSS / SCSS, JSON, Markdown.
- Structure, categorized call graph, method bodies, "who calls this?" and impact analysis (`--grep --depth`),
  framework views (Laravel / Yii), many output formats.
- English or Hungarian output (`callgraph.sh set-lang en|hu`).
- Built-in update: `callgraph --version`, `callgraph.sh update [--check|--force]`.
- Prebuilt packages for macOS (arm64, x86_64), Linux (x86_64, ARM64, static musl) and Windows.

[Unreleased]: https://github.com/GeRiY/callgraph/compare/v1.10.1...develop
[1.10.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.10.1
[1.10.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.10.0
[1.9.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.9.1
[1.9.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.9.0
[1.8.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.8.1
[1.8.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.8.0
[1.7.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.7.0
[1.6.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.6.1
[1.6.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.6.0
[1.5.2]: https://github.com/GeRiY/callgraph/releases/tag/v1.5.2
[1.5.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.5.1
[1.5.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.5.0
[1.4.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.4.1
[1.4.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.4.0
[1.3.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.3.0
[1.2.2]: https://github.com/GeRiY/callgraph/releases/tag/v1.2.2
[1.2.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.2.1
[1.2.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.2.0
[1.1.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.1.1
[1.1.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.1.0
[1.0.2]: https://github.com/GeRiY/callgraph/releases/tag/v1.0.2
[1.0.1]: https://github.com/GeRiY/callgraph/releases/tag/v1.0.1
[1.0.0]: https://github.com/GeRiY/callgraph/releases/tag/v1.0.0
[0.9.5]: https://github.com/GeRiY/callgraph/releases/tag/v0.9.5
[0.9.4]: https://github.com/GeRiY/callgraph/releases/tag/v0.9.4
[0.9.3]: https://github.com/GeRiY/callgraph/releases/tag/v0.9.3
[0.9.2]: https://github.com/GeRiY/callgraph/releases/tag/v0.9.2
[0.9.1]: https://github.com/GeRiY/callgraph/releases/tag/v0.9.1
[0.9.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.9.0
[0.8.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.8.0
[0.7.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.7.0
[0.6.1]: https://github.com/GeRiY/callgraph/releases/tag/v0.6.1
[0.6.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.6.0
[0.5.3]: https://github.com/GeRiY/callgraph/releases/tag/v0.5.3
[0.5.2]: https://github.com/GeRiY/callgraph/releases/tag/v0.5.2
[0.5.1]: https://github.com/GeRiY/callgraph/releases/tag/v0.5.1
[0.5.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.5.0
[0.4.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.4.0
[0.3.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.3.0
[0.2.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.2.0
[0.1.0]: https://github.com/GeRiY/callgraph/releases/tag/v0.1.0
