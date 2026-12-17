#!/usr/bin/env bash
# callgraph.sh — thin wrapper over the callgraph binary (`callgraph wrap`): compact PHP / JS / TS / Vue file context
# (outline, call graph, method bodies, "where is it called") without reading the file.
# `callgraph.sh set-lang [en|hu]` shows / sets the output language (forwarded to `callgraph set-lang`).
# `callgraph.sh update [--check] [--dev|--force]` updates the skill from GitHub Releases (`--dev`: newest develop build) (forwarded to `callgraph self-update`).
# `callgraph.sh note add|list|rm …` (pilot) manages notes on files / methods (forwarded to `callgraph note`).
# `callgraph.sh refresh [--project alias] [--background] [<path>…]` brings the project graph up to date
# (forwarded to `callgraph refresh`); `callgraph.sh hook install|uninstall|status` manages the Claude Code hook.
# `callgraph.sh locate <term>… [--all] [--project alias]` lists where to start with a task (ranked files + reasons;
# forwarded to `callgraph locate`).
# `callgraph.sh profile [--project alias] [--full]` prints the project profile (forwarded to `callgraph profile`).
# `callgraph.sh callers <file>::<method>|<Type>::<method> [--depth N] [--full] [--project alias]` lists who calls a definition (forwarded to `callgraph callers`).
# `callgraph.sh uses <package> [--calls] [--project alias]` shows where the code uses a dependency (forwarded to `callgraph uses`).
# `callgraph.sh trace <target> [--project alias]` prints the task slice of a route / controller action / page (forwarded to `callgraph trace`).
# `callgraph.sh field <Class>.<field> [--project alias]` lists where a PHP class field is written / read (a Laravel model field: every touchpoint) (forwarded to `callgraph field`).
# `callgraph.sh impact [--diff [<range>|-]] [--staged] [--depth N] [--project alias] [--compact]` lists the changed symbols of the git diff with their callers, routes, pages and tests (forwarded to `callgraph impact`).
# `callgraph.sh deps [--project alias]` lists probably unused / missing / dev-only dependencies (forwarded to `callgraph deps`).
# `callgraph.sh stats [--days N]` shows the local usage stats (forwarded to `callgraph stats`; nothing is sent anywhere).
# `callgraph.sh --version` (or `-V`, `version`) prints the binary's version and platform, and the binary's path.
# `--no-gitignore` with any command: the .gitignore files are not applied (.callgraphignore still is).
# `--strict` (or CALLGRAPH_STRICT=1): show / locate / profile exit with code 3 if a file read had a syntax error.
# `gen '<expr>' [--dry|--write <file>|--into <file>[::Class]|--replace <file>…]` / `undo [<file>]`: code generator (forwarded;
# `--generate` / CALLGRAPH_GENERATE=1 turns on the MCP `generate` tool).
# `--next` (or CALLGRAPH_NEXT=1): a result may end with `↪ rN possible next: [1] …`; `callgraph.sh next rN 1` runs it.
# `callgraph.sh telemetry on|off|status|preview`: opt-in sending of the local stats (only the user turns it on).
# `--project <dir>`: an existing folder (absolute or relative) works without registering it as an alias.
# Help: `callgraph.sh --help` = the short help (skill/help/callgraph-short.{en,hu}.txt, printed by the binary);
# `callgraph.sh help all` = everything (skill/help/callgraph.{en,hu}.txt); `callgraph.sh help <command>` = one command.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$SCRIPT_DIR/lib.sh"

# `--next` bárhol: a javaslat-sor bekapcsolása (CALLGRAPH_NEXT=1); a kapcsoló kikerül, hogy az alparancs-felismerés
# (`locate`, `profile` …) az első argumentumot lássa
args=()
for a in "$@"; do
    if [[ "$a" == --next ]]; then export CALLGRAPH_NEXT=1;
    elif [[ "$a" == --generate ]]; then export CALLGRAPH_GENERATE=1;
    else args+=("$a"); fi
done
set -- "${args[@]+"${args[@]}"}"

if [[ "${1:-}" == set-lang ]]; then
    shift
    run_callgraph set-lang "$@"
fi
if [[ "${1:-}" == update ]]; then
    shift
    run_callgraph self-update "$@"
fi
# jegyzetek (pilot): `callgraph.sh note add|list|rm …` → `callgraph note …` (a --project aliast a bináris oldja fel)
if [[ "${1:-}" == note ]]; then
    run_callgraph "$@"
fi
# előre-frissítés: `callgraph.sh refresh [--project alias] [--background] [<út>…]` → `callgraph refresh …`;
# a Claude Code-hook kezelése: `callgraph.sh hook install|uninstall|status` → `callgraph hook …`
if [[ "${1:-}" == refresh || "${1:-}" == hook ]]; then
    run_callgraph "$@"
fi
# kiindulópont-kereső: `callgraph.sh [--project alias] locate <kifejezés>… [--all]` → `callgraph locate …`
if [[ "${1:-}" == --project && "${3:-}" == locate ]]; then
    run_callgraph locate --project "$2" "${@:4}"
fi
if [[ "${1:-}" == locate ]]; then
    run_callgraph "$@"
