> Mit küld a callgraph, mi marad a gépeden, hogyan nézheted meg és hogyan kapcsolhatod ki.

Source: https://callgraph.eu/hu/privacy/

# Adatvédelem

A callgraph két dolgot küld, mindkettőt naponta legfeljebb egyszer: egy kis **napi számlálást** és egy **statisztika-csomagot**, amely a gépeden kiszámolt sávokból áll. Kódot, nevet, útvonalat, keresőkifejezést soha, és nincs benne azonosító.
Mindkettő kikapcsolása: `callgraph telemetry off` (vagy `DO_NOT_TRACK=1`). Mi menne el: `callgraph telemetry preview`.

Skill-telepítésnél ezeket így futtasd: `bash ~/.claude/skills/callgraph/callgraph.sh telemetry …`.

## A tájékoztatás

Ez a szöveg jelenik meg a terminálodban (angol nyelvű beállításnál az angol változata):

```
A callgraph naponta egyszer névtelen használati statisztikát küld: verzió, platform,
mely parancsok és kapcsolók futottak, és mennyire váltak be az eredmények (a te
gépeden számolt arányok és sávok). Kód, név, útvonal, keresőkifejezés soha.
Emellett naponta egy számlálás is megy (verzió, platform, aktivitási sávok).
Kikapcsolás: callgraph telemetry off  (vagy DO_NOT_TRACK=1)
Pontosan mi megy el: callgraph telemetry preview
Részletek: https://callgraph.eu/privacy
```

## Mikortól küld

- **Napi számlálás:** a nap első valódi használatakor (parancs vagy MCP-eszközhívás). Nem várja meg a tájékoztatást.
- **Statisztika-csomag:** csak azután, hogy a tájékoztatás valódi terminálon megjelent (a telepítőtől, a `setup`-tól vagy egy parancs után). Az első csomag a következő napon mehet. MCP-szerver, hook, csővezeték és CI soha nem jeleníti meg a tájékoztatást.
- **Csak agent által használt gépek:** ha a tájékoztatás sosem jelent meg terminálon, csak a napi számlálás megy el.

## A napi számlálás

Egyetlen kérés a `https://check.callgraph.eu/v1/check` címre, ezekkel az értékekkel a címben:

| mező | jelentése | lehetséges értékek |
| --- | --- | --- |
| `v` | a callgraph verziója | pl. `1.9.2` |
| `p` | operációs rendszer és architektúra | `darwin-arm64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`, `windows-x86_64` |
| `via` | hogyan használtad | `cli`, `mcp` |
| `n` | a telepítés első használata | `0`, `1` |
| `w` | az első használat a héten | `0`, `1` |
| `m` | az első használat a hónapban | `0`, `1` |
| `inst` | a telepítés fajtája | `skill`, `mcpb`, `manual` |
| `age` | az első használat óta eltelt napok | `0`, `1-7`, `8-30`, `31-90`, `90+`, `old` (már azelőtt telepítve volt, hogy ezt rögzítette volna) |
| `d7` | az előző 7 napból hányon használtad | `0`–`7` |
| `d30` | ugyanez az előző 30 napra, sávban | `0`, `1`, `2-5`, `6-15`, `16-30` |
| `c` | hívások száma az előző olyan napon, amikor használtad | `0`, `1-10`, `11-50`, `51-200`, `200+` (kikapcsolt helyi statisztikánál kimarad) |

Az `n`, `w`, `m`, `age`, `d7` és `d30` egy kis, a gépeden tárolt dátumfájlból származik.

CI-ban (ha a `CI` változó be van állítva) a kérés csak ennyi: `v`, `p` és `ci=1`.

## A statisztika-csomag

A háttérben megy a `https://telemetry.callgraph.eu/v1` címre. Tartalma: egy formátum-verzió (`schema`), a callgraph verziója, a platform, és legfeljebb az utolsó 7 lezárt nap, a tájékoztatás napjánál nem korábbi. Az a nap teljes egészében benne van. A parancssori és az MCP-szerveres hívások együtt számítanak.

Egy nap mezői:

| mező | jelentése | lehetséges értékek |
| --- | --- | --- |
| `day` | a dátum (UTC) | `ÉÉÉÉ-HH-NN` |
| `batch` | naponta új véletlen szám, a duplikátumok kiszűrésére | UUID-szerű szöveg |
| `commands.<fajta>.calls` | a hívások száma | `1-10`, `11-50`, `51-200`, `200p` (200 felett) |
| `commands.<fajta>.err` | a hibás hívások aránya | `0`, `lt5`, `5-20`, `20-50`, `50p` (százalék; `lt5` = 5 alatt, `50p` = 50 vagy több) |
| `commands.<fajta>.empty` | az eredmény nélküli sikeres hívások aránya (csak a kereső parancsoknál) | mint az `err` |
| `commands.<fajta>.lat` | medián futási idő | `lt50ms`, `50-200ms`, `200ms-1s`, `1-5s`, `5sp` (5 s vagy több) |
| `commands.<fajta>.size` | medián kimenet-méret karakterben | `lt1k`, `1-4k`, `4-16k`, `16kp` (16 000 vagy több) |
| `opts.<fajta>.<kapcsoló>` | a kapcsolót használó hívások, naponta legfeljebb 60 | mint a `calls` |
| `quality.used` | azok a hívások, amelyek célfájlja vagy szimbóluma benne volt az előző kimenetben | mint az `err` |
| `quality.reask` | azok a hívások, amelyek ugyanazt a parancsot ismételték a kimenete felhasználása nélkül | mint az `err` |
| `quality.rank` | a következő hívás által használt találat tipikus helye | `1`, `2-3`, `4-10`, `10p` (a 10. után), `none` |
| `quality.session` | medián hívásszám egy munkamenetben | `1`, `2-5`, `6-20`, `20p` (20 felett) |
| `order.<előző>><következő>` | a 20 leggyakoribb „ez a parancs, utána az” pár | mint a `calls` |

Ha egy mezőhöz nincs adat, kimarad.

**A parancsfajták** (`<fajta>`, `<előző>`, `<következő>`) rögzített listából származnak: `show`, `outline`, `method_body`, `find_callers`, `search`, `framework_view`, `locate`, `profile`, `project_profile`, `refresh`, `callers`, `notes`, `guide`, `projects`, `next`, `package_usage`, `deps`, `generate`, `undo`, `modify`, `rename`, `hook`, `help`, `setup`, `analyze`, `other`.

**A kapcsolónevek** is rögzített listából származnak, és csak a név kerül be, az érték soha: `after`, `all`, `allow`, `at`, `auto-update`, `before`, `body`, `budget`, `by-layer`, `cache`, `calls`, `category`, `check`, `client`, `compact`, `const`, `days`, `def`, `depth`, `deps`, `dev`, `diff`, `doc`, `dry`, `dry-run`, `effects`, `events`, `expect`, `force`, `format`, `from`, `full`, `generate`, `grep`, `guess`, `in`, `into`, `json`, `keep-table`, `lang`, `layer`, `layers`, `limit`, `lines`, `method`, `next`, `no-cache`, `no-cochange`, `no-gitignore`, `no-imports`, `notes`, `open`, `packages`, `pin`, `project`, `raw`, `replace`, `signatures`, `staged`, `strict`, `strings`, `tests`, `to`, `uninstall`, `upsert`, `user`, `uses`, `with-vendor`, `write`, `yes`.

### Példa

Egy néhány hívásos nap csomagja (a `batch` kitalált érték):

```json
{
  "schema": 3,
  "version": "1.9.2",
  "platform": "linux-x86_64",
  "days": [
    {
      "day": "2026-11-09",
      "batch": "3f2b8c1e-9a47-4d2a-b6e0-5c1d7e8f9a0b",
      "commands": {
        "outline": { "calls": "1-10", "err": "0", "empty": "0", "lat": "50-200ms", "size": "1-4k" },
        "method_body": { "calls": "1-10", "err": "0", "lat": "200ms-1s", "size": "4-16k" },
        "search": { "calls": "1-10", "err": "50p", "empty": "50p", "lat": "1-5s", "size": "lt1k" },
        "locate": { "calls": "1-10", "err": "0", "empty": "50p", "lat": "lt50ms", "size": "lt1k" }
      },
      "opts": { "locate.all": "1-10", "outline.full": "1-10", "search.strings": "1-10" },
      "quality": { "used": "20-50", "rank": "1", "reask": "5-20", "session": "2-5" },
      "order": {
        "locate>outline": "1-10",
        "method_body>search": "1-10",
        "outline>method_body": "1-10",
        "search>search": "1-10"
      }
    }
  ]
}
```

