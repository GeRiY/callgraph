> Az AI agent sorszám vagy metódusnév alapján módosít, szúr be vagy töröl sorokat, régi/új blokk nélkül. Behúzás, verzió- és szintaxis-ellenőrzés, undo.

Source: https://callgraph.eu/hu/modify/

# modify: kódsorok módosítása régi/új blokk nélkül

A `modify`-jal az AI agent egy fájl egy vagy több sorát cím alapján módosítja – sorszámmal, sortartománnyal vagy metódusnévvel –, nem kell a régi szöveget megismételnie, hogy megtalálja. A sorszámok arra a fájlra vonatkoznak, amelyet az agent olvasott, a behúzást a callgraph pótolja, új szintaxishibát nem ír ki, és egy paranccsal visszavonható.

## Példa

Két szerkesztés egy hívásban: szövegcsere a 9. sorban, és egy új sor a `charge` metódus törzsének elején.

```
bash ~/.claude/skills/callgraph/callgraph.sh modify app/Pay.php '@@ 9 s/EUR/USD/' '@@ charge{} < $this->guard();'
```

Kimenet

```
modified app/Pay.php@d4af · 2 edits · syntax ok
L9 Pay::charge() +1
  9|        $this->guard();
L10 s EUR→USD
  10|        $this->send($amount, 'USD');
undo: callgraph undo
```

A válasz az új sorszámokkal mutatja a módosított sorokat, így az agentnek nem kell újra beolvasnia a fájlt. A `@d4af` a fájl új verziója (lásd lent). Magyar nyelvi beállításnál a kimenet magyar.

## Egy szerkesztés felépítése

Minden szerkesztés egy `@@ <hol> <művelet>` parancssorral kezdődik. Rövid tartalom ugyanabban a sorban jöhet; hosszabb tartalom a következő sorokban, a következő `@@`-ig:

```
@@ 42 = $total = $order->total;
@@ 50-53 -
@@ refund{} =
$this->gateway->refund($order->id);
$this->log('refund', $order->id);
@@ Pay$ >
public function void(Order $order): void
{
    $this->gateway->void($order->id);
}
```

A szerkesztések jöhetnek argumentumként (argumentumonként egy) vagy a standard bemeneten. A tartalom `@@`-vel kezdődő sorát `\@@`-ként kell írni.

## Hol: címek

 - `42`, `42-45` – egy sor vagy sortartomány. - `charge`, `Pay::charge` – egy teljes metódus (a szignatúrától a záró kapcsos zárójelig). Ha a név nem egyértelmű, a válasz felsorolja az osztályokat; ha nincs ilyen, hasonló neveket javasol. - `charge{}` – a metódus törzse, a kapcsos zárójelek között (Pythonban: a behúzott blokk). - `charge:3`, `charge:3-5` – a metódus első sorától számolt sorok. - `Pay$` – az osztály vége, a záró kapcsos zárójel előtt: ide kerül egy új metódus. - `0` és `$` – a fájl eleje és vége. 

A metódus- és osztálycímek minden nyelven működnek, amelyet a callgraph olvas (PHP, JS / TS, Vue, Python, Rust, Go, Swift, Kotlin). Más szövegfájlban sorszámot használj.

## Mit: műveletek

 - `= szöveg` – a címzett sorok cseréje (üres tartalom: törlés). - `> szöveg` és `< szöveg` – beszúrás utána vagy elé. - `-` – törlés. Metódus törlésekor a docblock és egy üres sor is megy. - `s/régi/új/` – szövegrész cseréje a címzett sorokban. Szó szerinti egyezés (nem reguláris kifejezés). Ha többször szerepel, `g`-vel mindegyik cserélődik, vagy egyetlen sort kell címezni. Bármilyen határoló jó (`s|a/b|c|`), és több is jöhet egymás után: `s/a/b/ s/c/d/`. 

## Sorszámok és behúzás

Minden cím arra a fájlra vonatkozik, amelyet az agent utoljára olvasott. Egy hívás szerkesztései együtt, alulról felfelé hajtódnak végre, így beszúrás vagy törlés után sem kell újraszámolni a sorokat. Két szerkesztés, amely ugyanazokat a sorokat érinti, hibát ad – ezeket egy szerkesztésbe kell összevonni.

