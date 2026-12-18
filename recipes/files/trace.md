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
