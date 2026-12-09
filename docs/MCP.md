# MCP-szerver mód (`callgraph mcp`)

A callgraph kétféleképpen használható, a kettő egymás mellett, párhuzamosan is:

1. **Skill / CLI (Claude Code)** — `callgraph.sh …` / `callgraph show …`, a `skill/SKILL.md` útmutatásával. Ez
   változatlan, teljes értékűen támogatott.
2. **MCP-szerver (bármely MCP-kliens)** — `callgraph mcp` a [Model Context Protocol](https://modelcontextprotocol.io)
   szervere stdio-n. Claude Desktop, Cursor, VS Code (Copilot), Claude Code vagy más MCP-kliens ugyanazokat a
   lekérdezéseket eszközként (tool) hívja.

Az MCP-mód a hivatalos Rust SDK-ra (`rmcp`) épül, és a meglévő lekérdező-motort futtatja: a válasz szövege bájtra
ugyanaz a tömör kimenet, amit a `callgraph show` kiír (ez a token-hatékony rész), ugyanazzal a kimeneti korláttal.

## Eszközök

| Eszköz | Paraméterek | Mit ad | CLI-megfelelő |
|---|---|---|---|
| `locate` | `terms` (egy string vagy lista), `project?`, `all?` | honnan induljak: a feladat neveiből / fogalmaiból rangsorolt fájlok (alapból 5, `all: true`: mind), fájlonként az indoklással | `locate <kifejezés>… [--all]` |
| `outline` | `path`, `project?`, `format?` (`outline`\|`api`\|`flow`\|`summary`\|`hotspots`\|`arch`\|`stats`), `method?`, `full?` | fájl / mappa szerkezete; `method`-dal egy metódus hívás-gráfja | `show <út>[::m] --format <f>` |
| `method_body` | `path`, `method` (egy név stringként vagy névtömb), `project?`, `doc?`, `raw?`, `full?` | a metódus(ok) forrása sorszámozva, tömören (docblock és üres sorok nélkül, a törzsbeli megjegyzések maradnak; a kihagyott docblockot a fejléc jelzi); `doc: true`: docblockkal, `raw: true`: szűretlenül | `show <út>::m --body [--doc\|--raw]` |
| `find_callers` | `pattern`, `path?`, `project?`, `depth?` (1–5), `guess?`, `full?` | ki hívja; `depth` > 1: hatáselemzés | `show <út> --grep <minta> --depth N [--guess]` |
| `search` | `kind` (`strings`\|`constants`\|`uses`), `pattern`, `path?`, `project?`, `layer?`, `full?` | string-literál / konstans helye; `uses`: egy név (`x`, `Class.x`, `'key'`) minden érintése | `show <út> --strings` / `--const` / `--uses` |
| `framework_view` | `view` (`routes`\|`middleware`\|`validation`\|`jobs`\|`events`\|`providers`\|`magic`\|`di`\|`views`\|`inertia`), `path`, `project?`, `full?` | framework-nézet | `show <út> --format <nézet>` |
| `trace` | `target` (route-név `route::x`, `route:GET:/uri`, URI, `Ctrl::metódus`, `Pages/X.vue`, `livewire:counter`, `filament:posts`; az `effects` / `to` / `budget` mellett `fájl::metódus` is), `project?`, `effects?`, `depth?` (1–8), `to?`, `budget?` | feladat-szelet ≤ 30 sorban: route → middleware → controller-akció → FormRequest-szabályok (`*` = kötelező) → modellek táblával → Inertia-oldal props-szal → gyerek-komponensek; JS-szerver route a kliens-hívóival; ismeretlen cél: a legközelebbi nevek (statisztikában: `framework_view`) | `trace <cél>` |
| `impact` | `diff?` (revízió-tartomány: `main...HEAD`, `HEAD~3`; nélküle a munkafa + index a HEAD-hez képest), `staged?`, `depth?` (1–3), `project?` | mit érint a változtatás: a git diff módosult szimbólumai a hívóikkal (`?` = csak név szerint), a módosult controller-metódus route-jai / Inertia-oldalai / FormRequest-szabályai és a hívó tesztek (statisztikában: `find_callers`) | `impact [--diff <tartomány>] [--staged] [--depth N]` |
| `notes` (pilot) | `pattern?` (regex a szövegre / horgonyra; üres = mind), `path?`, `project?` | a fájlokhoz / metódusokhoz írt jegyzetek: `út[::metódus]  idő  📝 szöveg`, `[orphaned]`, ha a metódus már nincs; csak akkor van a listán, ha a munkakönyvtárban vagy egy regisztrált projektben van jegyzet (a szerver indulásakor) | `show <út> --notes <minta>` |
| `projects` | — | a regisztrált aliasok és gyökereik; csak akkor van a listán, ha van regisztrált alias, vagy a munkakönyvtár nem projekt | `projects.sh list` |
| `guide` | `topic` (nem kötelező) | az alap skill-útmutató (`SKILL.md` törzse, frontmatter nélkül), vagy a `topic` referencia-fájlja | `skill/SKILL.md` |
| `project_profile` | `project?`, `full?` | projekt-profil: architektúra, rétegek mappával és fájlszámmal, minták, a rétegek közti hívásirány, ismeretlen mappák (~15 sor; `full`: mappánként) | `profile [--full]` |

Réteg-paraméterek (opcionálisak, alapból a kimenet változatlan): `layer` (`outline`, `search`, `find_callers`: csak az
adott réteg — vagy vesszős lista — fájljai, pl. `"service"`; CLI: `--layer`), `by_layer` (`find_callers`: a hívók
rétegek szerint, a hívotthoz legközelebbi elöl, `[réteg]` címkével; CLI: `--by-layer`).

Az eszköz-leírások (`tools/list`) rövidek, de mindegyikben van egy példa-hívás és a fő buktató (pl. `find_callers`:
a név szerinti mintával kezdd; `method_body`: a `method` string vagy lista, alapból tömör, a `raw` adja a pontos
szöveget; `outline`: a metódus a `method` paraméterbe megy, nem `path::method` alakban).

Indulási keret (minden munkamenetben fizetett bemenet; `tests/mcp_server.rs::startup_token_budget_does_not_grow` őrzi):
a `tools/list` leírásai nem ismétlik, amit egy paraméter leírása már elmond; a `project` paraméter csak típus (a neve
elmondja); a `notes` és a `projects` csak akkor van a listán, ha adhat választ (`QueryRunner::listing`); a csak olvasó
eszközökön három annotáció áll (`readOnlyHint`, `destructiveHint`, `openWorldHint` — a katalógusok ezeket kérik; az
`idempotentHint` csak író eszközön mond valamit). Az `initialize` útmutatója a profillal együtt 2 kB alatt marad: a
kliensek ott levágják, és a profil a végén áll.

A bemeneti sémák a `tools/list`-ben karcsúsítva mennek ki (`src/mcp/server.rs::slim_schema`; indulási token minden
kliensnél): nincs `$schema`, `default: null | false`, `format` (`uint8`…), `minimum: 0` / `maximum: 255`, üres string
alapérték (`default: ""`) és `$defs` tábla (a felsorolások és a string | tömb alak helyben kifejtve, `$ref` nélkül), és
az opcionális mezők típusa `"string"` a `["string","null"]` helyett. A deszerializáló nem változott: a kihagyott mező
és a kifejezett `null` egyaránt elfogadott.

- A `path` a projekt-gyökérhez képest értendő; elhagyva (ahol opcionális) a teljes gyökér.
- A `project` egy regisztrált alias (`projects.sh add <alias> <út>`, a `projects.json`-ból); nélküle a gyökér a
  szerver munkakönyvtára.
- **Kimeneti korlát:** mint a CLI-ben — 400 sor fölött a mappás outline `summary`-ra, az egyfájlos metódus-indexre
  vált (a küszöb: `CALLGRAPH_OUT_LIMIT`). A `full: true` a `--full` megfelelője, csak indokolt esetben.
- **`impact`:** a szerver közvetlenül a `crate::impact`-ot hívja, nem a CLI-parancsot (az a `--diff -` miatt a
  folyamat stdin-jét zárolná, amit MCP-n a protokoll olvasója tart: a hívás a következő kliens-üzenetig állna). Nem
  git-mappában azonnal egysoros hibát ad.
- A nyelv (angol / magyar) a szokásos beállítást követi: `CALLGRAPH_LANG` › `callgraph set-lang` › angol.

## Használati útmutató a kliensnek (`instructions`, `guide`)

A CLI-s agent a `SKILL.md`-ből tanulja meg a használatot; MCP-n ez nincs meg, ezért a szerver az `initialize`
válaszának `instructions` mezőjében tömör útmutatót küld (3 bekezdés, ~1,15 kB + a projekt-profil; a Claude Code ezt
az agent rendszer-promptjába teszi, és ~2 kB-nál levágja): az első lépés szó szerint a skillből (`locate` → `outline` →
`method_body` → `find_callers` a név szerinti mintával, `(^|::|\.|->)név$`; Grep csak pontos szövegre, Read csak ismert
sávra), egy `Also:` sor a ritkább eszközökkel és módokkal (`search`, `trace` + `effects` / `to` / `budget`, `field`,
`framework_view`, `outline` + `format`, `impact`, `project_profile`, `guide`), és a kimenet olvasása (`root:` sor,
`L12-30`, `?` / `?::név`, `via X`, a 400 soros korlát és a `full: true` ára).

- **Egy forrás:** a szöveg a skill-utasítás forrásából készül (`skill/SKILL.md` és `skill/ref/mcp.md`, fordításkor
  beágyazva, `src/mcp/guide.rs`). A skill csak angolul létezik, az útmutató is angol. Az oda tartozó szakaszokat
  `<!-- mcp:<név> -->` … `<!-- /mcp -->` jelöli (`start`, `tools`, `output`; az útmutatóban ebben a sorrendben): a
  `tools` (egy `Also:` sor a ritkább eszközökkel és módokkal) a `skill/ref/mcp.md`-ben, a másik kettő az alap
  SKILL.md-ben van; a CLI-kapcsolók az MCP-nevekre cserélve (`--grep` → `find_callers`, `--body` → `method_body`,
  `--full` → `full: true`, …). Teszt őrzi, hogy minden szakasz pontosan egyszer szerepel, a szöveg a méretkereten
  belül van (~1,15 kB a profil nélkül), és nem marad benne CLI-kapcsoló.
- **Nyelv:** az útmutató mindig angol; a `CALLGRAPH_LANG` / `set-lang` csak a profil-összegzés szövegét és a CLI-kimenetet érinti.
- **Projekt-profil a végén:** ha a szerver munkakönyvtára projekt-mappa (`composer.json`, `package.json`,
  `Cargo.toml`, `Package.swift`, `.git` vagy `.callgraph`), az útmutató végére a tömör profil kerül (csak a nevekből,
  elemzés nélkül, egyszer számolva): a `profile:` és a `stack:` sor, és a legfeljebb 6 legnagyobb réteg (a `layer`
  szűrő nevei); a minták, az ismeretlen és a kihagyott mappák a `project_profile` eszközben vannak. Különben egy
  mondat a `project_profile` eszközről. Az `initialize` emiatt nem bukhat el.
- **`guide` eszköz:** `topic` nélkül az alap `SKILL.md`-törzs (~3 kB, a jelölő-sorok nélkül, a végén a témák MCP-s elérésével); `topic`-kal (`php`, `blade`, `livewire`, `filament`, `js`, `jsx`, `vue`, `css`, `rust`, `swift`, `kotlin`, `python`, `go`, `gen`, `mcp`, `formats`, `reference`) pontosan az adott `skill/ref/<téma>.md` fájl — a beágyazott forrásból, így a fájlrendszer-hozzáférés nélküli kliensnek is elérhető; ismeretlen témára hibaüzenet a témák listájával. A `formats` (~3 kB: melyik `format` / `view` mit ad, kimeneti korlát, a statikus elemzés korlátai) a `framework_view` leírásának célpontja, hogy ne a teljes `reference` (~19 kB) töltődjön be.

## Biztonság

- **Csak olvas.** Forrásfájlt nem ír; egyetlen mellékhatás a CLI-vel közös projekt-gráf a projekt
  `.callgraph/` mappájában (ha írható; a fájlfigyelő is csak ezt frissíti). A jegyzeteket (pilot, `docs/NOTES.md`) is csak olvassa: írni (`note add` / `rm`)
  csak a CLI-vel lehet, MCP-n nincs író eszköz.
- **Projekt-gráf a memóriában:** a szerver a betöltött projekt-gráfot (`docs/PROJECT-GRAPH.md`: manifest, szűkített tények, a már betöltött teljes rekordok) és a hívó-indexet
  kérésről kérésre megtartja; kérésenként csak a változott fájlok frissülnek, egy közben szerkesztett fájl a következő
  kérésben már látszik.
- **Fájlfigyelő:** a szerver a már betöltött projekt-gyökereket figyeli (`notify`: macOS FSEvents, Linux inotify,
  Windows), és a változott fájlokat röviddel (300 ms csend) a változás után a háttérben frissíti a memóriában és a
  `.callgraph/` tárolóban — így a következő kérés nem elemez. A `.callgraph/`, `.git/`, `target/`, `node_modules/`,
  `vendor/` és a bejárás által kihagyott fájlok kimaradnak. A válaszok szövege ettől nem változik. Ha a figyelés nem
  indul (pl. elfogyott az inotify-keret), egyszer szól a stderr-en, és marad a kérésenkénti ellenőrzés. Kikapcsolás:
  `CALLGRAPH_WATCH=0` a szerver környezetében. Részletek: `docs/PROJECT-GRAPH.md`.
- **Útvonal-őr:** minden út a projekt-gyökérhez (alias vagy munkakönyvtár) képest oldódik fel; a gyökérből kilépő út
  (`..`, gyökéren kívüli abszolút út, kifelé mutató symlink) hibát ad. A `::` az útban nem megengedett (a metódus
  külön paraméter).
- **Hálózat csak a frissítéshez:** a lekérdezések soha nem használnak hálózatot; naponta legfeljebb egyszer a
  legutóbbi kiadás lekérdezése (és `--auto-update` mellett a letöltése) — lásd lent: [Frissítés](#frissítés).
- **Testvér-mappa (opt-in):** az eszközök alapból a projekt-gyökéren belül maradnak (`Path is outside the project
  root`). Egy gyökéren kívüli mappa (pl. a `../android` az iOS-projekt mellett) olvasásához indításkor add meg:
  `"args": ["mcp", "--allow", "../android"]` (ismételhető), vagy a `CALLGRAPH_MCP_ALLOW` környezeti változóban
  (Unixon `:`-tal elválasztva). A relatív út a szerver munkakönyvtárához képest oldódik fel; csak a megadott
  mappák alatti, meglévő utak engedettek (a symlinkek feloldva), minden más továbbra is elutasított.
- **Hibák:** eszköz-hibaként (`isError: true`) jönnek vissza a beállított nyelvű üzenettel — a szerver nem áll le.

## Frissítés

Az MCP-kliensek (Claude Code, Claude Desktop, Cursor, VS Code) a munkamenet elején indítják a szervert — ugyanazt a
binárist, amit a skill is használ. Ajánlott beállítás: **`"args": ["mcp", "--auto-update"]`**.

- **`--auto-update` (ajánlott, önkéntes):** indításkor, még a kézfogás előtt, naponta legfeljebb egyszer megnézi a
  legutóbbi kiadást (rövid időkorlátokkal: 3 s kapcsolódás, 30 s kérésenként). Ha újabb van, letölti, a kiadás
  `SHA256SUMS`-a szerint **kötelezően** ellenőrzi (eltérő vagy hiányzó összegnél semmi nem települ), telepíti
  pontosan úgy, mint a `callgraph.sh update` (bináris + skill-fájlok; a `projects.json`, `lang`, hibanapló stb.
  marad), majd az új binárissal újraindul ugyanazokkal az argumentumokkal — a kliens már az új verzióval beszél.
  - Unix (macOS, Linux): `exec` — ugyanaz a folyamat (PID) és ugyanaz a stdin/stdout.
  - Windows: a futó `.exe` nem írható felül, ezért a telepítő `callgraph.exe.old`-ra nevezi, és az új az eredeti
    helyére kerül; a régi folyamat ezt gyerekként indítja az örökölt stdin/stdout/stderr-rel, megvárja, és a
    kilépési kódját továbbadja. A `.old` fájlt egy későbbi indítás törli.
  - Az újraindított folyamat a `CALLGRAPH_MCP_REEXEC=1` jelzőt kapja, és kihagyja a frissítési lépést (nem lehet
    hurok).
  - **Bármilyen hibánál** (nincs hálózat, rate limit, eltérő ellenőrzőösszeg, írási jog) egy sor megy a stderr-re
    (`callgraph: auto-update skipped, continuing with …`; a kliensek naplózzák), és a szerver a jelenlegi verzióval
    indul. Aznap nem próbálkozik újra.
- **Kapcsoló nélkül:** a szerver a háttérben (külön szálon, a kéréseket soha nem várakoztatva) naponta legfeljebb
  egyszer megnézi a legutóbbi kiadást; ha újabb van, a munkamenet első (sikeres) eszköz-eredménye végére egy sor kerül:
  `ℹ callgraph X is available (installed: Y) — update: bash <skill>/callgraph.sh update, or add --auto-update to the
  MCP config`. Ugyanarról a verzióról 24 óránként legfeljebb egyszer szól (közösen a `callgraph.sh` értesítésével).

**Mit ír:** csak a callgraph saját telepítési mappájába (a skill-mappa, pl. `~/.claude/skills/callgraph/`): az
`update-check.json` állapotfájlt (utolsó ellenőrzés, legutóbbi verzió, utolsó értesítés / frissítési kísérlet), és
frissítéskor a csomag fájljait. Projektfájlokat soha. **A stdout a protokollé:** ide a frissítés semmit nem ír.

**Kikapcsolás:** `CALLGRAPH_UPDATE_CHECK=0` a szerver környezetében (a kliens-konfig `env` mezőjében) — ekkor
semmilyen hálózati kérés nincs, `--auto-update` mellett sem. CI-ben (`CI` be van állítva) és skill-telepítésen
kívüli binárisnál (pl. `target/release/callgraph`) automatikusan ki van kapcsolva.

## Kliens-beállítás

A bináris a skill-csomagban: `~/.claude/skills/callgraph/bin/<os>-<arch>/callgraph` (pl. `bin/darwin-arm64/callgraph`,
`bin/linux-x86_64/callgraph`, Windows: `bin\windows-x86_64\callgraph.exe`). A JSON-konfigurációkban **abszolút
utat** adj meg (a `~` ott nem bővül). A projekteket érdemes aliasként regisztrálni, mert nem minden kliens a
projektmappában indítja a szervert.

### Claude Code

**A telepítővel:** a `bash install.sh` a hook-kérdés után — ha a `claude` parancs a PATH-on van — rákérdez, hogy
regisztrálja-e az MCP-szervert (alapból nem; nem interaktívan csak a `--mcp` kapcsolóval, a `--no-mcp` kérdés nélkül
kihagyja). Ilyenkor ezt futtatja: `claude mcp add -s user callgraph -- "<a platform binárisának abszolút útja>" mcp`
(Windows Git Bashben az út `cygpath -w`-vel Windows-alakú). Idempotens: ha a `claude mcp get callgraph` már ezt az
utat mutatja, nem nyúl hozzá; más úttal regisztráltat előbb eltávolít (`claude mcp remove -s user callgraph`), aztán
újra felvesz. Ha a lépés nem sikerül, csak figyelmeztet és kiírja a kézi parancsot — a telepítés nem áll le.
Eltávolítás: `claude mcp remove -s user callgraph`. Utána indítsd újra a Claude Code-ot.

**Kézzel**, macOS / Linux (az `uname` alapján a géphez illő binárist választja; `-s user`: minden projektben elérhető):

```bash
claude mcp add -s user callgraph -- \
  ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph mcp --auto-update
```

Windows (PowerShell):

```powershell
claude mcp add -s user callgraph -- "$env:USERPROFILE\.claude\skills\callgraph\bin\windows-x86_64\callgraph.exe" mcp --auto-update
```

(A `--auto-update` elhagyható: akkor a szerver csak szól, ha újabb verzió van — lásd [Frissítés](#frissítés).)

A JSON-beállításokhoz kellő abszolút utat ez írja ki (macOS / Linux):

```bash
echo ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph
```

(Claude Code-ban a skill is elérhető; a kettő megfér egymás mellett.)

### Claude Desktop (`claude_desktop_config.json`)

```json
{
  "mcpServers": {
    "callgraph": {
      "command": "/Users/me/.claude/skills/callgraph/bin/darwin-arm64/callgraph",
      "args": ["mcp", "--auto-update"]
    }
  }
}
```

A Claude Desktop nem a projektmappában indít: add meg a `project` aliast (lásd a `projects` eszközt).

### Cursor (`.cursor/mcp.json`)

```json
{
  "mcpServers": {
    "callgraph": {
      "command": "/Users/me/.claude/skills/callgraph/bin/darwin-arm64/callgraph",
      "args": ["mcp", "--auto-update"]
    }
  }
}
```

### VS Code (`.vscode/mcp.json`)

```json
{
  "servers": {
    "callgraph": {
      "type": "stdio",
      "command": "/Users/me/.claude/skills/callgraph/bin/darwin-arm64/callgraph",
      "args": ["mcp", "--auto-update"],
      "cwd": "${workspaceFolder}"
    }
  }
}
```

## `generate` (opt-in, ír)

Az egyetlen író eszköz: egy rövid, Emmet-szerű kifejezésből PHP-kódot generál, és maga írja a fájlt (a kód
visszaadása a kimeneti token-nyereséget elvinné). **Alapból nincs a listán**: `callgraph mcp --generate` vagy
`CALLGRAPH_GENERATE=1`. Paraméterek: `expr`, `dry`, `write` (új fájl), `into` (`fájl` / `fájl::Osztály`) + `after`,
`replace` (`fájl::metódus` / `fájl:L42-L87`) + `expect`, `project`. Létező fájlt nem ír felül; módosítás előtt
mentés készül a `.callgraph/backups/` alá, az új szöveget írás előtt a PHP-parser ellenőrzi. A válasz egy sor.
A nyelvtan: `callgraph --help` (a „Code generator” rész) és a `src/generate/mod.rs` doksija.

## Kipróbálás kézzel

Egy sor = egy JSON-RPC üzenet a stdin-en:

```bash
{ printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"outline","arguments":{"path":"golden/samples/swift/Todo.swift"}}}'
  sleep 2; } | callgraph mcp      # a sleep: a stdin ne záruljon le a válaszok előtt
```

Grafikus felülettel: `npx @modelcontextprotocol/inspector <út-a-binárishoz> mcp`.