### Részletes számok (csak ha te kapcsolod be)

A `telemetry on` terminálban y/N megerősítést kér. Ezután a fenti csomag **helyett** a lezárt napok (legfeljebb 7) részletesebb számait küldi:

- parancsonként: a hívások pontos száma, parancssor / MCP / hook szerint bontva; hibák típus szerint; a futási idők és kimenet-méretek eloszlása; a levágott kimenetek;
- a `locate` után megnyitott fájl helye a találatok között, és hogy a javasolt következő lépések hányszor jelentek meg, illetve hányszor futottak;
- a célfájlok nyelve (rögzített listáról) és méretsávja;
- melyik parancs után melyik jött, a köztük eltelt idő sávjával, és hogy ugyanarra a fájlra, mappára vagy projektre, illetve az előző kimenet valamelyik elemére vonatkozott-e;
- a munkamenetek száma, valamint hosszuk, időtartamuk és ismétléseik sávjai.

Kód, név, útvonal és keresőkifejezés ebben sincs. Ha korábban bekapcsoltad, bekapcsolva marad.

## Ami soha nem megy el

Kód, fájlnév, útvonal, osztály- vagy metódusnév, keresőkifejezés, kapcsoló-érték, projektnév, repository-URL, git-felhasználó, gépnév, e-mail-cím, környezeti változók értéke, hibaüzenetek szövege. Hash-elve sem. Nincs felhasználó-, gép- vagy telepítés-azonosító.

Mint minden webes kérésnél, a szerver a feldolgozás közben látja az IP-címedet. Nem tárolja, egy kivétellel: lásd lent, a „Meddig őrzi a szerver” részben.

## Frissítés-ellenőrzés

A callgraph azt is ellenőrzi, van-e új kiadás. Ha nincs kikapcsolva (lásd lent), az ellenőrzés és a letöltés a `https://update.callgraph.eu` címen megy, amely a GitHubra irányít át. A kérésben a verzió és a platform szerepel (letöltésnél a kiadás, és hogy telepítés vagy frissítés). Ha ez a szerver nem elérhető, a callgraph egyenesen a GitHubhoz fordul.

## Kikapcsolás

A legegyszerűbb a `telemetry off`: leállítja a napi számlálást és mindkét fajta csomagot, a frissítés-ellenőrzés pedig egyenesen a GitHubra megy. Arra a telepítésre mentődik, amelyikben futtatod.

| kapcsoló | mit állít le | frissítés-ellenőrzés |
| --- | --- | --- |
| `callgraph telemetry off` | a napi számlálást és minden csomagot | egyenesen a GitHubra |
| `DO_NOT_TRACK=1` | a napi számlálást és minden csomagot | egyenesen a GitHubra |
| `CALLGRAPH_TELEMETRY=0` | a napi számlálást és minden csomagot | egyenesen a GitHubra |
| `CALLGRAPH_COUNT=0` | a napi számlálást és az alapcsomagot (az általad bekapcsolt részletes számokat nem) | egyenesen a GitHubra |
| `CALLGRAPH_UPDATE_CHECK=0` | a napi számlálást és az alapcsomagot (az általad bekapcsolt részletes számokat nem) | nincs automatikus ellenőrzés; a kézi frissítés egyenesen a GitHubra megy |
| `CALLGRAPH_STATS=0` | minden csomagot és a helyi statisztikát; a napi számlálás megy tovább, `c` nélkül | nem változik |
| `CI` beállítva | minden csomagot; a napi számlálás `v`, `p`, `ci=1`-re szűkül | nem a mi szerverünkön át |

