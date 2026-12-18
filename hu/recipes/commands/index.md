> Hat kész .claude/commands fájl: /where, /impact, /trace, /dead-code, /rename és /add-endpoint (a laravel:X[api] preset). Fájlonként egy curl sor.

Source: https://callgraph.eu/hu/recipes/commands/

# Slash commandok: /where, /impact, /trace, /dead-code, /rename, /add-endpoint

Hat `.claude/commands/*.md` fájl. Claude Code-ban írd be a `/` jelet és a nevet, és az elmentett prompt lefut, a `$ARGUMENTS` helyén a te argumentumoddal.

## /where: hely keresése egy feladathoz

`locate` a feladat összes nevével és fogalmával egy hívásban, utána az outline és egy-két metódustörzs. Rangsorolt listával válaszol, nem szerkeszt.

`.claude/commands/where.md`:

```
---
description: Find the files and methods to change for a task (callgraph locate)
argument-hint: <task, or the names and terms in it>
---

Find where this is implemented: $ARGUMENTS

Use the callgraph MCP tools (`mcp__callgraph__*`) if they are listed; otherwise the CLI:
`bash <skill>/callgraph.sh ...` (`<skill>` = `.claude/skills/callgraph` or `~/.claude/skills/callgraph`).

1. `locate` with every function, class, column, route, translation key and domain term from the task in ONE call
   (add the English code name of a non-English word).
2. The outline of the top one or two files (`<file>`), then `<file>::<method> --body` for the one or two methods that
   matter. Do not read whole files.
3. Grep only for an exact text (a log message, a config value).

Answer with the ranked list `path:line  Symbol  why` and one sentence on what you would change first.
Do not edit anything.
```

Telepítés:

```
curl --create-dirs -fsSLo .claude/commands/where.md https://callgraph.eu/recipes/files/where.md
```

**Példa**

```
/where refund validation for partial payments
```

## /impact: mit érint a változtatásom

A git diff módosított szimbólumokként, a hívóikkal, az érintett route-okkal és oldalakkal, és a futtatandó tesztekkel. Argumentum nélkül a working tree-t nézi; megadhatod, hogy `staged`, vagy egy tartományt, például `main...HEAD`.

`.claude/commands/impact.md`:

```
---
description: What does my change affect? Git diff to changed symbols, callers and the tests to run
argument-hint: "[staged | a git range such as main...HEAD]"
---

Show what the current change affects. Argument (optional): $ARGUMENTS

Use the callgraph MCP tool `impact` if it is listed; otherwise the CLI: `bash <skill>/callgraph.sh impact ...`
(`<skill>` = `.claude/skills/callgraph` or `~/.claude/skills/callgraph`).

- No argument: `impact` (working tree and index against HEAD).
- `staged`: `impact --staged`.
- A range: `impact --diff <range>` (for example `--diff main...HEAD`).
- Add `--depth 2` for callers of callers; above 400 lines use `--compact`.

Then, only for the symbols that have many callers, are a route entry or changed their signature, read the method with
`<file>::<method> --body` and its callers with `callers <file>::<method>`.

Answer in this order: what changed (symbols, routes, pages); the callers worth checking as `path:line`; the tests to run
(the `run:` line); what the output cannot see (Livewire / Filament / Blade links, props / emits, tests that go through an
HTTP route, `?` name-only callers). Do not edit and do not run the tests.
```

Telepítés:

```
curl --create-dirs -fsSLo .claude/commands/impact.md https://callgraph.eu/recipes/files/impact.md
```

**Példa**

```
/impact main...HEAD
```

Az `impact` válasza két kis szerkesztés után a pingcrm demóalkalmazásban (Laravel + Inertia; a `tests` sor rövidítve, `?` = csak név szerinti hívó):

```
impact: 2 changed symbols in 2 files · 5 callers · 1 route · tests: 1 file
app/Http/Controllers/OrganizationsController.php
  OrganizationsController::destroy()  L94-100  (changed L96)
    route DELETE /organizations/{organization} (organizations.destroy)
    callers: Edit::destroy L115?
app/Models/Account.php
  Account::organizations()  L15-19  (changed L17)
    callers: ContactsController::create L41 · ContactsController::edit L88 · OrganizationsController::index L19 · OrganizationsController::store L41
    tests (4): tests/Feature/OrganizationsTest.php::test_can_view_organizations (3 hops) · …
run: php artisan test --filter 'test_can_filter_to_view_deleted_organizations|test_can_search_for_organizations|test_can_view_organizations|test_cannot_view_deleted_organizations'
```

