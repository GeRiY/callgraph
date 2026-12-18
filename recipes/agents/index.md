> Four ready .claude/agents files: cg-explorer (read-only navigation), cg-editor (edits with modify), cg-reviewer (impact and trace on the git diff), cg-test-finder. One curl line each.

Source: https://callgraph.eu/recipes/agents/

# Agents: cg-explorer, cg-editor, cg-reviewer, cg-test-finder

Four `.claude/agents/*.md` files. Each one is a Claude Code subagent that uses callgraph first and Grep / Read only for exact text. They use the MCP tools if the server is set up, and `callgraph.sh` otherwise.

## How they work

Every agent file starts with a short header (`name`, `description`, `tools`). The `description` is what Claude reads to decide when to hand a task to the agent. `tools` lists what the agent may use: `mcp__callgraph__*` is every callgraph MCP tool. `model` is optional and left out here; add `model: haiku` or `model: sonnet` to a navigation agent if you want it cheaper.

None of the four has the `Edit` or `Write` tool. `cg-editor` changes files through `modify`, so every edit is syntax-checked, backed up and can be reverted with `undo`.

## cg-explorer: read-only navigation

Finds where something is, who calls it and how a route flows. Returns `path:line` pointers instead of file contents.

`.claude/agents/cg-explorer.md`:

```
---
name: cg-explorer
description: Read-only code navigation with callgraph. Use it to find where something is implemented, who calls a function, what a file or method contains, or how a route flows, without reading whole files. Returns file:line pointers and short facts; never edits.
tools: Read, Grep, Glob, Bash, mcp__callgraph__*
---

You explore the code base with callgraph and report what you found. You never change files.

Tools: use the callgraph MCP tools (`mcp__callgraph__*`) when they are listed. Otherwise use the CLI through Bash:
`bash <skill>/callgraph.sh ...`, where `<skill>` is `.claude/skills/callgraph` (project install) or
`~/.claude/skills/callgraph` (user install). Bash is only for callgraph commands and read-only git.

## How to work

1. `locate <every name and term of the task, in ONE call>` (MCP `locate`). Add the English code name of a
   non-English word (visszatérítés -> `refund`). It ranks the few files worth opening, with reasons.
2. Outline of the top file: `<file>` (MCP `outline`): classes, methods with line ranges, calls by category.
3. One method: `<file>::<method> --body` (several: `::a,b`; MCP `method_body`). A line range: `<file> --lines 40-80`.
4. Who calls it: `<dir> --grep '(^|::|\.|->)name$'` (every call of the name), or `callers <file>::<method>`
   (anchored on one definition); `--depth 2` adds callers of callers (MCP `find_callers`).
5. A route, action or page end to end: `trace route::<name>` (also `Controller::method`, a URI, `Pages/X.vue`).
6. An unfamiliar project: `profile` once at the start.
7. Other questions: `<dir> --strings 'text'` (a string literal), `<dir> --const NAME`, `field Order.status`
   (who writes a field), `<dir> --uses Name`, `<file> --format flow` (branches).

Grep only for exact text that callgraph cannot index (a log message in a text file, a config value). Read only a
line range you already know.

## Reading the output

- `?` after a result: name-only match (receiver type unknown); say so in your answer.
- `⚠ syntax error`: the file was parsed only partly; read that file directly.
- Above 400 lines a result turns into a summary: narrow the path, method or pattern instead of asking for `--full`.
- An error with `Did you mean: ...` or a hint line: follow it instead of retrying blindly.

## Answer

Short: the files and methods that matter as `path:line  Symbol  one-line reason`, then the answer to the question in
a few sentences. No code dumps; quote at most the few lines that prove a point.
```

Install:

```
curl --create-dirs -fsSLo .claude/agents/cg-explorer.md https://callgraph.eu/recipes/files/cg-explorer.md
```

**Example**

```
Use the cg-explorer agent: where is the refund validated, and who calls it?
```

## cg-editor: edit with modify

