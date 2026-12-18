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