fi
# projekt-profil: `callgraph.sh [--project alias] profile [--full]` → `callgraph profile …` (architektúra, rétegek, minták)
if [[ "${1:-}" == --project && "${3:-}" == profile ]]; then
    run_callgraph profile --project "$2" "${@:4}"
fi
if [[ "${1:-}" == profile ]]; then
    run_callgraph "$@"
fi
# csomag-használat: `callgraph.sh [--project alias] uses <csomag> [--calls]` → `callgraph uses …`
if [[ "${1:-}" == --project && "${3:-}" == uses ]]; then
    run_callgraph uses --project "$2" "${@:4}"
fi
if [[ "${1:-}" == uses ]]; then
    run_callgraph "$@"
fi
# feladat-szelet: `callgraph.sh [--project alias] trace <cél>` → `callgraph trace …` (route → controller → szabályok → modellek → oldal)
if [[ "${1:-}" == --project && "${3:-}" == trace ]]; then
    run_callgraph trace --project "$2" "${@:4}"
fi
if [[ "${1:-}" == trace ]]; then
    run_callgraph "$@"
fi
# mező-nézet: `callgraph.sh [--project alias] field <Osztály>.<mező>` → `callgraph field …` (egy PHP-osztály mezőjének írásai / olvasásai)
if [[ "${1:-}" == --project && "${3:-}" == field ]]; then
    run_callgraph field --project "$2" "${@:4}"
fi
if [[ "${1:-}" == field ]]; then
    run_callgraph "$@"
fi
# változtatás hatása: `callgraph.sh [--project alias] impact [--diff [<tartomány>|-]] [--staged] [--depth N]` → `callgraph impact …`
if [[ "${1:-}" == --project && "${3:-}" == impact ]]; then
    run_callgraph impact --project "$2" "${@:4}"
fi
if [[ "${1:-}" == impact ]]; then
    run_callgraph "$@"
fi
# függőség-vizsgálat: `callgraph.sh [--project alias] deps` → `callgraph deps …` (fölösleges / hiányzó / csak dev)
if [[ "${1:-}" == --project && "${3:-}" == deps ]]; then
    run_callgraph deps --project "$2" "${@:4}"
fi
if [[ "${1:-}" == deps ]]; then
    run_callgraph "$@"
fi
# hívók: `callgraph.sh [--project alias] callers <fájl>::<metódus> | <Típus>::<metódus> [--depth N] [--full]` → `callgraph callers …`;
# MCP / kliens-beállítás: `callgraph.sh setup …` → `callgraph setup …`
if [[ "${1:-}" == --project && "${3:-}" == callers ]]; then
    run_callgraph callers --project "$2" "${@:4}"
fi
if [[ "${1:-}" == callers || "${1:-}" == setup ]]; then
    run_callgraph "$@"
fi
# helyi használati statisztika: `callgraph.sh stats [--days N]` → `callgraph stats …` (hálózat nincs);
# a beküldés opt-in kezelése: `callgraph.sh telemetry on|off|status|preview` → `callgraph telemetry …`
if [[ "${1:-}" == stats || "${1:-}" == telemetry ]]; then
    run_callgraph "$@"
fi
# javasolt következő lépés: `callgraph.sh next r7 1[,3] [--project alias]` → `callgraph next …`
if [[ "${1:-}" == next ]]; then
    run_callgraph "$@"
fi
# kódgenerátor: `callgraph.sh gen '<kifejezés>' [--dry|--write|--into|--replace …]` → `callgraph gen …`;
# biztonságos átnevezés: `callgraph.sh rename route|class|method <régi> <új> [--dry]` → `callgraph rename …`;
# címzett sor-szerkesztés: `callgraph.sh modify <fájl>[@rev] '@@ <hol> <művelet>' …` → `callgraph modify …`;
# a legutóbbi módosítás visszavonása (verem, lépésenként): `callgraph.sh undo [<fájl>]` → `callgraph undo …`
if [[ "${1:-}" == gen || "${1:-}" == rename || "${1:-}" == undo || "${1:-}" == modify ]]; then
    run_callgraph "$@"
fi
# verzió: `callgraph.sh --version|-V|version` → `callgraph --version` + a bináris helye (nem a show-súgó)
if [[ $# -eq 1 && ( "$1" == --version || "$1" == -V || "$1" == version ) ]]; then
    bin="$(callgraph_bin)"
    [[ -n "$bin" ]] || run_callgraph --version   # nincs bináris: a run_callgraph hibaüzenete, kilépési kód 1
    CALLGRAPH_SKILL_DIR="$LIB_DIR" "$bin" --version || exit $?
    msg "binary: $bin" "bináris: $bin"
    exit 0
fi
# súgó: a bináris rövid súgója (`help all` = a teljes, `help <parancs>` = egy parancs részletei); bináris híján
# a teljes súgó-fájl
for a in "$@"; do
    case "$a" in --help|-h|help)
        if [[ -n "$(callgraph_bin)" ]]; then
            [[ "$1" == help ]] && run_callgraph "$@"
            run_callgraph --help
        fi
        print_help "${BASH_SOURCE[0]}"; exit 0 ;;
    esac
done
run_callgraph wrap "$@"
