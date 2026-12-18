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
