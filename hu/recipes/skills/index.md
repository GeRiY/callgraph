> A CLAUDE.md-szöveg, amitől az agentek előbb a callgraphot használják, és skillek Laravel-funkcióhoz, Vue composable-höz REST-klienssel és modify-szerkesztéshez.

Source: https://callgraph.eu/hu/recipes/skills/

# Skillek és szabályok: hogy az agentek használják a callgraphot

Egy CLAUDE.md-be való szabály-szöveg, amitől az agentek előbb a callgraphhoz nyúlnak, és három skill: Laravel-funkció, Vue composable REST-klienssel, és szerkesztés `modify`-jal.

## Szabályok a CLAUDE.md-be

Az agentek jellemzően azokat az eszközöket használják, amelyeket az utasításaik megneveznek. Ez a szöveg a `CLAUDE.md`-be (projekt) vagy a `~/.claude/CLAUDE.md`-be (minden projekt) kerül. Megmondja, mikor hívd a `locate`-et, mit nyiss meg utána, mikor jó még a Grep, és mit tegyen az agent szerkesztés után. Szándékosan nincs benne szám: szokás, nem benchmark.

Az `install.sh` és a `callgraph.sh setup --client claude` ennek egy egymondatos változatát írja a `.claude/rules/callgraph.md` fájlba. Ezt a szöveget akkor használd, ha a teljes szokást a `CLAUDE.md`-ben akarod.

`szöveg a CLAUDE.md-hez`:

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

Telepítés:

```
curl -fsSL https://callgraph.eu/recipes/files/callgraph-rules.md >> CLAUDE.md
```

## laravel-feature: egy teljes Laravel-funkció

Laravel + Inertia projektekhez. A skill megmondja az agentnek, hogy előbb nézze meg a modellt és a route-okat, `--dry`-jal nézze meg az eredményt, a funkciót `gen 'laravel:...'`-nal írja meg, olvassa el az ellenőrzéseket, és ha valami nem stimmel, `undo`-zza. A preset nem hozza létre a modellt és a migrációt, ezt a skill is leírja.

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

Telepítés:

```
curl --create-dirs -fsSLo .claude/skills/laravel-feature/SKILL.md https://callgraph.eu/recipes/files/laravel-feature.md
```

**Példa**

```
Add admin pages for fees: name, amount, paid. Use the laravel-feature skill.
```

## vue-composable-client: composable és REST-kliens

`useX` composable-hoz és a szerver route-jaihoz illő klienshez. Laravel-szervernél az `[api]` preset (1.8.0-tól) mindkét oldalt megírja, és ellenőrzi őket egymással; már meglévő route-okhoz a skill a composable-t `comp:`-pal írja meg, és 1.8.0-tól kijavítja a `gen` által kiírt `no route for` figyelmeztetéseket.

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

Telepítés:

```
curl --create-dirs -fsSLo .claude/skills/vue-composable-client/SKILL.md https://callgraph.eu/recipes/files/vue-composable-client.md
```

**Példa**

```
Write a useOrders composable for the /api/orders routes and an OrderList component that uses it.
```

## cg-modify: szerkesztés cím alapján

A szerkesztési szintaxis egy helyen az agentnek: címek, műveletek, verzió-ellenőrzés, a fájl helyett a válasz elolvasása, `undo`. Bármelyik agentnél használható (a beépítetteknél is), amelyik `modify`-jal szerkesszen. Kis szerkesztésnél Claude gyakran a saját szerkesztő eszközét választja a skill betöltése nélkül: nevezd meg a skillt a feladatban („Use the cg-modify skill”). A teljes leírás: [modify](https://callgraph.eu/hu/modify/).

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

Telepítés:

```
curl --create-dirs -fsSLo .claude/skills/cg-modify/SKILL.md https://callgraph.eu/recipes/files/cg-modify.md
```

## Kapcsolódó

- [Agentek](https://callgraph.eu/hu/recipes/agents/): A cg-editor ugyanezeket a szabályokat egy agentbe teszi.
- [Slash commandok](https://callgraph.eu/hu/recipes/commands/): Az /add-endpoint az API-preset parancs-formája.
- [Generátor és rename](https://callgraph.eu/hu/gen/): A gen kifejezések részletesen.
- [Laravel & Inertia](https://callgraph.eu/hu/laravel/): Amiket a callgraph követ Laravel-projektekben.