A tartalmat behúzás nélkül kell írni: a `modify` a célhely behúzását teszi elé (szóközzel vagy tabbal, ahogy a fájlban van), és megtartja a tartalmon belüli relatív behúzást. Blokkot nyitó sor (`{`, `(`, `[`, `:`) után a beszúrás egy szinttel beljebb kerül. Egy másik metódus után vagy az osztály végére írt új metódus elé üres sor kerül.

## Alapból biztonságos

 - Verzió-ellenőrzés. A válasz minden fájlnév után egy rövid verziót ír: `app/Pay.php@d4af`. Ezt a következő hívásban visszaadva (`modify app/Pay.php@d4af …`), ha a fájl közben megváltozott, semmi nem íródik, és a válasz megmondja a mostani verziót. - Szintaxis-ellenőrzés. Ha az eredményben olyan szintaxishiba van, amely a fájlban korábban nem volt, semmi nem íródik; a válasz megmutatja a sort és az elemző üzenetét. `--force`-szal mégis íródik. - Mindent vagy semmit. Egy hívásban több fájl is módosítható (mindegyik egy `@@ file <út>` sor alatt). Ha bármelyik szerkesztés hibás, egyik fájl sem íródik. - A fájl formátuma megmarad. A sorvég (LF vagy CRLF), a BOM és a fájl végi újsor (vagy annak hiánya) változatlan. Csak UTF-8 szövegfájlt szerkeszt. - Előnézet. A `--dry` megmutatja az eredményt írás nélkül; a `--diff` a régi és az új sorokat. 

## Visszavonás

Írás előtt a callgraph minden fájlt elment a <code>.callgraph/backups/</code> mappába. Egy <code>undo</code> egy <code>modify</code>-hívást von vissza – az összes fájljával együtt. Újra hívva még egy lépést lép vissza.

```
bash ~/.claude/skills/callgraph/callgraph.sh undo
```

## Több fájl egy hívásban

```
bash ~/.claude/skills/callgraph/callgraph.sh modify <<'EOF'
@@ file app/Models/Contact.php
@@ scopeOrderByName s/scopeOrderByName/scopeOrderByLastName/
@@ file app/Http/Controllers/ContactsController.php
@@ 22 s/orderByName/orderByLastName/
EOF
```

## MCP-n: bekapcsolásra

MCP-n a `modify` egy eszköz, két fő mezővel: `file` és `edits` (a fenti szöveg). Mivel fájlt ír, alapból ki van kapcsolva, mint a `generate` és a `rename`: csak akkor jelenik meg az eszközlistában, ha a szerver `--generate`-tel (vagy `CALLGRAPH_GENERATE=1`-gyel) fut. MCP-n a kapcsos zárójeles, idézőjeles kód egyszerű paraméterként megy, shell-idézés nélkül.

```
claude mcp add -s user callgraph -- ~/.claude/skills/callgraph/bin/$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)/callgraph mcp --auto-update --generate
```

```
{"file": "app/Pay.php", "edits": "@@ Pay$ >\npublic function label(): string\n{\n    return 'pay';\n}"}
```

A többi kliens beállítása: [MCP-szerver](https://callgraph.eu/hu/mcp/).

## Mikor melyik

 - modify – sorok módosítása, beszúrása vagy törlése egy meglévő fájlban. - <a href="/hu/gen/">gen</a> – új osztály, komponens vagy Laravel-funkció írása rövid kifejezésből. - <a href="/hu/gen/#rename">rename</a> – route, osztály vagy metódus átnevezése mindenhol, ahol használják. 

## Kapcsolódó

- [Generátor és rename](https://callgraph.eu/hu/gen/): Új kód rövid kifejezésből; átnevezés az egész projektben.
- [locate](https://callgraph.eu/hu/locate/): Először a módosítandó fájl és metódus megtalálása.
- [MCP-szerver](https://callgraph.eu/hu/mcp/): A bekapcsolható modify, generate és rename eszközök.
- [Tokenspórolás](https://callgraph.eu/hu/tokens/): Miért kerül kevesebb tokenbe a címzett szerkesztés.
