<h1 align="center">callgraph</h1>

<p align="center">
  <b>Token-hatékony kód-térkép AI kódoló agenteknek.</b><br>
  Szerkezet, kategorizált hívás-gráf, metódus-törzs, „ki hívja?” és hatáselemzés —
  a teljes fájlok beolvasása nélkül.<br>
  🌐 <a href="https://callgraph.eu/hu/">callgraph.eu</a><br>
  Útmutatók: <a href="https://callgraph.eu/hu/mcp/">MCP-beállítás</a> · <a href="https://callgraph.eu/hu/php/">PHP</a> · <a href="https://callgraph.eu/hu/rust/">Rust</a> ·
  <a href="https://callgraph.eu/hu/typescript/">TypeScript / Vue</a> · <a href="https://callgraph.eu/hu/swift/">Swift</a> · <a href="https://callgraph.eu/hu/locate/">locate</a> ·
  <a href="https://callgraph.eu/hu/profile/">Projekt-profil</a> · <a href="https://callgraph.eu/hu/changelog/">Változásnapló</a>
</p>

**Ki hívja a `User::isDemoUser`-t?** Egy hívás, fájlolvasás nélkül (valódi kimenet a [pingcrm](https://github.com/inertiajs/pingcrm) Laravel-demóalkalmazáson):

```text
$ callgraph callers app/Models/User.php::isDemoUser
app/Models/User.php  User::isDemoUser()  L71-74
== level 1 — direct callers
  app/Http/Controllers/UsersController.php  UsersController::update()  L80-106
    L82 │ if (App::environment('demo') && $user->isDemoUser()) {
  app/Http/Controllers/UsersController.php  UsersController::destroy()  L108-117
    L110 │ if (App::environment('demo') && $user->isDemoUser()) {
```

Ugyanezt adja az MCP `find_callers` eszköze is, így az agentnek nem kell megnyitnia a fájlokat.

<p align="center">
  <a href="https://github.com/GeRiY/callgraph/actions/workflows/build-linux.yml"><img alt="build linux" src="https://github.com/GeRiY/callgraph/actions/workflows/build-linux.yml/badge.svg?branch=develop"></a>
  <a href="https://github.com/GeRiY/callgraph/actions/workflows/build-macos.yml"><img alt="build macos" src="https://github.com/GeRiY/callgraph/actions/workflows/build-macos.yml/badge.svg?branch=develop"></a>
  <a href="https://github.com/GeRiY/callgraph/actions/workflows/build-windows.yml"><img alt="build windows" src="https://github.com/GeRiY/callgraph/actions/workflows/build-windows.yml/badge.svg?branch=develop"></a>
  <a href="https://github.com/GeRiY/callgraph/releases/latest"><img alt="release" src="https://img.shields.io/github/v/release/GeRiY/callgraph"></a>
  <a href="LICENSE"><img alt="licenc: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <img alt="platformok" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey">
</p>

<p align="center">
  <a href="#gyors-kezdés">Gyors kezdés</a> ·
  <a href="#telepítés">Telepítés</a> ·
  <a href="#használat">Használat</a> ·
  <a href="#hogyan-működik">Hogyan működik</a> ·
  <a href="#fejlesztés">Fejlesztés</a> ·
  <a href="README.md">English</a>
</p>

---

Ha egy agentnek egyetlen metódust kell megértenie, többnyire beolvassa a teljes fájlt, aztán grepel, aztán még
néhány fájlt elolvas. A **callgraph** ezekre a kérdésekre az AST-ből válaszol, pár tucat sorban: mi van a fájlban,
melyik metódus melyik sorokon él, mit hív (kategóriánként), ki hívja, és mi romlik el, ha megváltozik.

Egyetlen natív Rust-bináris és egy vékony [Claude Code](https://claude.com/claude-code) skill; bármelyik terminálból
vagy szkriptből is ugyanígy használható.

```console
$ callgraph.sh --project shop app/Models/Order.php
FILE  /srv/shop/app/Models/Order.php  NS:App\Models
class Order extends Illuminate\Database\Eloquent\Model  L7-23
  constants (1):
    STATUS_OPEN = 'open'
  properties (1):
    mixed $fillable
  saveTranslations()  L13-20
    external_call create, info
    global_helper logger
    internal_helper translations
  translations()  L22-22
    orm_relation hasMany
```

```console
$ callgraph.sh --project shop app --grep saveTranslations --depth 2
== 1. szint — közvetlenül hívja: /saveTranslations/
  /srv/shop/app/Models/Order.php  Caller::run()  L25-25
== 2. szint — az előző szintet hívja
  (nincs további hívó)
```

## Fő jellemzők

- **Az AST-t olvassa, nem a szöveget.** Osztályok / komponensek, metódusok pontos sortartománnyal, property-k,
  konstansok, importok, docblockok, string-literálok és `if` / `match` / `switch` ágak.
- **Kategorizált hívás-gráf.** Minden hívás besorolást kap: `native_php`, `orm_relation`, `model_use`, `global_helper`,
  `internal_helper`, `external_call`, `framework_use`, Vue `composable_use` és még több — az agent a szándékot látja,
  nem csak neveket. A futásidőben eldőlő célú hívásokat (`$this->$method()`, `obj[key]()`, `getattr(obj, név)()`)
  `dynamic_call` jelöli, nem tűnnek el csendben.
- **„Ki hívja?” és hatáselemzés.** A `--grep <minta> --depth N` a hívók hívóit járja be az egész projektben, cache-elt,
  inkrementális projektindexszel.
- **Célzott olvasás.** A `fájl::metódus --body` csak azt a metódust írja ki, sorszámozva; a `--lines 30-60` bármely sávot.
- **Framework-nézetek.** Laravel / Yii ismeret: `routes`, `middleware`, `validation`, `jobs`, `events`, `providers`,
  `magic`, `di`, `views`.
- **Sokféle kimenet.** `outline`, `api`, `flow`, `summary`, `hotspots`, `coverage`, `stats`, `mermaid`, `dot`,
  `json`, `jsonl`.
- **Gyors és függőségmentes.** Egy statikus bináris (nem kell PHP, Node vagy jq), párhuzamos elemzés, mtime-alapú JSONL cache.
- **Angol vagy magyar kimenet**, egy paranccsal váltható.

### Támogatott nyelvek

Nyelvenkénti útmutatók példákkal: [PHP](https://callgraph.eu/hu/php/) · [Rust](https://callgraph.eu/hu/rust/) · [TypeScript / JavaScript / Vue](https://callgraph.eu/hu/typescript/) · [Swift / SwiftUI](https://callgraph.eu/hu/swift/).

| Nyelv | Kiterjesztések | Mit kapsz |
|---|---|---|
| PHP | `.php` | osztályok, traitek, enumok, metódusok, property-k, konstansok, hívások típuskövetéssel, framework-felismerés (Laravel, Yii) |
| Rust | `.rs` | modulok, structok, enumok, traitek, `impl`-blokkok, függvények láthatósággal / `async`-kal, mezők, konstansok, `use`-fák, útvonal- / metódus- / makróhívások, `if` / `match` ágak, framework-felismerés a `Cargo.toml`-ból (axum, actix-web, tokio, serde, …) |
| JavaScript / TypeScript | `.js` `.mjs` `.cjs` `.jsx` `.ts` `.tsx` | modulok, függvények, osztályok, importok alias-feloldással (`jsconfig` / `tsconfig`); React: függvény-komponensek props-szal (destrukturálás, TS típus, `propTypes`), hookok, context, react-router táblák |
| Vue | `.vue` | props, emits, `setup`, template-komponensek és eseménykezelők, `computed`, `watch`, életciklus-hookok, Options API |
| Swift / SwiftUI | `.swift` | osztályok, structok, enumok, protokollok, actorok, extensionök; a `View` típusok komponensként; `func` / `init` / computed property-k (`body`); property wrapperek (`@State`, `@Binding`, `@Published`, …); a SwiftUI view-k és modifierek saját hívás-kategóriával |
| Python | `.py` `.pyi` | osztályok (ősök, dekorátorok), függvények / metódusok (`async`, `@staticmethod`, `@classmethod`, `@property`) szignatúrával, konstansok, `__all__`, docstringek, importok, hívások (`native_python`, `internal_helper`, `static_call`, …), Django / Flask / FastAPI felismerés |
| Go | `.go` | csomagok, structok (mezők property-ként, beágyazott típusok), interfészek, típus-aliasok, függvények és receiveres metódusok szignatúrával (több visszatérési érték, generikusok), `const` / `var`, importok (alias, blank, dot), hívások (`native_go`, `internal_helper`, …), `go` / `defer`, nagybetűs név = public; a `vendor` / `testdata` kimarad, a `_test.go` tesztnek számít |
| CSS / SCSS | `.css` `.scss` | szabály-blokkok és at-szabályok (`@media`, `@layer`, Tailwind v4 `@theme` / `@utility` / `@source` …), mixinek, függvények, változók, `@use` / `@import` |
| JSON / Markdown | `.json` `.md` | kulcs-útvonalak a rövid értékükkel (`package.json::scripts --body` egy kulcsot ír ki); címsor-szakaszok szintenként, és linkek |
| HTML | `.html` `.htm` | `<title>` és `<h1>`–`<h6>` címsor-szakaszok szintenként; a látható szöveg és a `title` / `alt` / `placeholder` / `aria-label` / `value` attribútum a `--strings`-hez (a `<script>` / `<style>` tartalma kimarad); linkek; a `<script src>` / `<link rel="stylesheet" href>` `import` sor és import-él (relatív, vagy `/`-gyökerű a csomag-gyökértől; a külső URL nem él) |

### Mely fájlokat dolgozza fel

Csak a fenti kiterjesztésű fájlokat, kis- és nagybetűvel is (a `B.PHP` is PHP); minden mást figyelmen kívül hagy.
Támogatott kiterjesztéssel is kimarad: a generált fájl (`package-lock.json`, `*.min.js`, `*.min.css`) és a bináris
tartalmú fájl. A minifikált vagy bundlolt JavaScriptet / CSS-t a tartalma alapján is felismeri (nagyon hosszú sorok,
pl. egy Vite-os `app-CBW7lKWe.js`), és kihagyja. Minden fájlt egyszer olvas, akkor is, ha egy symlink is mutat rá. A
`vendor/` és a `node_modules/` mappa kimarad, és minden, amit a `.gitignore` fájljaid kizárnak, a git szabályaival:
`/public/build`, `public/build/`, `build/`, `**/assets`, `*.log`, `!keep.js`, és minden almappa `.gitignore`-ja a
saját mappájához képest.

Ha egy projektben még mást is kizárnál, tegyél egy `.callgraphignore` fájlt a gyökerébe (vagy bármelyik almappába).
Commitold, és az egész csapatnál ugyanaz lesz az eredmény. Az a sor, amelyik csak egy kiterjesztés (`md`, `.md` vagy
`*.md`), azt a kiterjesztést hagyja ki (a legközelebbi `.callgraphignore` érvényes, mint eddig); minden más sor
`.gitignore`-szerű útminta, a fájl mappájához képest:

```
# callgraph: ezeket a kiterjesztéseket hagyja ki ebben a projektben
md
json
*.vue
# és ezeket az utakat (a .gitignore szintaxisával)
public/build/
/storage/
legacy/**/*.php
```

A `protect <minta>` sor (pl. `protect migrations/`) a kizárás ellentéte: a találó fájlok bent maradnak a térképben,
teljesen lekérdezhetők, de a kimenetben 🔒 jelöli őket (outline, `--body`, `--lines`, `locate`): védettek, olvasd,
de ne szerkeszd őket. Ugyanazok a mintaszabályok; a puszta `protect` sor továbbra is kiterjesztés-szabály.

Ha a `.gitignore` által kizárt fájlokat is fel akarod térképezni, add hozzá bármelyik parancshoz a `--no-gitignore`
kapcsolót (az MCP-szervernél és a hooknál: `CALLGRAPH_GITIGNORE=0`); a `.callgraphignore` és a beépített kihagyott
mappák ekkor is érvényesek. Figyelem: a `.callgraphignore`-ban egy puszta szó (pl. `build`) kiterjesztés-szabály;
mappához írd így: `build/` vagy `/build`.

### Mikor *ne* használd

- Egy ismert sorsáv pontos szövege kell: `--lines` vagy célzott olvasás.
- Nem kód fájlok (sima szöveg, adat-dump): az outline itt keveset ad.
- Makró- vagy reflexió-nehéz kód: a statikusan nem feloldható, dinamikus hívásokat az outline `dynamic_call`-lal
  jelöli (PHP, JS / TS / Vue, Python); a `--grep` / `--depth` nem tekinti hívónak őket, a `--guess`-szel név szerinti
  egyezésként (`?`) csak ott látszanak, ahol a név ismert.
- Szintaktikai hibás fájl (szerkesztés közben, merge-konfliktus): `⚠ szintaktikai hiba itt: L<n>` és egy záró `⚠` sor
  jelzi; a hibás rész előtti és utáni kód a térképen van (JS / TS / Vue, Rust: a következő felső szintű függvénytől,
  osztálytól, elemtől), csak a hibás rész hiányzik — az ilyen fájlt olvasd közvetlenül. A kilépési kód 0 marad; CI-hez
  add hozzá a `--strict` kapcsolót (vagy `CALLGRAPH_STRICT=1`): a `show`, a `locate` és a `profile` ilyenkor 3-as
  kóddal lép ki, ha egy beolvasott fájl szintaktikai hibás, a kimenet ugyanaz.

A `--signatures` (vagy `CALLGRAPH_SIGNATURES=1`) az outline metódussorában a szignatúrát (paraméterek, visszatérési típus) is kiírja.

## Gyors kezdés

```bash
# 1. telepítés (macOS / Linux; Windows: lent)
p="$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)" && t="$(mktemp -d)" \
  && curl -fsSL -o "$t/cg.zip" "https://update.callgraph.eu/v1/download/latest/callgraph-$p.zip?k=install" \
  && mkdir -p ~/.claude/skills && unzip -qo "$t/cg.zip" -d ~/.claude/skills \
  && bash ~/.claude/skills/callgraph/install.sh && rm -rf "$t"

# 2. projekt regisztrálása (egyszer)
bash ~/.claude/skills/callgraph/projects.sh add shop /abszolút/út/a/shophoz

# 3. kérdezz
CG=~/.claude/skills/callgraph/callgraph.sh
bash $CG --project shop app/Models/Order.php                      # outline
bash $CG --project shop app/Models/Order.php::save --body         # egy metódus forrása
bash $CG --project shop app --grep 'Order::cancel' --depth 3      # hatáselemzés
bash $CG set-lang hu                                              # magyar kimenet
```

Utána indítsd újra a Claude Code-ot, hogy betöltse a skillt (`SKILL.md`).

## Telepítés

A kész csomagok (skill-fájlok + a platform binárisa + telepítési útmutató) minden
[GitHub Release](https://github.com/GeRiY/callgraph/releases/latest)-hez csatolva vannak:

| Platform | Csomag |
|---|---|
| macOS, Apple Silicon (M1–M4) | [callgraph-darwin-arm64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-darwin-arm64.zip) |
| macOS, Intel | [callgraph-darwin-x86_64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-darwin-x86_64.zip) |
| Linux x86_64 (statikus musl) | [callgraph-linux-x86_64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-linux-x86_64.zip) |
| Linux ARM64 (statikus musl) | [callgraph-linux-aarch64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-linux-aarch64.zip) |
| Windows x86_64 (Git Bash) | [callgraph-windows-x86_64.zip](https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-windows-x86_64.zip) |

Mind az öt bináris egy archívumban: `callgraph-<verzió>.tar.gz` ugyanazon a release-oldalon.

**macOS / Linux:** a [Gyors kezdés](#gyors-kezdés) egysorosa. A `~/.claude/skills/callgraph/` mappába telepít, és
lefuttatja az `install.sh`-t. A frissítés ugyanez a parancs; a `projects.json`, az `errors.jsonl`, a `feedback.jsonl`
és a nyelvbeállítás megmarad.

**Windows / kézzel:** csomagold ki a zipet, a benne lévő `callgraph/` mappát másold a `~/.claude/skills/` alá
(Windows: `%USERPROFILE%\.claude\skills\`), és futtasd ott a `bash install.sh`-t (Git Bash). macOS-en az `install.sh`
a letöltés karantén-jelzőjét is leveszi. Lépésenkénti útmutató: [`skill/TELEPITES.md`](skill/TELEPITES.md).

**Forrásból:** lásd [Fejlesztés](#fejlesztés).

Futtatáshoz csak `bash` kell.

**Más ágensek (Cursor, Codex CLI, VS Code, Windsurf) vagy csak MCP:** egy paranccsal bekötheted őket:

```bash
callgraph setup            # a projektedben futtasd; beköti a talált klienseket
callgraph setup --dry-run  # megmutatja, mely fájlokat módosítaná és a részletet, nem ír
```

Részletek: [Más AI-eszközökkel (MCP)](#más-ai-eszközökkel-mcp).

### Frissítés

```bash
bash ~/.claude/skills/callgraph/callgraph.sh update --check   # van-e újabb kiadás? (nem változtat semmit)
bash ~/.claude/skills/callgraph/callgraph.sh update           # letöltés és telepítés
```

A frissítés a legújabb GitHub Release-ből letölti a platformod zipjét, és felülírja a skill-fájlokat és a `bin/`-t;
a `projects.json`, az `errors.jsonl`, a `feedback.jsonl` és a nyelvbeállítás megmarad. `--force`: a jelenlegi verzió
újratelepítése; `callgraph --version`: a telepített verzió.
Minden kiadásban van egy `SHA256SUMS` fájl; a frissítés ehhez veti össze a letöltött zipet, eltérésnél semmit nem
telepít. Az ilyen fájl nélküli kiadást (v0.1.0) csak `--insecure-skip-checksum`-mal telepíti. `--from <zip>` esetén a
`--sha256 <hex>` vagy a zip melletti `SHA256SUMS` szerint ellenőriz (ha egyik sincs: egysoros figyelmeztetés).
A `callgraph.sh` naponta legfeljebb egyszer a háttérben (a lekérdezéseket nem lassítva) megnézi, van-e új kiadás, és ha
igen, a kimenete egy `ℹ callgraph X elérhető` sorral végződik; kikapcsolás: `CALLGRAPH_UPDATE_CHECK=0` (a `CI`
beállítása mellett sem fut).

**Dev-buildek (develop ág):** az `update --dev` a `develop` ág legújabb buildjét telepíti (a folyamatosan frissülő
`dev` előzetes kiadás, verziója `X.Y.Z-dev.<commit>`, a kiadásokhoz hasonlóan a `SHA256SUMS` szerint ellenőrizve); az
`update --check --dev` csak megmondja, van-e újabb. A dev-buildek a még ki nem adott változások kipróbálására valók,
lehetnek instabilak. A sima `update` visszavisz a legutóbbi stabil kiadásra; a háttér-ellenőrzés és az MCP
`--auto-update` a stabil kiadásoknál marad (dev-buildnél csak egy újabb stabil verzióról szól).

## Használat

Minden parancs a `callgraph.sh`-n át megy (vagy közvetlenül a binárissal: `callgraph show …`). A `--project <alias>`
mellett az utak a regisztrált projekt gyökeréhez képest értendők; a `--project <mappa>` (létező mappa, abszolút vagy
relatív) regisztráció nélkül is működik; nélküle az aktuális mappa a gyökér.

| Feladat | Parancs |
|---|---|
| Honnan induljak ezzel a feladattal? | `callgraph.sh locate <kifejezés>... [--all]` |
| Egy route / oldal / Livewire-komponens teljes lánca (route, middleware, akció, szabályok, modellek, oldal + props; ≤ 30 sor) | `callgraph.sh trace <route::név\|Ctrl::metódus\|/uri\|Pages/X.vue\|livewire:x\|filament:posts>` |
| Mit érint a jelenlegi változtatásom? (a git diff módosult szimbólumai, hívóik, route-ok, oldalak, futtatandó tesztek) | `callgraph.sh impact [--staged\|--diff main...HEAD] [--depth 2] [--compact]` |
| Fájl / mappa outline-ja | `callgraph.sh <fájl\|mappa>` |
| Csak egy metódus | `callgraph.sh <fájl>::<metódus>` (több szelektor is mehet) |
| Metódus forrása sorszámozva | `callgraph.sh <fájl>::<metódus> --body` |
| Tetszőleges sorsáv | `callgraph.sh <fájl> --lines 30-60` |
| Hol hívják? | `callgraph.sh <mappa> --grep <minta>` |
| Hatáselemzés | `callgraph.sh <mappa> --grep <minta> --depth N [--guess]` |
| String-literál / konstans helye | `callgraph.sh <mappa> --strings <minta>` · `--const <minta>` |
| Szűrés hívás-kategóriára | `callgraph.sh <mappa> --category model_use,orm_relation` |

### Mit érint a változtatásom: `impact`

Szerkesztés után egyetlen hívás kilistázza a git diff módosult szimbólumait (munkafa + index a HEAD-hez képest; `--staged`;
`--diff main...HEAD`; a `--diff -` az stdin-ről olvas unified diffet) a hívóikkal, a módosult controller-metódus route-jaival /
Inertia-oldalaival / FormRequest-szabályaival és a hívó tesztekkel (`?` = csak név szerinti egyezés):

```
$ callgraph.sh impact --depth 2
root: /work/shop
impact: 2 changed symbols in 2 files · 2 callers · 1 route · tests: 1 file
app/Http/Controllers/OrganizationsController.php
  OrganizationsController::destroy()  L94-99  (changed L96)
    route DELETE /organizations/{organization} (organizations.destroy)
    callers: none in code (route entry)
    tests: tests/Feature/OrganizationsTest.php::test_can_delete_organization
app/Models/Organization.php
  Organization::contacts()  L20-23  (changed L22)
    callers: OrganizationsController::edit L71 · ContactsController::index L20?
```

`--compact`: szimbólumonként egy sor, `--format json`: strukturált objektum; MCP: az `impact` eszköz.

### Honnan induljak: `locate`

Bővebben a weboldalon: [callgraph.eu/hu/locate](https://callgraph.eu/hu/locate/).

Add át a `locate`-nek a feladat neveit és fogalmait egy hívásban (függvény-, osztály- és fájlnevek, oszlopnevek,
útvonalak); a projekt-térképből válaszol, a forrás beolvasása nélkül: rövid, rangsorolt lista arról, melyik fájllal
kezdj, mindegyik az indoklásával:

```bash
bash ~/.claude/skills/callgraph/callgraph.sh locate RefundController processRefund refund payment_status checkout.vue --project myapp
```

```
gyökér: /home/en/myapp
locate: 5 kifejezés · 14 találat 6 fájlban · innen indulj ↓
1. app/Http/Controllers/RefundController.php  ★★★
   class RefundController  L6-16  ← "RefundController", "refund" (pontos class)
   store()  L14  hívja: RefundService::processRefund  ← "processRefund" (hívás)
2. app/Services/RefundService.php  ★★
   RefundService::processRefund()  L6-9  hívók: 2 (RefundController::store, RefundJob::handle)  ← "processRefund", "refund" (pontos metódus)
…
```

Az egyezés annál többet ér, minél erősebb: pontos definíció, aztán fájlnév, aztán egy név része (`refund` ~
`RefundJob`, `refunds_table`, egyes / többes szám), aztán string-literál, végül hívás. Az a fájl, amelyik több
különböző kifejezésre illik, előrébb kerül, mint amelyik egyre sokszor, és a pontos definíciójú vagy fájlnevű
fájlok mindig megelőzik a csak stringgel illőket (fordítások, build-kimenet). Alapból 5 fájl látszik (`--all`: minden
találat); a végén a találat nélküli és a túl általános kifejezések. Az utak mindig a `gyökér:` sorhoz relatívak. A
sima szövegkeresés (pontos üzenet, konfig-érték) továbbra is a grep dolga; a `locate` arra felel: honnan induljak?

Különleges kifejezések:

- **Több szavas kifejezés**: a szóközös, idézőjeles argumentum (`"Szervező további eseményei"`) egyetlen kifejezés.
  Egészében illeszti (kis- / nagybetűtől függetlenül) a string-literálokra, pl. feliratokra és fordításokra; szavakra
  sosem bontja.
- **Útvonalnév**: a `route::events.show` elöl az útvonal definícióját adja (`->name('events.show')` a
  `routes/*.php`-ban), utána minden helyet, ahol a nevet használják: `route('events.show', …)`, `to_route(…)`,
  `redirect()->route(…)` a PHP-ban, és `route('events.show')` a JS / TS / Vue-ban (Ziggy). Ha nincs találat, kiírja,
  mit keresett.
- **CSS custom property**: a `locate --orange-500` a változót keresi (`--` elválasztó nélkül is); az ismert kapcsolók
  (`--all`, `--project`) kapcsolók maradnak.

```bash
bash ~/.claude/skills/callgraph/callgraph.sh locate route::events.show "Szervező további eseményei" --project myapp
```

### Kimeneti formátumok (`--format`)

| Formátum | Mit ad |
|---|---|
| `outline` (alap) | szerkezet + hívások kategóriánként |
| `api` | publikus szerződés + docblockok, implementáció nélkül |
| `flow` | `if` / `match` / `switch` ágak sortartománnyal (feltétel → mit hív) |
| `summary` | fájlonként egy sor |
| `hotspots` | top 20 metódus be-/kifok szerint |
| `coverage` | dokumentálatlan publikus metódusok |
| `stats` | kategória-statisztika |
| `mermaid` / `dot` | öröklési és hívási élek diagramként |
| `json` / `jsonl` | a nyers gráf |
| `props` | Vue és React: amit a szülő átad, és amit a gyerek deklarál (hiányzó kötelező prop, ismeretlen prop, ismeretlen slot) |
| `livewire` | Livewire-komponensek: osztály, sablon és használat (`<livewire:x>`, `@livewire`, route), a `wire:click` / `wire:model` nevek az osztállyal egyeztetve, események, validációs szabályok (lásd [docs/LIVEWIRE.md](docs/LIVEWIRE.md)) |
| `filament` | Filament admin panelek: resource-ok modellel, oldalakkal (URI a panel útvonala alatt), űrlapmezőkkel, tábla-oszlopokkal, szűrőkkel, akciókkal, relation managerekkel, valamint oldalak, widgetek és panel-providerek; a mező- / oszlop- / kapcsolatnevek a modellel és a migrációjával egyeztetve (lásd [docs/FILAMENT.md](docs/FILAMENT.md)) |
| `routes` `middleware` `validation` `jobs` `events` `providers` `magic` `di` `views` | framework-nézetek (mappára futtasd) |

A nagy eredmények korlátosak (400 sor fölött a mappás outline summary-ra, az egyfájlos metódus-indexre vált);
a `--full` feloldja. Teljes referencia: `callgraph.sh --help` és [`skill/SKILL.md`](skill/SKILL.md).

### Projekt-profil

Bővebben a weboldalon: [callgraph.eu/hu/profile](https://callgraph.eu/hu/profile/).

Ismeretlen projektben kezdd ezzel: `bash ~/.claude/skills/callgraph/callgraph.sh profile [--project alias]`. A mappa-
és fájlnevekből (és a `composer.json` / `package.json` / `Cargo.toml` frameworkjéből) megmondja az architektúrát
(Laravel / Yii rétegzett MVC, DDD / hexagonális, Vue / React frontend, SwiftUI MVVM, Rust web), a rétegeket a
mappáikkal és a fájlszámukkal, a tervezési mintákat (Repository, Factory, Strategy, Observer…), az egyértelmű szerep
nélküli mappákat, és hogy a rétegek hogyan hívják egymást. A kód-gráf megerősíti: `extends Controller`,
`implements *RepositoryInterface`, `defineStore`, és a rétegek közti hívások iránya. Kb. 15 sor; a `--full` mappánként
részletez. Minden fájl kap egy szerepet bizonyossággal (magas / közepes / alacsony), vagy „ismeretlen” marad — nem
találgat. MCP: a `project_profile` eszköz, és kapcsolódáskor egy tömör profil is megy.

A rétegek fájlszám szerint sorakoznak, így a fő réteg mindig felül van. A backendben és a frontendben is meglévő
szerep külön látszik, pl. `controller (php)` és `controller (js)`, ha PHP-controllerek mellett AngularJS-controllerek
is vannak, és a hívásirány sem köti össze a kettőt. A projektbe bemásolt külső kód (saját `composer.json`,
`package.json` vagy `LICENSE` fájlos almappa, `vendors/`, `third_party/`, `extensions/`, `libs/` jellegű mappa, vagy egy
bemásolt framework-mag: CodeIgniter `system/`, Yii `framework/`, Kohana `system/`) és a build-kimenet (`dist/`, `build/`,
`*.min/`, minifikált fájlok) nem számít: egy sor mondja meg, hány fájl maradt ki és honnan (a `profile --with-vendor`
mégis beszámolja őket); a lekérdezések ezeket a fájlokat is látják. Az `event`, a `listener`, a `job`, a `mail` és a
`notification` réteghez bizonyíték kell a kódban (Event / Listener ősosztály, a Laravel `Dispatchable` vagy
`ShouldQueue`, `handle(…)` metódus a `Listeners` névtérben, `extends Mailable` / `extends Notification`) — egy csak
`Event` nevű mappa nem event-réteg. Egy enum soha nem kap szerepet a nevéből (a `PaymentProvider` nem provider); az
`Enums` mappa `enum`-ként látszik. Az `irány:` sor csak a ténylegesen egymást hívó rétegeket köti össze; a mellékág
`;` után jön, pl. `irány: controller → service → model; command → service`.

Egy nagy almappa, amelyet a profil egyáltalán ne nézzen (az egész alkalmazás egy régi másolata, egy bemásolt régi
eszköz, pl. `sn_monitoring/`), egy útvonal-sorral kihagyható a `.callgraphignore`-ban (`sn_monitoring/`); ilyenkor
minden lekérdezésből is eltűnik.

A rétegek a lekérdezésekben (mind kapcsolóra, az alapkimenet nem változik):

```bash
bash ~/.claude/skills/callgraph/callgraph.sh app --layer service                     # csak a service-fájlok (név,név...)
bash ~/.claude/skills/callgraph/callgraph.sh . --layer controller:js                 # csak egy ökoszisztéma: php, js, swift, rust
bash ~/.claude/skills/callgraph/callgraph.sh app --format summary --layers           # summary rétegenként
bash ~/.claude/skills/callgraph/callgraph.sh app --grep 'Repo::find' --depth 2 --by-layer   # hívók rétegenként
```

A `--by-layer` a hívott metódushoz legközelebbi réteget teszi előre (model → repository → service → controller), és
minden csoport egy `[service]  3 hívás` jellegű fejléccel kezdődik, a rövid és a hosszú `--grep` nézetben egyaránt
(`--depth`-tel minden szinten). A réteg-kapcsolók pontosan úgy sorolják be a fájlokat, mint a `profile` (ugyanazzal a
kódbeli bizonyítékkal, a projekt-térképből); térkép nélkül (`CALLGRAPH_NO_GRAPH=1`) a bizonyítékot kívánó mappa (pl.
`Event`) a következő szerepet adja (`app/Services/Event/X.php` → `service`).

Semmitmondó (vagy nem angol) mappanevek? Egy commitolható `.callgraph-layers` fájl a projekt gyökerében
hozzárendeli őket: `service = app/Szolgaltatasok, app/Logic`, `ignore-role = app/Legacy`.

### Nyelv

A terminál-kimenet és a súgó alapból angol; magyarul is kérhető:

```bash
bash ~/.claude/skills/callgraph/callgraph.sh set-lang hu    # elmentés (vissza: set-lang en)
bash ~/.claude/skills/callgraph/callgraph.sh set-lang       # az aktuális nyelv és a forrása
CALLGRAPH_LANG=hu bash ~/.claude/skills/callgraph/callgraph.sh app/Models/Order.php   # csak egy futásra
```

### Más AI-eszközökkel (MCP)

Lépésről lépésre, kliensenként (Claude Code, Claude Desktop, Cursor, VS Code): [callgraph.eu/hu/mcp](https://callgraph.eu/hu/mcp/).

**Egy paranccsal:** `callgraph setup [--client <lista>] [--project <mappa> | --user] [--dry-run] [--uninstall] [--yes]`
megkeresi a Claude Code-ot, Cursort, Codex CLI-t, VS Code-ot és Windsurföt (`--client claude,cursor,codex,vscode,windsurf`
felülírja), és kliensenként kiírja az MCP-bejegyzést (`<ez a bináris> mcp`) és egy rövid „előbb a callgraph” szabályt:

| Kliens | MCP-bejegyzés | Szabály |
|---|---|---|
| Claude Code | `.mcp.json` (`--user`: `~/.claude.json`) | `.claude/rules/callgraph.md` |
| Cursor | `.cursor/mcp.json` (`--user`: `~/.cursor/mcp.json`) | `.cursor/rules/callgraph.mdc` (`alwaysApply: true`) |
| VS Code | `.vscode/mcp.json` (`--user`: a felhasználói profil `mcp.json`-ja) | `.github/copilot-instructions.md` blokk |
| Codex CLI | `~/.codex/config.toml` (`[mcp_servers.callgraph]`) | `AGENTS.md` blokk |
| Windsurf | `~/.codeium/windsurf/mcp_config.json` | `AGENTS.md` blokk |

A meglévő beállítást egyesíti, soha nem cseréli le; minden módosított fájlról `.bak` másolat készül; a második futás
nem változtat semmit; az `--uninstall` csak a setup bejegyzéseit veszi ki. A projekt-fájlok ennek a gépnek a binárisútját
tartalmazzák, ezért tedd `.gitignore`-ba, hacsak a csapat minden tagjánál nincs ugyanazon az úton a callgraph. Utána
indítsd újra a klienst.

A Claude Code-skill mellett (változatlan, teljes értékűen támogatott) ugyanaz a bináris
[MCP](https://modelcontextprotocol.io)-szerver is stdio-n, így bármely MCP-kliens használhatja: `callgraph mcp`.
Eszközök: `locate`, `outline`, `method_body`, `find_callers`, `search`, `framework_view`, `trace`, `impact`, `notes`, `projects`, `guide`, `project_profile`. Ugyanazt
a tömör szöveget adják, mint a CLI, ugyanazzal a kimeneti korláttal; csak olvas, az utak a projekt-gyökéren belül
maradnak, a lekérdezések nem használnak hálózatot (csak a lenti, naponta egyszeri frissítés-ellenőrzés). Kapcsolódáskor a szerver rövid használati útmutatót küld a kliensnek angolul
(melyik eszköz mire, hogyan keresd a hívókat, hogyan olvasd a kimenetet); a Claude Code ezt az agent
utasításai közé teszi. A `guide` eszköz az alap skill-útmutatót adja (a `topic` paraméterrel egy-egy nyelvi / témafájlt). A skill-útmutató csak angolul létezik. Mindkettő a `SKILL.md` forrásából készül, így
mindig egyezik vele.

A Claude Code az MCP-eszközöket késleltetve tölti be (csak a nevüket látja), ezért alapból előbb a Grep / Read-hez nyúl.
Tedd be ezt a projekt `CLAUDE.md`-jébe, hogy előbb a callgraph-ot használja (a szöveg angolul marad, a modell így követi
a legjobban):

```markdown
# Code navigation
Use the callgraph tools instead of Grep / Read: `locate` with all names from the task, then `outline` of the top
files; `method_body` only for the one or two methods you must read, never for a whole module. Grep only for exact
text; Read only for a known line range.
```

(A skill telepítője ugyanezt a szabályt magától kiírja a `.claude/rules/callgraph.md` fájlba.)

A telepítő a Claude Code-ban regisztrálni is tudja: a `bash install.sh` rákérdez (ha a `claude` parancs elérhető), a
`bash install.sh --mcp` kérdés nélkül megcsinálja, a `--no-mcp` kihagyja. Eltávolítás:
`claude mcp remove -s user callgraph`. Kézzel:

```bash
# Claude Code, macOS / Linux (a géphez illő binárist választja):
claude mcp add -s user callgraph -- \
  ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph mcp --auto-update
```

```powershell
# Claude Code, Windows (PowerShell):
claude mcp add -s user callgraph -- "$env:USERPROFILE\.claude\skills\callgraph\bin\windows-x86_64\callgraph.exe" mcp --auto-update
```

Claude Desktop, Cursor és VS Code: JSON-bejegyzés `"command": "<a bináris abszolút útja>", "args": ["mcp", "--auto-update"]` alakban.
**Ajánlott: `--auto-update`** — indításkor (naponta legfeljebb egyszer) a szerver pontosan úgy telepíti az újabb
kiadást, mint a `callgraph.sh update` (SHA-256-ellenőrzéssel, a beállításaid megmaradnak), és újraindul, így a kliens
mindig a legújabb verzióval beszél; ha bármi nem sikerül, egyszerűen a jelenlegivel indul. A kapcsoló nélkül csak egy
egysoros „újabb verzió érhető el” megjegyzést tesz a munkamenet első válasza végére. Csak a callgraph saját mappájába
ír; minden frissítés-ellenőrzés kikapcsolható: `CALLGRAPH_UPDATE_CHECK=0`.
Receptek, paraméterek, biztonság: [`docs/MCP.md`](docs/MCP.md).
Futás közben az MCP-szerver figyeli a betöltött projekteket, és a változott fájlokat magától frissíti.

### A projekt-térkép frissen tartása

Egy `git pull` vagy sok szerkesztés után a `bash ~/.claude/skills/callgraph/callgraph.sh refresh [--project alias]`
(`--background`-dal azonnal visszatér) előre frissíti a projekt-térképet, így a következő lekérdezésnek nem kell
újraelemeznie. Opcionális Claude Code-hook: a `bash install.sh --hooks` (vagy `callgraph.sh hook install`) minden
Claude által szerkesztett fájlt a háttérben frissít; egyetlen bejegyzést vesz fel a `~/.claude/settings.json`-ba, a
többit megtartja, és előtte `settings.json.bak` mentést ír. Eltávolítás:
`bash ~/.claude/skills/callgraph/callgraph.sh hook uninstall`. Részletek: [`docs/PROJECT-GRAPH.md`](docs/PROJECT-GRAPH.md).

### Ellenőrzés a session elején (opcionális hook)

A `bash install.sh` egyszer rákérdez (alapból igen; nem interaktívan: `--session-hook`), hogy felvegyen-e egy Claude
Code `SessionStart` hookot (`callgraph.sh hook install-session`). Új session elején hálózat nélkül megnézi, ki van-e
kapcsolva egy ajánlott beállítás — a fenti frissítő hook, az MCP-szerver `--auto-update`-tel, a részletes használati számok
megosztása —, vagy van-e újabb callgraph; ha igen, egy rövid sort mutat, és megkéri az agentet, hogy kérdezzen meg.
Az igened nélkül semmi nem változik; a részletes telemetriát csak te kapcsolhatod be, terminálban. Egy tétel legfeljebb 2
naponta és összesen 3-szor (a használati számok megosztását legfeljebb 10-szer, nemleges válasz után soha); a `callgraph.sh hook never hook|mcp|telemetry` egyet (a `hook reset [tétel]` visszahozza),
a `CALLGRAPH_RECOMMEND=0` mindet elhallgattatja; CI-ban soha. Eltávolítás: `callgraph.sh hook uninstall`.

### Helyi használati statisztika

A callgraph kis használati összesítőt vezet a gépeden: melyik parancs vagy MCP-eszköz hányszor futott, hibázott-e,
mennyi ideig tartott és mekkora volt a kimenete (sávokban), hányszor nem adott eredményt egy sikeres hívás, és mely
kapcsolókat használtad (egy rögzített listáról a nevük, érték soha). MCP-n a `locate`-nál azt is, hogy az agent által
utána megnyitott fájl az első találat volt-e, valamint naponta, hogy melyik parancs után melyik jött (a szünettel, hogy
ugyanarra a fájlra, mappára vagy projektre vonatkozott-e, és hogy a fájl / szimbólum benne volt-e az előző
kimenetben), a munkamenet-hossz sávjait és a célfájl nyelvét és méretsávját. A `stats --events` a helyi
hívásonkénti naplót mutatja (14 napig marad, soha nem megy el). Út, fájl- vagy szimbólumnév, keresőkifejezés,
projektnév és hibaszöveg soha nem kerül bele. Megnézni:
`bash ~/.claude/skills/callgraph/callgraph.sh stats [--days N]` (alapból az elmúlt 7 nap). Helye
`~/.claude/skills/callgraph/stats/` (MCPB-csomagnál a saját `stats/`, kézzel elhelyezett binárisnál a platform
felhasználói adatmappája), havonta egy kis fájl, kb. 90 napig; kikapcsolás: `CALLGRAPH_STATS=0`, törlés:
`stats --clear` (a telemetria beállításai maradnak). CI-ban is ki van kapcsolva. Gépenként az első rögzítéskor egy
stderr-sor szól róla. A `telemetry` parancsok maguk nem számolódnak.

A hibák két oszlopban: **felhasználói** (rossz használat, nem létező vagy nem támogatott fájl) és **belső** (a
callgraph hibája). A felhasználói hibákat 0.5.1 óta csak számolja, az `errors.jsonl`-be nem naplózza; a belső hibák
ott is szerepelnek hibaazonosítóval.

### Telemetria

Semmilyen azonosító nincs, az értékek pedig durvák (a gépeden számolt sávok). Soha nem megy el: kód, név, útvonal,
keresőkifejezés, kapcsoló-érték, projektnév, repository-URL, git-felhasználó, gépnév, e-mail-cím, környezeti változó
értéke (hash-elve sem). Adatkezelő: Makra Gergő (mgeri1993@gmail.com).

**A tájékoztatás.** Mielőtt bármilyen statisztika-csomag elmenne, egyszer látod ezt valódi terminálon (a telepítőtől,
a `setup`-tól vagy egy parancs kimenete után; MCP-szerverből, hookból, csőbe vagy CI-ban soha):

```
A callgraph naponta egyszer névtelen használati statisztikát küld: verzió, platform,
mely parancsok és kapcsolók futottak, és mennyire váltak be az eredmények (a te
gépeden számolt arányok és sávok). Kód, név, útvonal, keresőkifejezés soha.
Emellett naponta egy számlálás is megy (verzió, platform, aktivitási sávok).
Kikapcsolás: callgraph telemetry off  (vagy DO_NOT_TRACK=1)
Pontosan mi megy el: callgraph telemetry preview
Részletek: https://callgraph.eu/privacy
```

Az első csomag a következő napon mehet. Ahol senki nem látta a tájékoztatást, csak az alábbi napi számlálás megy el.

A `callgraph.sh telemetry preview` pontosan azt írja ki, ami elmenne (vagy hogy miért nem menne semmi), a
`telemetry status` a szintet, a tájékoztatás napját, az utolsó beküldött napot és a ping / csomag állapotát, a
`telemetry off` mindent leállít (a napi számlálást is), a `telemetry reset` visszaáll az alapállapotra, a
`telemetry notice` a tájékoztatást írja ki.

#### A napi statisztika-csomag

Naponta egyszer, a háttérben a `https://telemetry.callgraph.eu/v1` címre: a sémaverzió, a callgraph verziója, az OS /
architektúra és legfeljebb az utolsó 7 lezárt nap (csak a tájékoztatás napjától). Egy nap mezői:

| mező | tartalom | értékek |
| --- | --- | --- |
| `day`, `batch` | a dátum; naponta új véletlen szám, csak a szerveroldali duplikátum-szűréshez | |
| `commands.<fajta>.calls` | egy parancsfajta hívásai | `1-10`, `11-50`, `51-200`, `200p` |
| `…err`, `…empty` | a hibás hívások aránya; az eredmény nélküli sikeres hívások aránya | `0`, `lt5`, `5-20`, `20-50`, `50p` (%) |
| `…lat` | medián futási idő | `lt50ms`, `50-200ms`, `200ms-1s`, `1-5s`, `5sp` |
| `…size` | medián kimenet-méret karakterben | `lt1k`, `1-4k`, `4-16k`, `16kp` |
| `opts.<fajta>.<kapcsoló>` | a kapcsolót használó hívások (nevek rögzített listáról, legfeljebb 60) | mint a `calls` |
| `quality.used`, `.reask` | a hívások, amelyek célja benne volt az előző kimenetben; amelyek az előző parancsfajtát ismételték a kimenete felhasználása nélkül | mint az `err` |
| `quality.rank` | a következő hívás által használt találat tipikus helye | `1`, `2-3`, `4-10`, `10p`, `none` |
| `quality.session` | medián hívás-szám munkamenetenként | `1`, `2-5`, `6-20`, `20p` |
| `order.<előző>><következő>` | a 20 leggyakoribb parancs-pár | mint a `calls` |

**Részletes számok (opt-in).** A `bash ~/.claude/skills/callgraph/callgraph.sh telemetry on` terminálban y/N
megerősítést kér (agent nem tud válaszolni), és a fenti csomag helyett a `stats` lezárt napjainak számait küldi, a
parancs-sorrend számaival és a munkamenet-sávokkal (út, név, keresőkifejezés és kód nélkül). Ha korábban bekapcsoltad,
pontosan ez marad. A szerver a nyers napi rekordokat 90 napig őrzi, utána csak havi összesítőket.

Kikapcsolás: `telemetry off`, `DO_NOT_TRACK=1`, `CALLGRAPH_TELEMETRY=0`, `CALLGRAPH_STATS=0` (nincs csomag), CI-ban
soha. A `CALLGRAPH_COUNT=0` és a `CALLGRAPH_UPDATE_CHECK=0` is leállítja a csomagot, hacsak a részletes számokat be nem
kapcsoltad. Fejlesztői és check-build alapból semmit nem küld.

#### Névtelen napi számlálás

Naponta egyszer, az első valódi használatkor (kódot olvasó, elemző vagy szerkesztő parancs, illetve MCP-eszközhívás) egy kérés megy a
`https://check.callgraph.eu/v1/check` címre, csak ezzel: verzió (`v`), OS / architektúra (`p`), CLI vagy MCP-szerver
(`via`), három igen/nem jelző egy helyi dátumfájlból (első használat ezen a telepítésen `n`, az első a héten `w`, a
hónapban `m`), a telepítés fajtája (`inst`: skill, mcpb vagy manual), a telepítés kora (`age`: `0`, `1-7`, `8-30`,
`31-90`, `90+`, `old`), az elmúlt 7 és 30 napból hányon használtad (`d7`: 0-7, `d30`: `0`, `1`, `2-5`, `6-15`,
`16-30`) és az előző használati nap hívásszáma (`c`: `0`, `1-10`, `11-50`, `51-200`, `200+`; helyi statisztika nélkül kimarad).
CI-ban csak `v`, `p` és `ci=1` megy, ez nem számít aktív telepítésnek. A szerver IP-címet nem tárol, csak napi
összesítést. A frissítés-ellenőrzés és a letöltés a `https://update.callgraph.eu`-n megy (GitHubra irányít; ha nem
elérhető, egyenesen a GitHubra). Kikapcsolás: `telemetry off`, `CALLGRAPH_COUNT=0`, `DO_NOT_TRACK=1`,
`CALLGRAPH_UPDATE_CHECK=0` vagy `CALLGRAPH_TELEMETRY=0`. A `CALLGRAPH_COUNT=1` a `DO_NOT_TRACK` ellenére
visszakapcsolja a napi számlálást (csak azt).
### Javasolt következő lépés (opt-in)

`CALLGRAPH_NEXT=1` (vagy `--next`; MCP: `callgraph mcp --next`) mellett egy eredmény egy sorral végződhet, pl.
`↪ r7 lehetséges következő: [1] OrderService.php::refund --body  [2] refund hívói  [3] outline OrderService.php`.
A `bash ~/.claude/skills/callgraph/callgraph.sh next r7 1` (vagy `next r7 1,3`; MCP: a `next` eszköz) pontosan a
tárolt parancsot futtatja. A javaslatok csak olvasó navigációs lépések a kimenet neveiből; ha semmi sem egyértelmű,
nincs sor. Az agent-utasítás: csak akkor használja, ha illik a feladathoz, különben hagyja figyelmen kívül a sort.

### Visszajelzés az agentektől

Minden hibaüzenet kap egy `[error-id: …]` azonosítót. Az agent (vagy te) megjegyzést fűzhet hozzá, így a rossz
esetek könnyen összegyűjthetők és javíthatók:

```bash
bash ~/.claude/skills/callgraph/feedback.sh add <error-id> "mit vártam, mi történt"
bash ~/.claude/skills/callgraph/feedback.sh list --open
```

## Hogyan működik

```
fájlok ─► FileWalker ─► LanguageRegistry ─► Language::analyze ─► FileGraph ─► JSONL cache / projektindex ─► lekérdező formátumok
          (.gitignore,    (kiterjesztés      (mago · oxc · raffia ·   (egy közös
           vendor, …)      szerint)           pulldown-cmark · syn ·    séma)
                                              tree-sitter-swift ·
                                             tree-sitter-python ·
                                             tree-sitter-go)
```

- Minden nyelv egy modul a `src/lang/<nyelv>/` alatt, ami az AST-jét egy közös `FileGraph` sémára képezi le; a
  lekérdező réteg (`src/query/`) nem tudja, melyik nyelvből jött egy fájl.
- Parserek: [mago](https://github.com/carthage-software/mago) (PHP), [oxc](https://github.com/oxc-project/oxc)
  (JS / TS / Vue), [raffia](https://github.com/g-plane/raffia) (CSS / SCSS),
  [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (Markdown), [syn](https://github.com/dtolnay/syn) (Rust), [tree-sitter-swift](https://github.com/alex-pinkus/tree-sitter-swift) (Swift), [tree-sitter-python](https://github.com/tree-sitter/tree-sitter-python) (Python), [tree-sitter-go](https://github.com/tree-sitter/tree-sitter-go) (Go).
- Az eredmények fájlonként JSONL-be cache-elődnek (mtime-alapon); a „ki hívja?” egy inkrementális projektindexet
  (mtime + méret) használ a `.callgraph/` alatt.

Felépítés és kódolási szabályok: [`ARCHITECTURE.md`](ARCHITECTURE.md) · lekérdező réteg: [`docs/QUERY.md`](docs/QUERY.md) ·
nyelvenkénti leképezés: [`docs/LANG-JS.md`](docs/LANG-JS.md), [`docs/LANG-CSS.md`](docs/LANG-CSS.md),
[`docs/LANG-DOC.md`](docs/LANG-DOC.md), [`docs/LANG-RUST.md`](docs/LANG-RUST.md), [`docs/LANG-SWIFT.md`](docs/LANG-SWIFT.md), [`docs/LANG-PYTHON.md`](docs/LANG-PYTHON.md), [`docs/LANG-GO.md`](docs/LANG-GO.md).

## Fejlesztés

Helyben csak Docker kell; a toolchain (Rust stable, rustfmt, clippy, musl target, python3, php) a fejlesztői
image-ben van (`docker/dev.Dockerfile`):

```bash
bash tools/dev.sh check     # fmt --check + clippy -D warnings + tesztek (debug profil, mint a CI) — minden commit előtt
bash tools/dev.sh build     # release bináris: ~/.cache/callgraph-dev/target/release/callgraph
bash tools/dev.sh test      # csak a tesztek
bash tools/dev.sh skill     # dist/callgraph-<verzió>.tar.gz (a skill-csomag, Linux)
bash tools/dev.sh shell     # shell a konténerben
```

A buildkimenet minden munkapéldánynak (worktree-nek) közös (`CALLGRAPH_DEV_TARGET`, alapból
`~/.cache/callgraph-dev/target`; `CALLGRAPH_DEV_TARGET=local`: munkapéldányonkénti `target/docker/`), így egy új ág nem
fordít újra minden függőséget. A `check-release` ugyanezt a release-profillal futtatja (LTO, lassú).
Helyi toolchainnel a szokásos `cargo build --release` / `cargo test` is működik. A CI
([`.github/workflows/build-*.yml`](.github/workflows), platformonként egy workflow) minden pushnál buildel és tesztel macOS-re
(arm64, x86_64), Linuxra (arm64, x86_64, statikus musl) és Windowsra, `v*` tagnél pedig GitHub Release-t készít.

### Hibajelentés és visszajelzés

Hibát találtál, vagy ötleted van? [Nyiss egy issue-t](https://github.com/GeRiY/callgraph/issues/new/choose) — a hibajelentő űrlap kéri a `callgraph --version` kimenetét, a parancsot és a kimenetet (az `[error-id: …]` sorral).

### Közreműködés

Issue-kat és pull requesteket szívesen fogadunk. PR előtt futtasd a `bash tools/dev.sh check`-et.
Új nyelv = egy új modul + egy regisztrációs sor: lásd [`docs/UJ-NYELV.md`](docs/UJ-NYELV.md).
Refaktornál a kimenetnek bájtra azonosnak kell maradnia (`tools/identity_check.sh`).

### Biztonság

A sérülékenységeket privátban jelezd, a
[GitHub Security Advisories](https://github.com/GeRiY/callgraph/security/advisories/new) oldalon, ne nyilvános issue-ban — lásd [`SECURITY.md`](SECURITY.md).

## Katalógusokban

<div align="center">

[![M8ven Score](https://m8ven.ai/badge/mcp/geriy-callgraph-96dgjx?v=dd506132eff002dd067b90a1092601d3)](https://m8ven.ai/mcp/geriy-callgraph-96dgjx?s=readme) [![M8ven Live](https://m8ven.ai/badge/mcp/geriy-callgraph-96dgjx?variant=verified)](https://m8ven.ai/mcp/geriy-callgraph-96dgjx?s=readme)

[![callgraph MCP server](https://mcprush.com/badge/callgraph-mcp/card.svg)](https://mcprush.com/to/callgraph-mcp?ref=badge)

[![GeRiY/callgraph MCP server](https://glama.ai/mcp/servers/GeRiY/callgraph/badges/score.svg)](https://glama.ai/mcp/servers/GeRiY/callgraph)

</div>

## Szerző

Készítette és karbantartja: **Makra Gergő** — [LinkedIn](https://www.linkedin.com/in/gergomakra/).

## Licenc

[MIT](LICENSE)
