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
