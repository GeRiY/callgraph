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
