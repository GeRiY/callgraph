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
