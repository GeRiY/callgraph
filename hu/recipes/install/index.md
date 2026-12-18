> A callgraph recept-fájlok a .claude/ vagy ~/.claude/ mappába egy curl sorral, MCP Claude Code-hoz, Cursorhoz és VS Code-hoz, és az ellenőrzés.

Source: https://callgraph.eu/hu/recipes/install/

# A receptek telepítése

Projekt vagy globális, egy `curl` sor fájlonként, MCP-változat Claude Code-hoz, Cursorhoz és VS Code-hoz, és hogyan ellenőrizd, hogy működik.

## Projekt vagy globális

Előbb magát a callgraphot kell [telepíteni](https://callgraph.eu/hu/#install). Utána válaszd ki, hova kerüljenek a fájlok:

- **Projekt** (`.claude/` a repóban): a fájlok bekerülnek a verziókezelésbe, és az egész csapat megkapja őket. Az alábbi parancsok ezt használják.
- **Globális** (`~/.claude/`): minden projektedhez. A `-o` utáni útvonalban `.claude/` helyett írj `~/.claude/`-t.

Minden fájl sima szöveg, ezért megnyithatod az oldalán, a gombbal kimásolhatod és magad is elmentheted. Frissítéshez futtasd újra ugyanazt a sort.

## Egy sor fájlonként

A `--create-dirs` létrehozza a mappát, ha hiányzik. Agentek:

```
curl --create-dirs -fsSLo .claude/agents/cg-explorer.md https://callgraph.eu/recipes/files/cg-explorer.md
curl --create-dirs -fsSLo .claude/agents/cg-editor.md https://callgraph.eu/recipes/files/cg-editor.md
curl --create-dirs -fsSLo .claude/agents/cg-reviewer.md https://callgraph.eu/recipes/files/cg-reviewer.md
curl --create-dirs -fsSLo .claude/agents/cg-test-finder.md https://callgraph.eu/recipes/files/cg-test-finder.md
```

Slash commandok:

```
curl --create-dirs -fsSLo .claude/commands/where.md https://callgraph.eu/recipes/files/where.md
curl --create-dirs -fsSLo .claude/commands/impact.md https://callgraph.eu/recipes/files/impact.md
curl --create-dirs -fsSLo .claude/commands/trace.md https://callgraph.eu/recipes/files/trace.md
curl --create-dirs -fsSLo .claude/commands/dead-code.md https://callgraph.eu/recipes/files/dead-code.md
curl --create-dirs -fsSLo .claude/commands/rename.md https://callgraph.eu/recipes/files/rename.md
curl --create-dirs -fsSLo .claude/commands/add-endpoint.md https://callgraph.eu/recipes/files/add-endpoint.md
```

Skillek (mindegyik külön mappában, a fájl neve `SKILL.md`) és a szabály-szöveg:

```
curl --create-dirs -fsSLo .claude/skills/laravel-feature/SKILL.md https://callgraph.eu/recipes/files/laravel-feature.md
curl --create-dirs -fsSLo .claude/skills/vue-composable-client/SKILL.md https://callgraph.eu/recipes/files/vue-composable-client.md
curl --create-dirs -fsSLo .claude/skills/cg-modify/SKILL.md https://callgraph.eu/recipes/files/cg-modify.md
curl -fsSL https://callgraph.eu/recipes/files/callgraph-rules.md >> CLAUDE.md
```

A szabály-sor a `CLAUDE.md` végére fűz; csak egyszer futtasd. Az opcionális szigorú hook (a többihez nem kell) az [agentek oldalán](https://callgraph.eu/hu/recipes/agents/#hook) van.

Claude Code a futó sessionben is észreveszi az új agenteket és skilleket; ha egy agent, command vagy skill nem jelenik meg, indítsd újra a sessiont.

## MCP-változat

Az MCP-szerverrel az agentek eszközként (`mcp__callgraph__*`) hívják a callgraphot a parancssor helyett. A fájlokat író eszközök (`modify`, `generate`, `rename`, `undo`) alapból ki vannak kapcsolva; add hozzá a `--generate`-et, ha a cg-editor és a Laravel-receptek MCP-n át is használják őket.

Claude Code:

```
claude mcp add -s user callgraph -- ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph mcp --auto-update --generate
```

Cursor és VS Code: ugyanezt a szervert tedd a `.cursor/mcp.json` vagy `.vscode/mcp.json` fájlba az [MCP oldal](https://callgraph.eu/hu/mcp/) szerint, és az író eszközökhöz add az `args`-hoz a `"--generate"`-et. A `callgraph.sh setup --client cursor` (vagy `vscode`, `claude`) megírja a szerver-bejegyzést és egy rövid szabályt; a `--dry-run` megmutatja, mit írna. Az általa írt bejegyzés `--generate` nélkül indítja a `callgraph mcp`-t: ha kellenek az író eszközök, add hozzá magad az `args`-hoz.

```
bash ~/.claude/skills/callgraph/callgraph.sh setup --client cursor,vscode --dry-run
```

## Cursor rules

A fenti agent-, command- és skill-fájlok Claude Code formátumok. Cursorban ugyanez a szokás egy rule-fájl; az MCP-eszközök nevére (`locate`, `outline`, `method_body`, `find_callers`, `impact`) van írva. A `setup --client cursor` egy egymondatos szabályt ír ugyanebbe a fájlba (`.cursor/rules/callgraph.mdc`); ez a hosszabb felülírja:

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

Telepítés:

```
curl --create-dirs -fsSLo .cursor/rules/callgraph.mdc https://callgraph.eu/recipes/files/callgraph.mdc
```

VS Code-hoz és GitHub Copilothoz a `setup --client vscode` egy rövid blokkot ír a `.github/copilot-instructions.md` fájlba; a hosszabb szokáshoz a fenti Cursor-szabály listáját (a fejléc nélkül) másold ebbe a fájlba.

## Ellenőrzés

- A szerver: Claude Code-ban `claude mcp list` (a callgraph legyen connected), vagy kérd meg az agentet, hogy sorolja fel a callgraph eszközeit.
- A parancssor: a `bash ~/.claude/skills/callgraph/callgraph.sh locate refund` (projekt-telepítésnél `bash .claude/skills/callgraph/callgraph.sh`) rangsorolt fájlokat ír (használj egy szót a saját projektedből).
- Az agentek: kérj egyet név szerint („Use the cg-explorer agent: where is X?”); Claude-nak át kell adnia neki a feladatot. A commandok a `/` beírásakor jelennek meg.
- A szokás: egy új sessionben kérdezd meg, hol van megvalósítva valami. Az első eszköz-hívás `locate` legyen, nem Grep.
- A szabályok: ha az agent még mindig grep-pel kezd, nézd meg, hogy a szabály-szöveg a `CLAUDE.md`-ben van-e, és hogy a hozzáadás után újraindítottad-e a sessiont.

## Kapcsolódó

- [Agentek](https://callgraph.eu/hu/recipes/agents/): A négy agent-fájl és az opcionális hook.
- [Slash commandok](https://callgraph.eu/hu/recipes/commands/): A hat command-fájl.
- [Skillek és szabályok](https://callgraph.eu/hu/recipes/skills/): A CLAUDE.md-szöveg és három skill.
- [MCP-szerver](https://callgraph.eu/hu/mcp/): Beállítás Claude Code-hoz, Claude Desktophoz, Cursorhoz és VS Code-hoz.
