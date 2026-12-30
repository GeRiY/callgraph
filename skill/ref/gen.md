# callgraph — generate, rename, undo

`CG=<skill>/callgraph.sh`, as in [SKILL.md](../SKILL.md) (the core: start there).

## Generate and undo (writes files; opt-in over MCP)

`gen '<expr>'` writes code from a short expression and prints one line; it never overwrites a file, backs up every change
first and parses the whole new text before writing (on a syntax error nothing is written). `undo` is a stack: each call steps one write further back (last 20 per file; nothing left → a clear message).

```bash
bash $CG gen 'c!:Pay<Base> > ctor(-Client $http) + +charge(Order $o):Receipt' --write app/Pay.php --project myapp   # new file
bash $CG gen '+refund(Order $o):void' --into app/Pay.php::Pay --after charge --project myapp                    # add a method
bash $CG gen '+charge(Order $o):Receipt{ ... }' --replace app/Pay.php::charge --project myapp                   # replace a method
bash $CG gen 'c:Pay' --dry --project myapp                                                                      # preview: the code only
bash $CG undo --project myapp                                                      # restore the last change (a preset / rename: all its files)
```

Rename (one call, one `undo`; `--dry` shows files moved, sites per file, flagged strings and the migration to be created):
`rename route 'a.*' 'b.*'` (route names), `rename class 'App\Models\Fee' 'App\Models\Charge'` (one class), `rename method 'App\Pay::charge' bill`,
`rename term post article` (a whole concept in every spelling: `Post`/`posts`/`post_id`/`PostController`/`/posts/{post}`/`admin.posts.index`/`Posts/Index.vue`;
files whose path has the word are moved; tables and `*_id` columns get a new `rename_post_to_article` migration, old migrations stay; skips `POST`, `->post(`/`.post(`/`postJson(` calls; a bare `'post'` string is only flagged; irregular plural: `person/people`).

Expression grammar: `c:` class `i:` interface `t:` trait `e:` enum; `>` child, `+` sibling, `^` up, `*n` repeat;
members `+`/`-`/`#` visibility, `::` static, `name(Type $p):Type{body}`, `$prop:Type=1`, `K=1`, `ctor(-Type $x)` promoted.
A one-line `{body}` (also `php{…}`) is split into one statement per line; a body you wrote on several lines is kept as is. TS generics like `Omit<Contact,'id'>` are accepted as types; a long `type:` interface is written one member per line.
Unknown class names are imported from the project (`unresolved:` lists the ones it could not place). `--dry` prints the
code; with `--into` / `--replace` a first `→ file::Class after method (L41)` line says where it would go.
`--replace ...:L42-L87 --expect <sha256-prefix>` refuses if those lines changed since you read them.
`--in Class::method` (or `method` / `Class`) refuses `--replace …:L42-L87` / `--into --at L<n>` / `--after L<n>` unless those
lines are inside it (stale numbers, identical methods); the answer names the symbol: `in Billing::cancel L5-11`.
Placement: `--into <file>::Class` takes `--after <method>`, `--before <method>` or `--at L<n>`; `--into x.vue::template#id` appends to that element; `--upsert` replaces the member if it already exists. `--replace x.vue::template` / `::script` / `::style` swaps a whole section (tags stay); `--diff` (with `--replace`) prints only the old / new lines of the change instead of the new code (nothing is written).
MCP `generate` parameters: `expr`, `dry`, `write`, `into`, `after`, `before`, `at`, `upsert`, `diff`, `replace`, `expect`, `in`, `project`.

Also Vue / React / JS / TS / HTML (by the file extension; React: `react:Card>props(title:str)+ref:n:int=0+jsx>h1{{ title }}` with `--write x.tsx|.jsx`, `hook:useCart>…` with `--write x.ts`, `--into x.tsx` adds props / members / elements; see [jsx.md](jsx.md)) and `laravel:Fee>create(name:str)+index` (a whole feature, one undo).
Vue grammar: `vue:Card>(script>props(title:str)+ref:open:bool=false+computed:n:int{ open ? 1 : 0 }+fn:toggle():void{ open = !open })+(template>div.card>h1{{ title }})+(style>.card{color:red})`;
`props:title:str` = `props(title:str)`, `emits:save` = `emits(save)`; without template or style the members may follow `vue:Card>` directly (`vue:Card>props:title:str+ref:open:bool=false` → `<script setup>` only).
REST API variant: `laravel:Contact[api]>index+show+create(name:str,email?:email)+edit+destroy` (also `[api,prefix=v1,client=ts|js|none]`) writes both sides in one undoable step: the FormRequests, `Api/ContactController` (JSON), explicit lines in `routes/api.php`, `api:` in Laravel 11 `bootstrap/app.php`, and the client `resources/js/composables/useContacts.ts|js` (axios if in package.json, else fetch; `items` / `errors` / `load` / `get` / `create` / `update` / `remove`).
It prints `✓ client ↔ routes (N calls)` and `✓ payload ↔ rules (N fields)`; `client=none` = server only.
Generated JS / TS / Vue client calls to an own `/…` URL that no `routes/*.php` route serves print `⚠ no route for GET /api/contact (L12) — did you mean /api/contacts?` (max 3 + `… +N`; silent without PHP routes).
PHP: `use:HasFactory,Notifiable` under a type = trait use inside the class (`c:Post<Model> > use:HasFactory + +comments():HasMany{…}`);
`a:<Migration> > +up():void{…}` = anonymous class (`return new class extends Migration {…};`, Laravel migrations); in a Laravel project
(`laravel/framework` in composer.json) unknown short names (`Model`, `Schema`, `Blueprint`, `Route`, `HasMany`, `Request`, `Rule`, `RefreshDatabase`, …) are imported without `use:`.
Statements without a class: `php{ Route::get('/posts', [PostController::class, 'index']); }` with `--write routes/x.php` (adds `<?php` + imports),
`--into routes/web.php` (end of file, or `--at L<n>` / `--after L<n>`), or `--replace bootstrap/app.php:L14-L16` (the block takes the indentation of the line it goes at / replaces; an empty `php{}` with `--replace` deletes the range); `raw{…}` writes the text verbatim (e.g. `--write resources/views/app.blade.php`, no checker for blade; a .vue or .html file whose raw text starts with `<` is checked as an SFC or HTML document (script block as JS or TS per lang, never as JSX); `--write` takes any extension, e.g. `raw{…}` → `src/x.rs` / `Cargo.toml`, checked only where a checker exists).
MCP: the `generate`, `rename` and `undo` tools are listed only when the server runs with `--generate` (`CALLGRAPH_GENERATE=1`).