## /trace: egy route elejétől a végéig

Route, middleware, action, FormRequest-szabályok, modellek, oldal és props legfeljebb 30 sorban, utána a mellékhatások.

`.claude/commands/trace.md`:

```
---
description: Follow a route, action or page end to end (callgraph trace)
argument-hint: <route name | URI | Controller::method | Pages/X.vue>
---

Trace this end to end: $ARGUMENTS

Use the callgraph MCP tool `trace` if it is listed; otherwise the CLI: `bash <skill>/callgraph.sh trace <target>`
(`<skill>` = `.claude/skills/callgraph` or `~/.claude/skills/callgraph`).

1. Target: a route name as `route::<name>` (for example `route::events.show`), otherwise as given: a URI, `Controller::method`
   or `Pages/X.vue`. The answer is at most 30 lines: route, middleware, action, FormRequest rules, models, Inertia page
   and props.
2. Side effects: `trace <target> --effects` (db, event -> listener, queue, mail, http, cache, files, log), with
   `file:line`; `?` means name-only.
3. If the user also named a second point: `trace <target> --to <other>` (the call path;
   a `must pass:` line lists the methods every path goes through, when there are such).
4. To change it: `trace <target> --budget` lists what to read, in about 600 tokens.

Unknown target: use the closest names the answer suggests. Answer in a few lines; do not edit anything.
```

Telepítés:

```
curl --create-dirs -fsSLo .claude/commands/trace.md https://callgraph.eu/recipes/files/trace.md
```

**Példa**

```
/trace events.show
```

## /dead-code: nem használt kód, ellenőrizve

Felsorolja azokat a metódusokat, amelyeket nem-teszt kód nem hív, és az egymást hívó, el nem ért metódusok csoportjait, PHP-kódban (1.8.0-tól Rustban is). Minden jelöltet `callers`-szel ellenőriz, mielőtt jelenti, és nem töröl semmit.

`.claude/commands/dead-code.md`:

```
---
description: Find unused methods and dead branches (callgraph --format unused)
argument-hint: "[folder, default: the source folder of the project]"
---

Find dead code in: $ARGUMENTS (if empty: the project's main source folder, for example `app` or `src`).

`--format unused` checks PHP code (Rust too from callgraph 1.8.0); for other languages it says so and lists nothing.

Use the callgraph MCP tool `outline` with `format: unused` if it is listed; otherwise the CLI:
`bash <skill>/callgraph.sh <dir> --format unused` (`<skill>` = `.claude/skills/callgraph` or `~/.claude/skills/callgraph`).

1. The result lists methods no non-test code calls (high / medium confidence; `--full` adds low). Framework entry
   points, interface implementations and dynamic calls are already skipped; test-only callers are listed apart.
   `dead branch (N): A::x → B::y` lines are unreached methods that call each other: they go together.
2. Check each candidate before you call it dead: `callers <file>::<method>`, and for a name that could be used as text
   (a route action, a config value, a Blade call) `<dir> --strings '<name>'`.
3. Answer: a table of `path:line  Symbol  confidence  evidence`, the dead branches grouped, and the ones you are not sure
   about as a separate list.

Do not delete anything. If the user then asks for it, one `modify` call per file removes a method with its docblock
(`@@ <method> -`); `undo` brings it back.
```

Telepítés:

```
curl --create-dirs -fsSLo .claude/commands/dead-code.md https://callgraph.eu/recipes/files/dead-code.md
```

**Példa**

```
/dead-code app/Services
```

## /rename: átnevezés az egész projektben

Route, osztály, metódus vagy egy egész fogalom minden írásmódban. Előbb `--dry`-t futtat, megmutatja az összegzést, utána nevez át. Egy `undo` az összes fájlt visszaállítja.

`.claude/commands/rename.md`:

```
---
description: Rename a route, class, method or a whole concept across the project (callgraph rename)
argument-hint: <old> <new>
---

Rename: $ARGUMENTS

Use the callgraph MCP tool `rename` if it is listed (the write tools exist only when the server runs with `--generate`);
otherwise the CLI: `bash <skill>/callgraph.sh rename ...` (`<skill>` = `.claude/skills/callgraph` or
`~/.claude/skills/callgraph`).

1. Pick the kind from the old name:
   - a route name (`events.show`, a group `'profile.*'`): `rename route <old> <new>`
   - a class (`'App\Models\Fee'`): `rename class <old> <new>` (moves the file, fixes `use`, `::class`, types)
   - a method (`'App\Pay::charge'`): `rename method <old> <new>`
   - a plain concept in every spelling (`post` -> `article`: `Post`, `posts`, `post_id`, `PostController`, routes, pages):
     `rename term <old> <new>`
   If the kind is unclear, ask which one is meant.
2. Run it first with `--dry`: it lists the files moved, the sites per file, flagged strings and, for `term`, the migration
   it would create. Show that summary.
3. Run it without `--dry`. `--strings` also rewrites string references (class); `--keep-table` keeps the Eloquent table name.
4. Dynamic references (names built at run time) are only listed, never changed: show them and fix them by hand
   (`modify`) if they are real.
5. Run `impact` and report the tests to run. One `undo` reverts the whole rename.
```

Telepítés:

```
curl --create-dirs -fsSLo .claude/commands/rename.md https://callgraph.eu/recipes/files/rename.md
```

**Példa**

```
/rename 'App\Pay::charge' bill
/rename post article
```

## /add-endpoint: REST API egy modellhez

A `laravel:X[api]` preset megírja a FormRequesteket, egy JSON controllert, a `routes/api.php` sorait és egy típusos kliens-composable-t, és ellenőrzi a klienst a route-okkal, a payloadot a szabályokkal. A parancs először a modellt nézi meg; a mezők elhagyhatók. A callgraph 1.8.0 vagy újabb kell hozzá (az `[api]` opció ott jelenik meg).

`.claude/commands/add-endpoint.md`:

```
---
description: Add a REST API for a Laravel model in one step (gen laravel:Model[api]), server and client
argument-hint: <Model> [field:type,field?:type ...]
---

Add a JSON API endpoint set for: $ARGUMENTS

Needs callgraph 1.8.0 or later: the `[api]` option is new there (1.7.0 answers "unknown option `api`"; then write
the Inertia feature with `laravel:<Model>>...` or the API by hand).

Use the callgraph MCP tool `generate` if it is listed (it exists only when the server runs with `--generate`);
otherwise the CLI: `bash <skill>/callgraph.sh gen ...` (`<skill>` = `.claude/skills/callgraph` or
`~/.claude/skills/callgraph`).

1. Check it is a Laravel project (`laravel/framework` in `composer.json`) and look at the model's columns:
   `bash <skill>/callgraph.sh . --format models`. Existing routes: `<dir> --format routes`.
2. Build the expression. Field types: `str` (max 255), `text`, `int`, `float`, `bool`, `date`, `datetime`, `email`;
   `name?` = optional. Example for `Contact name:str,email?:email`:

   `laravel:Contact[api]>index+show+create(name:str,email?:email)+edit+destroy`

   Options go in the brackets: `[api,prefix=v1,client=ts]` (`client=ts|js|none`; `none` = server only).
3. Preview with `--dry`, then run the same command without it. It writes the FormRequests, `Api/ContactController`
   (JSON), explicit lines in `routes/api.php` and the client `resources/js/composables/useContacts.ts` (`.js`
   in a JavaScript project; `items`, `item`, `loading`, `errors`, `load`, `get`, `create`, `update`, `remove`).
4. Read the check lines it prints: `✓ client ↔ routes (N calls)`, `✓ payload ↔ rules (N fields)`, and any `⚠` line
   (`⚠ model Contact not found ...`, a required column the payload does not send, no `$fillable`). If the model or its
   migration does not exist, say so: the preset does not invent them.
5. `undo` reverts all of its files in one step. Finish with `impact`.
```

Telepítés:

```
curl --create-dirs -fsSLo .claude/commands/add-endpoint.md https://callgraph.eu/recipes/files/add-endpoint.md
```

**Példa**

```
/add-endpoint Contact name:str,email?:email
```

## Kapcsolódó

- [Agentek](https://callgraph.eu/hu/recipes/agents/): cg-explorer, cg-editor, cg-reviewer, cg-test-finder.
- [Skillek és szabályok](https://callgraph.eu/hu/recipes/skills/): Szöveg, amitől az agent a callgraphhoz nyúl.
- [Telepítés](https://callgraph.eu/hu/recipes/install/): Projekt vagy globális, egy curl sor fájlonként.
- [Generátor és rename](https://callgraph.eu/hu/gen/): gen, rename és undo részletesen.
