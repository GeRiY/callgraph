> Ready-made Claude Code agents, slash commands, skills and CLAUDE.md rules that make an AI agent use callgraph: find code, change it safely, review a change.

Source: https://callgraph.eu/recipes/

# Recipes: agents, commands and skills for callgraph

Ready-made files for Claude Code that tell an AI agent how to use callgraph: find code, change it, review a change. Copy a file from the page or fetch it with one `curl` line. All files are MIT.

## What is what

An agent is a helper with its own instructions and its own list of tools (a file in `.claude/agents/`). A slash command is a saved prompt that you start with `/name` (a file in `.claude/commands/`), and a skill is a how-to that the agent can load by itself when the task fits, or when you name it (`.claude/skills/<name>/SKILL.md`). A hook is a script that runs before or after a tool call and can refuse it.

All recipes assume that callgraph is [installed](https://callgraph.eu/#install). They use the MCP tools when the server is set up, and the `callgraph.sh` command line otherwise.

## Find code

- [cg-explorer (agent)](https://callgraph.eu/recipes/agents/#cg-explorer): Read-only navigation: locate, outline, one method, callers.
- [/where <task>](https://callgraph.eu/recipes/commands/#where): Which files and methods does this task touch?
- [/trace <route>](https://callgraph.eu/recipes/commands/#trace): A route, action or page end to end, with side effects.
- [Rules for CLAUDE.md](https://callgraph.eu/recipes/skills/#rules): The text that makes agents reach for callgraph before Grep.

## Change code

- [cg-editor (agent)](https://callgraph.eu/recipes/agents/#cg-editor): Finds the method, edits by address with modify, checks the callers.
- [cg-modify (skill)](https://callgraph.eu/recipes/skills/#cg-modify): How to edit by line number or method name, in one call.
- [/rename <old> <new>](https://callgraph.eu/recipes/commands/#rename): A route, class, method or whole concept, project-wide, with --dry first.
- [/dead-code](https://callgraph.eu/recipes/commands/#dead-code): Unused methods and dead branches, checked before you delete.

## Review a change

- [cg-reviewer (agent)](https://callgraph.eu/recipes/agents/#cg-reviewer): The git diff as callers, routes, pages and tests to run.
- [/impact](https://callgraph.eu/recipes/commands/#impact): What does my change affect? One command on the diff.
- [cg-test-finder (agent)](https://callgraph.eu/recipes/agents/#cg-test-finder): Which tests cover this, and what has none.

## Laravel / Vue

- [/add-endpoint <Model>](https://callgraph.eu/recipes/commands/#add-endpoint): A REST API and its typed client in one step (laravel:X[api], from 1.8.0).
- [laravel-feature (skill)](https://callgraph.eu/recipes/skills/#laravel-feature): A whole feature: requests, controller, routes, Inertia pages.
- [vue-composable-client (skill)](https://callgraph.eu/recipes/skills/#vue-composable-client): A composable and a REST client that matches the routes.

## Start here

- [Install the files](https://callgraph.eu/recipes/install/): Project or global, one curl line per file, MCP and Cursor, how to check.
- [One snippet is enough to begin](https://callgraph.eu/recipes/skills/#rules): Add the rules text to CLAUDE.md first; add agents later.

## Related

- [MCP server](https://callgraph.eu/mcp/): Set up callgraph as an MCP server for Claude Code, Cursor and VS Code.
- [modify](https://callgraph.eu/modify/): Edit lines by address: the tool behind cg-editor and cg-modify.
- [Generator & rename](https://callgraph.eu/gen/): gen, rename and undo, used by the Laravel and Vue recipes.
- [locate](https://callgraph.eu/locate/): The first call in every navigation recipe.
