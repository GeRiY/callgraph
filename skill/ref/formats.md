# callgraph — formats and views

`CG=<skill>/callgraph.sh`, as in [SKILL.md](../SKILL.md).

## Which `--format` is for what

| Format | What it gives |
|---|---|
| `outline` (default) | structure + calls by category |
| `api` | public contract + docblock, without implementation |
| `flow` | if/match/switch branches with line ranges (condition → what it calls); narrow with `::method` |
| `summary` | directory: one line per file |
| `hotspots` | file: top 20 methods by in/out degree and cyclomatic complexity; directory: top 15 by PageRank (`pr` 0-1000, in/out); dir + `--limit N`: also `longest functions` and lines per directory |
| `unused` | directory: methods no non-test code calls (high / medium, `--full` adds low), skipping framework entry points (routes, listeners, mail / notification hooks, relations, accessors, scopes), interface implementations, dynamic / string / Blade-called names; test-only callers listed apart; `dead branch (N): A::x → B::y` = unreached methods calling each other, header `M unreachable from K entry points` |
| `arch` | directory: layers + layer-to-layer calls (none named: `layers by dependency`, from calls), upward / layer-skipping call violations (also via global helper functions), call cycles with witness path and call sites |
| `clusters` | directory: feature slices, files that call each other most (calls, events, jobs, HTTP, Inertia pages); per cluster: name, size, cohesion 0-1, top files, links; `--full` all |
| `coverage` | undocumented public methods; per file `untested N/M: name L60, …` (no test reaches it) |
| `stats` | category statistics |
| `mermaid` / `dot` | for visualization (inheritance and call edges) |
| `json` / `jsonl` | raw graph (not limited); `jsonl` is callgraph's native output |

Framework views (`--format routes|middleware|validation|jobs|events|providers|magic|di|views`, Laravel + Inertia
`ziggy|forms|models|inertia`, any project `i18n`, `classes`): [php.md](php.md). A `📝 …` line (or a
trailing `📝 N`) is a note left by a person or an agent: read it before changing that code (see Notes in [reference.md](reference.md)).

## Output limit

Above 400 lines the directory outline switches to `summary`, the single-file outline to a method index, `--grep` to
1 line per match; `--body` / `--lines` / `--depth` stop at 400 lines, `--strings` at 40 per file / 120 in all
(`--limit N`; digit variants collapse: `L2-L601 ×600 "x #"`). Narrow down (`::name`, `--grep`, subdirectory);
`--full` turns the limit off. The threshold: `CALLGRAPH_OUT_LIMIT`. A leading `KEY=value` argument is passed on as an
environment variable.

`locate --all`: at most 40 files; a glob or `Name.js` matches file names. `::<Type>` (struct / enum / class instead of a method) prints the type's span.

## Limits

Dynamic calls (`obj[key]()`) are not resolved; `--guess` adds name-only matches. `⚠ syntax error`: the file parsed only partly, read it directly.
dynamic calls and magic methods are marked `dynamic_call` in the outline (PHP, JS / TS / Vue, Python;
listed last, the target is the called expression); they are not caller edges, so `--grep` / `--depth` / `locate` ignore
them — `--depth` only notes how many callers contain one ("check them by hand"). For the exact control logic you need
`--body` (compact, comments kept; `--raw` gives the exact text).
The code before and after the broken part is still mapped (JS / TS / Vue, Rust: from the next top-level function,
class or item on); only the broken part is missing. The exit code stays 0; in CI add `--strict` (or set
`CALLGRAPH_STRICT=1`): `show`, `locate` and `profile` then exit with code 3 when a file they read has a syntax error,
with the same output.

`--signatures` (or `CALLGRAPH_SIGNATURES=1`) prints the signature on the outline method lines.
