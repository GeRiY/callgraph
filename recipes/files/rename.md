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
