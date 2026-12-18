> Put the callgraph recipe files in .claude/ or ~/.claude/ with one curl line each, set up MCP for Claude Code, Cursor and VS Code, and check that it works.

Source: https://callgraph.eu/recipes/install/

# Install the recipes

Project or global, one `curl` line per file, the MCP variant for Claude Code, Cursor and VS Code, and how to check that it works.

## Project or global

callgraph itself must be [installed](https://callgraph.eu/#install) first. Then choose where the files go:

- **Project** (`.claude/` in the repository): the files are committed and the whole team gets them. The commands below use this.
- **Global** (`~/.claude/`): for all your projects. Write `~/.claude/` instead of `.claude/` in the path after `-o`.

Each file is plain text, so you can also open it on its page, copy it with the button and save it yourself. To update a file, run the same line again.

## One line per file

`--create-dirs` makes the folder if it is missing. Agents:

```
curl --create-dirs -fsSLo .claude/agents/cg-explorer.md https://callgraph.eu/recipes/files/cg-explorer.md
curl --create-dirs -fsSLo .claude/agents/cg-editor.md https://callgraph.eu/recipes/files/cg-editor.md
curl --create-dirs -fsSLo .claude/agents/cg-reviewer.md https://callgraph.eu/recipes/files/cg-reviewer.md
curl --create-dirs -fsSLo .claude/agents/cg-test-finder.md https://callgraph.eu/recipes/files/cg-test-finder.md
```

Slash commands:

```
curl --create-dirs -fsSLo .claude/commands/where.md https://callgraph.eu/recipes/files/where.md
curl --create-dirs -fsSLo .claude/commands/impact.md https://callgraph.eu/recipes/files/impact.md
curl --create-dirs -fsSLo .claude/commands/trace.md https://callgraph.eu/recipes/files/trace.md
curl --create-dirs -fsSLo .claude/commands/dead-code.md https://callgraph.eu/recipes/files/dead-code.md
curl --create-dirs -fsSLo .claude/commands/rename.md https://callgraph.eu/recipes/files/rename.md
curl --create-dirs -fsSLo .claude/commands/add-endpoint.md https://callgraph.eu/recipes/files/add-endpoint.md
```

Skills (each in its own folder, the file is called `SKILL.md`) and the rules text:

```
curl --create-dirs -fsSLo .claude/skills/laravel-feature/SKILL.md https://callgraph.eu/recipes/files/laravel-feature.md
curl --create-dirs -fsSLo .claude/skills/vue-composable-client/SKILL.md https://callgraph.eu/recipes/files/vue-composable-client.md
curl --create-dirs -fsSLo .claude/skills/cg-modify/SKILL.md https://callgraph.eu/recipes/files/cg-modify.md
curl -fsSL https://callgraph.eu/recipes/files/callgraph-rules.md >> CLAUDE.md
```

The rules line appends to `CLAUDE.md`; run it once. The optional strict hook (not needed for the rest) is on the [agents page](https://callgraph.eu/recipes/agents/#hook).

Claude Code picks up new agents and skills in a running session; if an agent, command or skill does not show up, restart the session.

## MCP variant

With the MCP server the agents call callgraph as tools (`mcp__callgraph__*`) instead of the command line. The tools that write files (`modify`, `generate`, `rename`, `undo`) are off by default; add `--generate` if you want cg-editor and the Laravel recipes to use them over MCP.

Claude Code:

```
claude mcp add -s user callgraph -- ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph mcp --auto-update --generate
```

Cursor and VS Code: put the same server in `.cursor/mcp.json` or `.vscode/mcp.json` as described on the [MCP page](https://callgraph.eu/mcp/), and add `"--generate"` to `args` for the write tools. `callgraph.sh setup --client cursor` (or `vscode`, `claude`) writes the server entry and a short rule for you; `--dry-run` shows what it would write. The entry it writes runs `callgraph mcp` without `--generate`: add that to `args` yourself if you want the write tools.

```
bash ~/.claude/skills/callgraph/callgraph.sh setup --client cursor,vscode --dry-run
```

## Cursor rules

The agent, command and skill files above are Claude Code formats. For Cursor the same habit is a rule file; it is written for the MCP tool names (`locate`, `outline`, `method_body`, `find_callers`, `impact`). `setup --client cursor` writes a one-sentence rule to the same file, `.cursor/rules/callgraph.mdc`; this longer one replaces it:

`.cursor/rules/callgraph.mdc`:

```
---
description: Use callgraph to find and understand code before reading files
alwaysApply: true
---

callgraph is available as an MCP server (`callgraph`). Use its tools instead of grep, file search and whole-file reads
to find and understand code.

- Before searching for code, call `locate` with every name and term of the task in one call.
- Then call `outline` on the top file, and `method_body` for the one or two methods you need. Do not read whole files.
- Who calls it: `find_callers` with the name (`depth: 2` for callers of callers). Before you change a signature, check
  the callers.
- Use grep only for exact text (a log message, a config value). Read only a line range you already know.
- After an edit call `impact`: it lists the callers of what you changed and the tests to run.
- `?` in a result means a name-only guess. `⚠ syntax error` means the file was parsed only partly: read it directly.
```

Install:

```
curl --create-dirs -fsSLo .cursor/rules/callgraph.mdc https://callgraph.eu/recipes/files/callgraph.mdc
```

For VS Code and GitHub Copilot, `setup --client vscode` writes a short block to `.github/copilot-instructions.md`; for the longer habit, copy the list of the Cursor rule above (without its header) into that file.

## Check that it works

- The server: in Claude Code run `claude mcp list` (callgraph should be connected), or ask the agent to list callgraph's tools.
- The command line: `bash ~/.claude/skills/callgraph/callgraph.sh locate refund` (project install: `bash .claude/skills/callgraph/callgraph.sh`) prints ranked files (use a word from your project).
- The agents: ask for one by name ("Use the cg-explorer agent: where is X?"); Claude should hand the task to it. The commands appear when you type `/`.
- The habit: ask "where is X implemented?" in a new session. The first tool call should be `locate`, not Grep.
- The rules: if the agent still greps first, check that the rules text is in `CLAUDE.md` and that the session was restarted after you added it.

## Related

- [Agents](https://callgraph.eu/recipes/agents/): The four agent files and the optional hook.
- [Slash commands](https://callgraph.eu/recipes/commands/): The six command files.
- [Skills and rules](https://callgraph.eu/recipes/skills/): The CLAUDE.md text and three skills.
- [MCP server](https://callgraph.eu/mcp/): Setup for Claude Code, Claude Desktop, Cursor and VS Code.
