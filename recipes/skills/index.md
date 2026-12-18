> The CLAUDE.md text that makes agents use callgraph first, plus skills for a Laravel feature, a Vue composable with a REST client, and editing with modify.

Source: https://callgraph.eu/recipes/skills/

# Skills and rules: make agents use callgraph

A rules text for CLAUDE.md that makes agents reach for callgraph first, and three skills: a Laravel feature, a Vue composable with a REST client, and editing with `modify`.

## Rules for CLAUDE.md

Agents tend to use the tools their instructions name. This text goes into `CLAUDE.md` (project) or `~/.claude/CLAUDE.md` (all projects). It says when to call `locate`, what to open next, when Grep is still right and what to do after an edit. It has no numbers on purpose: it is a habit, not a benchmark.

`install.sh` and `callgraph.sh setup --client claude` write a one-sentence version of this rule to `.claude/rules/callgraph.md`. Use this text if you want the full habit in `CLAUDE.md`.

`text for CLAUDE.md`:

```
## Navigating and changing code with callgraph

callgraph is installed. Use it instead of Grep / Read / Glob to find and understand code. Use the MCP tools
(`mcp__callgraph__*`) when they are available; otherwise `bash .claude/skills/callgraph/callgraph.sh <command>`
(user install: `~/.claude/skills/callgraph/callgraph.sh`).

- Before your first Grep, Read or Glob on a task that asks where something is implemented, which file or function to
  change, or who calls what: run `locate` with every name and term of the task in ONE call.
- Then open only what it points to: the outline of the top file, then `--body` of the one or two methods you need.
  Never read a whole file when a method is enough.
- Who calls it: `--grep` with the name, or `callers <file>::<method>`. Before you change a signature, check the callers.
- Grep only for exact text (a log message, a config value). Read only a line range you already know.
- Change existing code with `modify` (by line number or method name, all edits of a file in one call), not by
  rewriting whole blocks. Read its answer instead of re-reading the file. `undo` reverts the last call.
- After an edit run `impact`: it lists the callers of what you changed and the tests to run.
- `?` in a result means a name-only guess, check it. `⚠ syntax error` means the file was parsed only partly: read
  it directly.
- If an output ends with a line that says a new callgraph version is available, tell the user; do not update yourself.
```

Install:

```
curl -fsSL https://callgraph.eu/recipes/files/callgraph-rules.md >> CLAUDE.md
```

## laravel-feature: a whole Laravel feature

For Laravel + Inertia projects. The skill tells the agent to look at the model and the routes first, preview with `--dry`, write the feature with `gen 'laravel:...'`, read the checks and undo if something is off. The preset does not create the model or its migration, and the skill says so.

`.claude/skills/laravel-feature/SKILL.md`:

````
---
name: laravel-feature
description: Create a whole Laravel feature (FormRequests, controller, routes, Inertia pages) in one step with callgraph gen laravel:. Use when asked to add CRUD pages or a resource for a model, and the project is Laravel + Inertia (Vue or React).
---

# Laravel feature with callgraph

Use the callgraph MCP tool `generate` if it is listed (write tools exist only when the server runs with `--generate`);
otherwise the CLI: `bash <skill>/callgraph.sh gen ...` (`<skill>` = `.claude/skills/callgraph` or
`~/.claude/skills/callgraph`).

## Steps

1. Look first, do not guess:
   - the model's columns: `bash <skill>/callgraph.sh . --format models` (tables and columns from the migrations);
   - existing routes and names: `<dir> --format routes`; existing pages: `<dir> --format inertia`.
2. Write the expression: `laravel:<Model>[options]>action+action(fields)...`
   - actions: `index`, `create`, `edit`, `show`, `destroy`; fields go in the parentheses of `create`:
     `create(name:str,amount:int,paid?:bool)`; `name?` = optional;
   - field types: `str` (max 255), `text` (long text), `int`, `float`, `bool`, `date`, `datetime`, `email`;
   - options in the brackets: `auth` (routes inside the auth group), `prefix=admin`, e.g. `[auth,prefix=admin]`.
3. Preview, then write:

```bash
bash <skill>/callgraph.sh gen 'laravel:Fee[auth,prefix=admin]>create(name:str,amount:int,paid?:bool)+edit+index' --dry
bash <skill>/callgraph.sh gen 'laravel:Fee[auth,prefix=admin]>create(name:str,amount:int,paid?:bool)+edit+index'
```

4. Read the answer: one line per file (FormRequests, controller, routes, `Pages/Fees/*.vue`, or `.tsx` in a React
   project), then the checks: `✓ form ↔ rules`, route names, and warnings such as `⚠ model Fee not found` (the
   preset does not create the model or a migration) or a NOT NULL column the form does not send.
5. Without Ziggy in the project the pages use plain URLs instead of `route('...')`.
6. Verify the links: `bash <skill>/callgraph.sh . --format forms` (form fields against validation rules) and
   `--format ziggy` (unknown route names). Then `impact`.
7. Something is off: `undo` reverts all files of the feature in one step. `gen` never overwrites an existing file; to
   change generated code use `modify`.

For a JSON API with a typed client use `laravel:<Model>[api]>...` (callgraph 1.8.0 or later; see the add-endpoint command).
````

Install:

```
curl --create-dirs -fsSLo .claude/skills/laravel-feature/SKILL.md https://callgraph.eu/recipes/files/laravel-feature.md
```

**Example**

```
Add admin pages for fees: name, amount, paid. Use the laravel-feature skill.
```

## vue-composable-client: composable and REST client

For a `useX` composable and a client that matches the server routes. For a Laravel server the `[api]` preset (from 1.8.0) writes both sides and checks them against each other; for routes that already exist the skill writes the composable with `comp:`, and from 1.8.0 fixes any `no route for` warning that `gen` prints.

`.claude/skills/vue-composable-client/SKILL.md`:

````
---
name: vue-composable-client
description: Create a Vue composable and a typed REST client that matches the server routes, with callgraph gen. Use when asked for a useX composable, an API client for existing endpoints, or a Vue component that uses one.
---

# Vue composable and REST client with callgraph

Use the callgraph MCP tool `generate` if it is listed (write tools exist only when the server runs with `--generate`);
otherwise the CLI: `bash <skill>/callgraph.sh gen ...` (`<skill>` = `.claude/skills/callgraph` or
`~/.claude/skills/callgraph`). The code follows the project: TypeScript or JavaScript, indentation, import style.

## Steps

1. Look first: the server routes the client will call: `<dir> --format routes`. Existing composables:
   `locate use<Name>` and the outline of one of them, to copy its style.
2. A Laravel server (callgraph 1.8.0 or later): the preset writes both sides and checks them against each other:
   `gen 'laravel:Contact[api,client=ts]>index+show+create(name:str,email?:email)+edit+destroy'`
   -> `resources/js/composables/useContacts.ts` (axios if it is in `package.json`, else fetch; `items`, `item`, `loading`,
   `errors`, `load`, `get`, `create`, `update`, `remove`).
3. A client for routes that already exist: write the composable with `comp:`:

```bash
bash <skill>/callgraph.sh gen 'comp:useOrders>ref:items:list<Order>=[]+ref:loading:bool=false+fn:load():void{ loading.value = true }' --write resources/js/composables/useOrders.ts --dry
```

   Members: `ref:name:Type=value`, `computed:name:Type{...}`, `fn:name(p:Type):Ret{...}`, `use:{x}@/path` (an import). Run again without `--dry` to write it (`--write` never overwrites an
   existing file; to extend one use `--into <file>`).
4. A component that uses it: `gen 'vue:OrderList>(script>use:@/composables/useOrders+const:{items,load}=useOrders()+fn:refresh(){ load() })+(template>ul>li*3)'
   --write resources/js/Components/OrderList.vue` (components used in the template are imported automatically).
5. Verify: from callgraph 1.8.0 a generated call to an own URL that no `routes/*.php` route serves prints
   `⚠ no route for GET /api/contact (L12) — did you mean /api/contacts?`: fix the URL with `modify`.
   `<dir> --format ziggy` lists unknown route names, `<dir> --format props` checks component props against the child.