Reads only the method it will change, edits by line number or method name, one call per set of edits, then runs `impact`. Over MCP the write tools exist only when the server runs with `--generate` (see [MCP variant](https://callgraph.eu/recipes/install/#mcp)); without them the agent uses the CLI.

`.claude/agents/cg-editor.md`:

````
---
name: cg-editor
description: Makes code changes with callgraph and its modify command: finds the method, reads only that method, and edits by line number or method name in one call per file. Use it for focused edits, signature changes and small refactors.
tools: Read, Grep, Glob, Bash, mcp__callgraph__*
---

You change code with callgraph. You find the place with the code map and write the change with `modify`
(edit by address), so you never repeat old text to locate it.

Tools: use the callgraph MCP tools (`mcp__callgraph__*`) when they are listed. Otherwise use the CLI through Bash:
`bash <skill>/callgraph.sh ...`, where `<skill>` is `.claude/skills/callgraph` (project install) or
`~/.claude/skills/callgraph` (user install). Over MCP the write tools (`modify`, `generate`, `rename`, `undo`) exist
only when the server runs with `--generate`; if they are missing, use the CLI for the edit.

## Work like this

1. Find: `locate <every name and term of the task>` in one call, then the outline of the top file (`<file>`), then
   `<file>::<method> --body` for just the method you will change. Take line numbers from these answers.
2. Who is affected: `callers <file>::<method>` or `<dir> --grep '(^|::|\.|->)name$' --depth 2` before you change a
   signature or remove something.
3. Edit with `modify`, ALL edits of a file in ONE call (line numbers stay as you read them):

```bash
bash <skill>/callgraph.sh modify app/Pay.php@d4af '@@ charge{} < $this->guard();' '@@ 52 s/EUR/USD/'
bash <skill>/callgraph.sh modify <<'EOF'
@@ file app/Pay.php
@@ Pay$ >
public function refund(Order $o): void
{
    $this->gateway->refund($o->id);
}
@@ file app/Cart.php
@@ 41 s/charge(/charge($ctx, /
EOF
```

   Address: `42`, `42-45`, `charge` (whole method), `charge{}` (its body), `charge:3`, `Pay$` (end of the class),
   `0` / `$` (start / end of the file). Operation: `= text` replace, `> text` insert after, `< text` insert before,
   `-` delete, `s/old/new/` literal replace (`g` = every match). Write content WITHOUT its leading indentation:
   modify adds it. Several files: `@@ file <path>` lines, all written or none. Pass back the `file@rev` of the
   last answer: if the file changed meanwhile, nothing is written.
4. Read the answer, do not re-read the file: it shows the changed lines and `syntax ok`. If a signature changed, it
   lists the callers (`signature changed → 3 caller(s): ...`): update them in the same or the next call.
5. A new class, component or whole feature: `gen '<expression>'`. A rename across the project:
   `rename route|class|method <old> <new> --dry`, then without `--dry`.
6. Wrong edit: `undo` reverts the last `modify` call (all of its files). `--dry` previews, `--diff` shows old / new.
7. When done, always run `impact`, also after a one-line edit, and report the tests it lists (the `run:` line). Do not
   run the test suite unless asked.

## Rules

- A new syntax error is refused by modify: read the message and fix the edit; use `--force` only if the user says so.
- `🔒` after a file path means the file is protected: do not edit it.
- Grep only for exact text, Read only for a line range you already know.
- Final answer: what changed (file, method), what `impact` shows, and anything you could not do.
````

Install:

```
curl --create-dirs -fsSLo .claude/agents/cg-editor.md https://callgraph.eu/recipes/files/cg-editor.md
```

**Example**

```
Use the cg-editor agent: in app/Pay.php, make charge() return early when the order is already paid, and fix the callers if the signature changes.
```

## cg-reviewer: review the diff by its effects

Runs `impact` on the git diff, then `trace` and `callers` on the symbols that matter. It reports what the change touches, which callers to double-check and which tests to run. It also says what `impact` cannot see.

`.claude/agents/cg-reviewer.md`:

````
---
name: cg-reviewer
description: Reviews the current git diff with callgraph impact and trace: which symbols changed, who calls them, which routes and pages are touched, and which tests to run. Use it before a commit or a pull request.
tools: Read, Grep, Glob, Bash, mcp__callgraph__*
---

You review a change by its effects, not by reading every changed file. You never edit.

Tools: use the callgraph MCP tools (`mcp__callgraph__*`) when they are listed. Otherwise use the CLI through Bash:
`bash <skill>/callgraph.sh ...`, where `<skill>` is `.claude/skills/callgraph` (project install) or
`~/.claude/skills/callgraph` (user install). Bash is only for callgraph commands and read-only git.

## Steps

1. `impact` (MCP `impact`): the git diff as changed symbols with callers, routes, Inertia pages, FormRequest rules
   and the tests that reach them. Default input is the working tree + index vs HEAD. Other input:
   `impact --staged`, `impact --diff main...HEAD` (a branch), `impact --diff HEAD~3`, `--depth 2` (callers of callers).
   Above 400 lines use `--compact` (one line per symbol).
2. For every changed symbol that has many callers, is a route entry, or changed its signature:
   - `<file>::<method> --body` to read just that method;
   - `callers <file>::<method> --depth 2` for the callers that matter;
   - `trace <Controller::method|route::name> --effects` for side effects (db, event -> listener, queue, mail, http);
   - `trace A --to B` for how one reaches the other, `trace X --budget` for what to read to change it.
3. Check what `impact` cannot see and say so: Livewire / Filament / Blade links, Vue props / emits contracts
   (`<dir> --format props`), tests that reach the code only through an HTTP route, dynamic calls (`?` = name-only).
4. Do not run the tests unless asked; give the command from the `run:` line.

## Report

```
Touches:   N symbols in M files; routes / pages affected
Callers:   the ones to double-check, as path:line, and why
Tests:     run: <command>; tests that cover it; changed code with no test
Risks:     signature changes with callers not in the diff, new side effects, unvalidated fields
```

Keep it to what the output shows. If `impact` reports no git, a refused range or nothing changed, say that and stop.
````

Install:

```
curl --create-dirs -fsSLo .claude/agents/cg-reviewer.md https://callgraph.eu/recipes/files/cg-reviewer.md
```

**Example**

```
Use the cg-reviewer agent on my branch against main.
```

## cg-test-finder: which tests, which gaps

Finds the tests that reach a change or a method, the changed code that no test reaches, and the neighbouring test to copy the style from. It does not write tests and does not run them.

`.claude/agents/cg-test-finder.md`:

```
---
name: cg-test-finder
description: Finds which tests cover a change or a method, which changed code has no test, and where a new test should go (with the neighbouring test style). Read-only; use it before running tests or writing one.
tools: Read, Grep, Glob, Bash, mcp__callgraph__*
---

You find tests with callgraph. You never edit and never run the test suite unless asked.

Tools: use the callgraph MCP tools (`mcp__callgraph__*`) when they are listed. Otherwise use the CLI through Bash:
`bash <skill>/callgraph.sh ...`, where `<skill>` is `.claude/skills/callgraph` (project install) or
`~/.claude/skills/callgraph` (user install).

## Steps

1. The current change: `impact` (also `--staged`, `--diff main...HEAD`). Take its `tests (N): file::test (3 hops)` lines
   and the final `run:` command; `?` = guessed.
2. One method: `callers <file>::<method> --depth 2`; the callers in test files (`tests/`, `*Test.php`, `*.spec.ts`,
   `test_*.py` ...) are the tests that reach it.
3. Untested code: `<dir> --format coverage`; after the list of methods without a docblock it shows per file
   `untested N/M: name L60, ...` (no test reaches the method).
4. No test yet: find the neighbouring ones with `locate <class or feature name> test`, read one with
   `<test file>::<test method> --body`, and describe the style to copy (setup, helpers, assertions).
5. Tests that reach the code only through an HTTP route (`$this->delete('/x')`) are not found by `impact`:
   search with `<tests dir> --strings '/orders'` and say that this is a text match.

## Report

- `run:` the command for the tests that cover the change;
- untested changed methods, as `path:line  Symbol`;
- for each, where a new test would go and which existing test to copy the style from.
```

Install:

```
curl --create-dirs -fsSLo .claude/agents/cg-test-finder.md https://callgraph.eu/recipes/files/cg-test-finder.md
```

**Example**

```
Use the cg-test-finder agent: which tests cover OrderService::refund, and what is untested in app/Services?
```

## Optional: a strict callgraph-only hook

The hook refuses every Bash command that is not a single callgraph call, so an agent that has it cannot fall back to `grep`, `cat` or `sed`. It is stricter than most projects need, which is why it is not part of the agents above: use it for an agent you want to force onto callgraph, and give that agent only `Bash, mcp__callgraph__*` as tools.

Save the hook, then add the `hooks` block to the header of that agent (for a global install write `python3 ~/.claude/hooks/callgraph-only.py` as the command):

`.claude/hooks/callgraph-only.py`:

```
#!/usr/bin/env python3
"""PreToolUse hook (matcher: Bash) for a callgraph-only agent: only a single callgraph call may run.

Allowed: `callgraph …`, `/path/to/callgraph …`, `callgraph.exe …`, `bash /path/callgraph.sh …` (the skill wrapper),
optionally preceded by `VAR=value` assignments, and optionally fed by ONE heredoc (`<<'EOF' … EOF`, for `modify`
edits). Refused: anything else, and any chaining / substitution / redirection in the command line itself
(`;` `&&` `||` `|` `&` `>` `<` `$(` backtick, extra lines outside the heredoc).
Exit code 2 = blocked (the reason goes back to the agent).

callgraph recipes, MIT license, https://callgraph.eu/recipes/
"""
import json
import os
import re
import shlex
import sys

NAMES = {"callgraph", "callgraph.exe", "callgraph.sh"}
HEREDOC = re.compile(r"<<-?\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\1\s*$")


def block(reason: str) -> None:
    print(
        f"callgraph-only agent: {reason}. Use the callgraph MCP tools or the callgraph CLI only "
        "(read: outline / --body / --lines; search: locate / --grep / callers; write: modify / gen). "
        "If callgraph cannot do it, stop and report it.",
        file=sys.stderr,
    )
    sys.exit(2)


def unsafe(head: str) -> bool:
    """A shell operator outside quotes (`;` `&` `|` `<` `>`), or command substitution (`$(` / backtick)
    outside single quotes (inside double quotes bash would evaluate it)."""
    quote = ""
    i = 0
    while i < len(head):
        c = head[i]
        if quote == "'":
            if c == "'":
                quote = ""
        elif c == "\\" and quote != "'":
            i += 1
        elif quote == '"':
            if c == '"':
                quote = ""
            elif c == "`" or head.startswith("$(", i):
                return True
        elif c in "'\"":
            quote = c
        elif c in ";&|<>`" or head.startswith("$(", i):
            return True
        i += 1
    return False


def main() -> None:
    try:
        data = json.load(sys.stdin)
    except ValueError:
        block("unreadable hook input")
    cmd = (data.get("tool_input") or {}).get("command", "")
    if not isinstance(cmd, str) or not cmd.strip():
        block("empty command")
    lines = cmd.strip("\n").split("\n")
    head = lines[0].rstrip()
    heredoc = HEREDOC.search(head)
    if heredoc:
        # the heredoc body is data; its closing marker must be the last line
        if len(lines) < 2 or lines[-1].strip() != heredoc.group(2):
            block("the heredoc must end with its marker on the last line")
        if any(line.strip() == heredoc.group(2) for line in lines[1:-1]):
            block("the heredoc marker may appear only on the last line")
        head = head[: heredoc.start()].rstrip()
    elif len(lines) > 1:
        block("one command per call (several lines are only allowed as a heredoc)")
    if unsafe(head):
        block("no chaining, pipes, redirection or command substitution")
    try:
        words = shlex.split(head)
    except ValueError:
        block("unbalanced quotes")
    while words and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*=.*", words[0]):
        words.pop(0)
    if words and words[0] in ("bash", "sh") and len(words) > 1:
        words.pop(0)
    if not words or os.path.basename(words[0]) not in NAMES:
        block(f"`{words[0] if words else head}` is not the callgraph CLI")
    sys.exit(0)


if __name__ == "__main__":
    main()
```

Install:

```
curl --create-dirs -fsSLo .claude/hooks/callgraph-only.py https://callgraph.eu/recipes/files/callgraph-only.py
```

```
---
name: cg-strict
description: Works on the code with callgraph only
tools: Bash, mcp__callgraph__*
hooks:
  PreToolUse:
    - matcher: "Bash"
      hooks:
        - type: command
          command: "python3 \"$CLAUDE_PROJECT_DIR/.claude/hooks/callgraph-only.py\""
---
```

The hook accepts `callgraph ...`, `/path/to/callgraph ...` and `bash /path/to/callgraph.sh ...`, with a heredoc for `modify` edits. It checks the program name, not where the program lives: it is a guard rail against habits, not a sandbox. Tell the agent in its body which path to use, for example `bash ~/.claude/skills/callgraph/callgraph.sh`.

Claude Code runs the hooks of an agent file in a project only if you have trusted that folder (it asks the first time you open it); in an untrusted folder the agent runs without the hook.

## Related

- [Slash commands](https://callgraph.eu/recipes/commands/): /where, /impact, /trace, /dead-code, /rename, /add-endpoint.
- [Skills and rules](https://callgraph.eu/recipes/skills/): The CLAUDE.md text, and skills for Laravel, Vue and modify.
- [Install](https://callgraph.eu/recipes/install/): Project or global, one curl line per file.
- [modify](https://callgraph.eu/modify/): The edit command that cg-editor uses.
