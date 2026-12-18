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
