> Kész Claude Code agentek, slash commandok, skillek és CLAUDE.md-szabályok, amelyekkel az AI agent használja a callgraphot: kódkeresés, biztonságos módosítás, változás átnézése.

Source: https://callgraph.eu/hu/recipes/

# Receptek: agentek, parancsok és skillek a callgraphhoz

Kész fájlok Claude Code-hoz, amelyek leírják az AI agentnek, hogyan használja a callgraphot: kódkeresés, módosítás, változás átnézése. Másold ki a fájlt az oldalról, vagy töltsd le egy `curl` sorral. Minden fájl MIT licenc alatt van.

## Ki micsoda

Az agent egy külön utasításokkal és saját eszköz-listával dolgozó segéd (egy fájl a `.claude/agents/` mappában). A slash command egy elmentett prompt, amit `/név`-vel indítasz (fájl a `.claude/commands/` mappában), a skill pedig egy útmutató, amit az agent magától is betölthet, ha a feladat illik hozzá, vagy ha megnevezed (`.claude/skills/<név>/SKILL.md`). A hook egy script, amely egy eszköz-hívás előtt vagy után fut, és vissza is utasíthatja azt.

Minden recept feltételezi, hogy a callgraph [telepítve van](https://callgraph.eu/hu/#install). Ha az MCP-szerver be van állítva, az MCP-eszközöket használják, különben a `callgraph.sh` parancssort.

## Kód keresése

- [cg-explorer (agent)](https://callgraph.eu/hu/recipes/agents/#cg-explorer): Csak olvas: locate, outline, egy metódus, hívók.
- [/where <feladat>](https://callgraph.eu/hu/recipes/commands/#where): Mely fájlokat és metódusokat érinti ez a feladat?
- [/trace <route>](https://callgraph.eu/hu/recipes/commands/#trace): Egy route, action vagy oldal elejétől a végéig, mellékhatásokkal.
- [Szabályok a CLAUDE.md-be](https://callgraph.eu/hu/recipes/skills/#rules): A szöveg, amitől az agent a Grep előtt a callgraphhoz nyúl.

## Kód módosítása

- [cg-editor (agent)](https://callgraph.eu/hu/recipes/agents/#cg-editor): Megkeresi a metódust, modify-jal szerkeszt cím alapján, ellenőrzi a hívókat.
- [cg-modify (skill)](https://callgraph.eu/hu/recipes/skills/#cg-modify): Szerkesztés sorszám vagy metódusnév alapján, egy hívásban.
- [/rename <régi> <új>](https://callgraph.eu/hu/recipes/commands/#rename): Route, osztály, metódus vagy egész fogalom az egész projektben, előbb --dry.
- [/dead-code](https://callgraph.eu/hu/recipes/commands/#dead-code): Nem használt metódusok és dead branch-ek, törlés előtt ellenőrizve.

## Változás átnézése

- [cg-reviewer (agent)](https://callgraph.eu/hu/recipes/agents/#cg-reviewer): A git diff hívókként, route-okként, oldalakként és futtatandó tesztekként.
- [/impact](https://callgraph.eu/hu/recipes/commands/#impact): Mit érint a változtatásom? Egy parancs a diffre.
- [cg-test-finder (agent)](https://callgraph.eu/hu/recipes/agents/#cg-test-finder): Mely tesztek fedik, és mihez nincs teszt.

## Laravel / Vue

- [/add-endpoint <Model>](https://callgraph.eu/hu/recipes/commands/#add-endpoint): REST API és típusos kliense egy lépésben (laravel:X[api], 1.8.0-tól).
- [laravel-feature (skill)](https://callgraph.eu/hu/recipes/skills/#laravel-feature): Egy teljes funkció: request, controller, route, Inertia-oldalak.
- [vue-composable-client (skill)](https://callgraph.eu/hu/recipes/skills/#vue-composable-client): Composable és a route-okhoz illő REST-kliens.

## Itt kezdd

- [Fájlok telepítése](https://callgraph.eu/hu/recipes/install/): Projekt vagy globális, egy curl sor fájlonként, MCP és Cursor, ellenőrzés.
- [Egy szöveg is elég az induláshoz](https://callgraph.eu/hu/recipes/skills/#rules): Előbb a szabály-szöveget tedd a CLAUDE.md-be, az agenteket utána.

## Kapcsolódó

- [MCP-szerver](https://callgraph.eu/hu/mcp/): A callgraph MCP-szerverként Claude Code-hoz, Cursorhoz és VS Code-hoz.
- [modify](https://callgraph.eu/hu/modify/): Sorok szerkesztése cím alapján: ez áll a cg-editor és a cg-modify mögött.
- [Generátor és rename](https://callgraph.eu/hu/gen/): gen, rename és undo, a Laravel és Vue receptek használják.
- [locate](https://callgraph.eu/hu/locate/): Minden keresős recept első hívása.
