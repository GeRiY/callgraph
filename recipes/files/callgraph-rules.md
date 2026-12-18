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
