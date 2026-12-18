---
description: What does my change affect? Git diff to changed symbols, callers and the tests to run
argument-hint: "[staged | a git range such as main...HEAD]"
---

Show what the current change affects. Argument (optional): $ARGUMENTS

Use the callgraph MCP tool `impact` if it is listed; otherwise the CLI: `bash <skill>/callgraph.sh impact ...`
(`<skill>` = `.claude/skills/callgraph` or `~/.claude/skills/callgraph`).

- No argument: `impact` (working tree and index against HEAD).
- `staged`: `impact --staged`.
- A range: `impact --diff <range>` (for example `--diff main...HEAD`).
- Add `--depth 2` for callers of callers; above 400 lines use `--compact`.

Then, only for the symbols that have many callers, are a route entry or changed their signature, read the method with
`<file>::<method> --body` and its callers with `callers <file>::<method>`.

Answer in this order: what changed (symbols, routes, pages); the callers worth checking as `path:line`; the tests to run
(the `run:` line); what the output cannot see (Livewire / Filament / Blade links, props / emits, tests that go through an
HTTP route, `?` name-only callers). Do not edit and do not run the tests.