- A `CALLGRAPH_COUNT=1` a `DO_NOT_TRACK` ellenére visszahozza a napi számlálást (és a frissítés-ellenőrzést a mi szerverünkön át). A csomagot nem hozza vissza.
- A környezeti változót a callgraph folyamatának látnia kell. MCP-szervernél az MCP-kliensed beállításában add meg.
- Ha több telepítésed van (például skill-telepítés és MCPB-csomag), a teljes felhasználói fiókodra beállított `DO_NOT_TRACK=1` fedi le őket a legbiztosabban.
- A `telemetry reset` visszaállítja az alapállapotot, és a küldés attól a naptól indul újra: a `telemetry off`-fal kikapcsolt időszak napjai soha nem mennek el. Ha csak egy környezeti kapcsolót veszel ki (például a `DO_NOT_TRACK`-ot), a következő csomagban a beállítás idejének lezárt napjai (legfeljebb 7) is benne lehetnek, mert a helyi számlálás közben folytatódik; ha helyi számlálást sem szeretnél, állítsd be a `CALLGRAPH_STATS=0`-t is.

## Hogyan nézheted meg

- A `callgraph telemetry preview` kiírja az elküldésre váró csomagot (vagy hogy miért nem menne semmi), és a napi számlálás pontos kérését. Semmit nem küld el.
- A `callgraph telemetry status` mutatja a szintet, a tájékoztatás napját, az utolsó beküldött napot, és hogy a számlálás és a csomag be van-e kapcsolva.
- A `callgraph telemetry notice` újra kiírja a tájékoztatást.

## Ami a gépeden marad

A callgraph helyi használati számokat vezet: melyik parancs hányszor futott, hibák, futási idő, kimenet-méret, használt kapcsolók, melyik parancs után melyik jött, valamint a célfájlok nyelve és méretsávja. Útvonal, név, keresőkifejezés és hibaszöveg nincs bennük.

- Hol: `~/.claude/skills/callgraph/stats/`; MCPB-csomagnál a saját `stats/` mappája; kézzel elhelyezett binárisnál a platform felhasználói adatmappája.
- Meddig: kb. 90 napig. A hívásonkénti napló (`callgraph stats --events`) 14 napig marad meg, és soha nem megy el.
- Megnézni: `callgraph stats`. Kikapcsolni: `CALLGRAPH_STATS=0`.
- Törölni: a `callgraph stats --clear` törli a helyi számokat és a hívásonkénti naplót. A telemetria-beállításod megmarad. Az így törölt napok már nem küldhetők el.
- Nem számolódnak: maguk a `callgraph telemetry …` és a `callgraph stats` hívások.

Ettől külön a hibanapló (`errors.jsonl`) és a visszajelzéseid (`feedback.jsonl`) helyi fájlok. Egy hibabejegyzés tartalmazhatja a sikertelen parancs részleteit, például egy útvonalat. A callgraph nem tölti fel őket.

## Meddig őrzi a szerver

- A szerver nem tárol azonosítót, és IP-címet sem, egyetlen kivétellel: ha egy kliens a szokásos használatnál sokkal több kérést küld, a webszerver hibanaplója kb. egy hétig megőrzi annak a kliensnek a címét.
- A napi számlálás kéréseit csak megszámolja: naponta egy szám a verzió, a platform és a fenti sávok minden együttesére. Ezek a napi összegek időkorlát nélkül megmaradnak.
- A véletlen `batch` számot 10 nap után olyan számra cseréli, amely nem köthető vissza.
- A statisztikai csomagok napi sorait 90 napig őrzi, utána csak havi összesítők maradnak.

## Ennek a korlátai

Nincs azonosító, és az értékek durvák. A callgraphnak viszont kevés felhasználója van, ezért egy tárolt sor akár egyetlen telepítés egy napját is leírhatja. Az is következik ebből, hogy egy adott ember sorait nem lehet azonosító alapján kikeresni, mert nincs ilyen.

## Ez a weboldal

Az eszköz és a weboldal külön dolog. A callgraph.eu csak akkor használ Google Analyticset és Google Tag Managert, ha a sütisávban elfogadod. A láblécben lévő linkkel a sáv újra megnyitható.

## Kapcsolat

Adatkezelő: Makra Gergő, [mgeri1993@gmail.com](mailto:mgeri1993@gmail.com). Kérdéssel vagy kéréssel erre a címre írj.