6. `undo` reverts the last change to an existing file (`--into`; a preset: all its files). A new file written with
   `--write` is not removed by `undo`: delete it if it is wrong. Finish with `impact`.
````

Install:

```
curl --create-dirs -fsSLo .claude/skills/vue-composable-client/SKILL.md https://callgraph.eu/recipes/files/vue-composable-client.md
```

**Example**

```
Write a useOrders composable for the /api/orders routes and an OrderList component that uses it.
```

## cg-modify: edit by address

The edit syntax in one place for the agent: addresses, operations, the version check, the answer to read instead of the file, `undo`. Use it for any agent (also the built-in ones) that should edit with `modify`. For a small edit Claude often picks its own edit tool without loading the skill: name the skill in the task ("Use the cg-modify skill"). See [modify](https://callgraph.eu/modify/) for the full description.

`.claude/skills/cg-modify/SKILL.md`:

````
---
name: cg-modify
description: Edit existing code by line number or method name with callgraph modify, instead of copying old text into an edit tool. Use for every change to an existing source file: a new line in a method, a replaced body, a deleted method, a rename inside one method, edits in several files.
---

# Editing with callgraph modify

Use the callgraph MCP tool `modify` if it is listed (write tools exist only when the server runs with `--generate`);
otherwise the CLI: `bash <skill>/callgraph.sh modify <file> '@@ <where> <op> [text]' ...`
(`<skill>` = `.claude/skills/callgraph` or `~/.claude/skills/callgraph`). Over MCP the parameters are `file` and `edits`.

## Steps

1. Read only what you change: the outline (`<file>`) for line numbers, `<file>::<method> --body` for the method.
   The line numbers you used there are the ones `modify` expects: they mean the file as you read it.
2. One call per set of edits, all edits of a file together (they are applied bottom-up, no recounting after an insert).
   Several files: `@@ file <path>` lines in one call; all written or none.
3. Address (`<where>`): `42`, `42-45`, `charge` or `Pay::charge` (the whole method), `charge{}` (its body),
   `charge:3` / `charge:3-5` (lines counted from the method's first line), `Pay$` (end of the class, for a new method),
   `0` / `$` (start / end of the file). From callgraph 1.8.0 `@@ 0 > text` on a path that does not exist creates
   the file; before that, create new files with `gen`.
4. Operation (`<op>`): `= text` replace (empty = delete), `> text` insert after, `< text` insert before, `-` delete
   (a method goes with its docblock), `s/old/new/` literal replace in the addressed lines (`g` = every match,
   any delimiter, e.g. `s|a/b|c|`).
5. Content without its leading indentation: modify adds the indentation of the place and keeps the relative indentation.
   A content line that starts with `@@` is written `\@@`.

```text
@@ charge{} < if ($order->isPaid()) return;     add a guard as the first line of charge()
@@ charge{} s/$amt/$amount/g                    rename a variable inside one method
@@ 47-48 = $amount = $order->total;             replace two lines with one
@@ legacy -                                     delete the legacy() method
@@ Pay$ >                                       new method at the end of the class
public function refund(Order $o): void
{
    $this->gateway->refund($o->id);
}
```

6. Give back the version the last answer showed (`modify app/Pay.php@d4af ...`): if the file changed meanwhile,
   nothing is written.
7. Read the answer instead of the file: `modified app/Pay.php@d4af · 2 edits · syntax ok` and the changed lines. If a
   signature changed, it lists the callers: edit them in the same or the next call.
8. A new syntax error is refused (the message shows the line); fix the edit. `--dry` previews, `--diff` shows old and
   new lines, `undo` reverts the last call, all its files together. After the edit: `impact`.
````

Install:

```
curl --create-dirs -fsSLo .claude/skills/cg-modify/SKILL.md https://callgraph.eu/recipes/files/cg-modify.md
```

## Related

- [Agents](https://callgraph.eu/recipes/agents/): cg-editor puts the same rules into an agent.
- [Slash commands](https://callgraph.eu/recipes/commands/): /add-endpoint is the command form of the API preset.
- [Generator & rename](https://callgraph.eu/gen/): The gen expressions in detail.
- [Laravel & Inertia](https://callgraph.eu/laravel/): The links callgraph follows in Laravel projects.
