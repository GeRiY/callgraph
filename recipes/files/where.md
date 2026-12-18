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
