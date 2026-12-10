//! A fájlonként összesített egyezések rangsora. Kifejezésenként a legerősebb egyezés fajtája számít (a pontos
//! definíció messze a legtöbbet ér, a név-részlet és a string-literál jóval kevesebbet), a kifejezés ritkasága
//! szerint súlyozva (a sok fájlban előforduló, általános kifejezés kevesebbet ér — IDF), és a tesztfájlok kisebb
//! súllyal (az agent jellemzően a megvalósítást keresi; a teszt a listában marad, csak hátrébb). Egy kifejezés sok
//! találata csak kis, korlátos előnyt ad. A rangsor két szintű: elöl a pontos egyezésű fájlok (egy definíció neve
//! vagy a fájlnév maga egy kifejezés — több kifejezésnél se előzze meg egy pontos komponenst a sok kifejezésre csak
//! stringgel illő fordítási / build-fájl), utánuk a többi; szinten belül a pontszám. Holtversenyben az út dönt
//! (stabil).
//!
//! Erős jel a több kifejezést egyesítő azonosító is (`toggleFavorite` a `toggle` + `favorite` kifejezésekre,
//! `PodcastEpisodeController` a `podcast` + `episode`-ra): a fájl a pontos szintre kerül, és a kifejezések számával
//! növő, a ritkaságtól független pontot kap — így akkor is elöl van, ha a kifejezések külön-külön túl általánosak.
//! A típusdeklarációs fájl (`.d.ts`, `.pyi`) definíció- és többkifejezéses egyezése kevesebbet ér egy valódi
//! definíciónál, és nem emeli a fájlt a pontos szintre (a sok felsorolt név miatt ne kerüljön a lista elejére).
//!
//! A property / mező pontos neve definíció-súlyú, de a pontos szintre csak akkor emel, ha legfeljebb
//! `PROPERTY_EXACT_MAX_FILES` fájlban definiált: a sok modellben ismétlődő mező (`$fillable`, `status`) ne kerüljön a
//! pontos osztály- / függvény-találatok elé (a pontszámban a ritkaság-súlyozás úgyis kevesebbet ad neki).
//!
//! A túl általános kifejezés (több mint `TOO_GENERAL` fájlban, vagy az egyező fájlok több mint felében illik —
//! `clean`, `filter`) csak ott számít, ahol a fájl egy pontosabb kifejezésre is illik: ha a kérdésben van pontosabb
//! kifejezés (nem általános, vagy legfeljebb `ANCHOR_MAX_FILES` fájl definiálja / viseli a nevében pontosan), a csak
//! általános kifejezésre illő fájl a lista végére kerül (`demoted`), akkor is, ha pontos definíciója van rá.
//!
//! A fogalom saját modulja (`RoleName`: a fájl / osztály neve a kifejezés + szerep-utótag, `RefundService`) a
//! név-részletnél jóval többet ér, a pontos szintre emel (a széles körben illő kifejezésnél nem), és ha a fájl a fogalom
//! mappájában is áll (`Refunds/RefundService.php`), a mappa súlya hozzáadódik. A hívatlan pontos metódus (a
//! hívó-index szerint senki sem hívja, és nem belépési pont: valószínűleg holt kód) kevesebbet ér és nem emel a
//! pontos szintre — de csak ha a kifejezésnek van más, élő erős egyezése; az egyetlen pontos találat elöl marad.

use std::collections::{HashMap, HashSet};

use super::format::TOO_GENERAL;
use super::matcher::{Hit, Kind, Symbol};

/// Az ismétlés és a hívószám előnyének felső korlátja (a fajták súlykülönbsége alatt marad).
const BONUS_CAP: u64 = 9;
/// A tesztfájl pontszámának szorzója (ezrelékben).
const TEST_FACTOR_PERMILLE: u64 = 600;
/// A fordítási / katalógus-fájl pontszám-szorzója: az ott talált felületi szöveg sokkal gyengébb jel, mint egy
/// kódnév.
const TRANSLATION_FACTOR_PERMILLE: u64 = 100;
/// A több kifejezést egyesítő azonosító pontja kifejezésenként (a ritkaságtól független: a kifejezések együttese
/// akkor is ritka, ha külön-külön általánosak).
const MULTI_TERM_WEIGHT: u64 = 1500;
/// A típusdeklarációs fájl definíció-egyezésének súlya (a valódi definíció 1000-e helyett).
const DECLARATION_DEFINITION_WEIGHT: u64 = 400;
/// Egy kifejezés pontos property-definíciója legfeljebb ennyi fájlban emeli a fájlt a pontos szintre.
const PROPERTY_EXACT_MAX_FILES: usize = 3;
/// Az „egyező fájlok több mint fele” szabály legalább ennyi egyező fájltól él (kevés fájlnál a fele még nem sok).
const GENERAL_MIN_FILES: usize = 10;
/// Egy (akár sok fájlban előforduló) kifejezés pontos, ha legfeljebb ennyi fájl definiálja pontos névvel vagy
/// viseli a fájlnevében: a `MultiIndex` osztályt száz fájl említi, de egy definiálja.
const ANCHOR_MAX_FILES: usize = 3;
/// A csak túl általános kifejezésre illő fájl pontszámának szorzója (ezrelékben): a sorrendjük megmarad, de minden
/// pontosabb kifejezésre is illő fájl mögé kerülnek.
const DEMOTED_FACTOR_PERMILLE: u64 = 50;
/// A hívatlan pontos metódus-definíció súlya (a hívott definíció 1000-e helyett): a szerep-név alatt, a
/// név-részlet fölött marad.
const UNCALLED_DEFINITION_WEIGHT: u64 = 500;

/// Egy fájl a rangsorban: az út (a kimenet alakjában), az egyezések, a pontszám, és hogy a fájl egy azonosítója
/// legfeljebb hány (független) kifejezést egyesít.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileMatch {
    pub path: String,
    pub hits: Vec<Hit>,
    pub score: u64,
    pub multi: usize,
    /// A fájl csak túl általános kifejezésre illik, miközben a kérdésben pontosabb is van (`rank` állítja).
    pub demoted: bool,
    /// A pontos szinten van-e (`rank` állítja; a gráf-közelségi lépés ezen a szinten belül rendez újra).
    pub exact: bool,
}

impl FileMatch {
    /// Az alap-pontszámmal (a ritkaság nélkül; a `rank` számolja újra); üres egyezés-listára `None`.
    pub(crate) fn new(path: String, hits: Vec<Hit>) -> Option<Self> {
        if hits.is_empty() {
            return None;
        }
        let score = score(&hits);
        Some(Self {
            path,
            hits,
            score,
            multi: 0,
            demoted: false,
            exact: false,
        })
    }

    /// A legtöbb kifejezést egyesítő azonosító kifejezés-száma (`Matcher::multi_terms`).
    pub(crate) fn with_multi(mut self, multi: usize) -> Self {
        self.multi = multi;
        self
    }

    /// A fájlban (szövegesen) egyező kifejezések (index), növekvő sorrendben, ismétlés nélkül; a gráf-közelség
    /// (`Kind::Graph`) nem számít.
    pub(crate) fn terms(&self) -> Vec<usize> {
        let mut terms: Vec<usize> = self
            .hits
            .iter()
            .filter(|hit| hit.kind != Kind::Graph)
            .map(|hit| hit.term)
            .collect();
        terms.sort_unstable();
        terms.dedup();
        terms
    }
}

/// Az egyezés-fajta súlya: a kifejezések összefűzésével pontosan kiadott tároló / fájlnév (`Whole`) a legerősebb
/// (a fájl maga a keresett dolog), a pontos definíció és a fájlnév messze erősebb, mint a név-részlet, a string és a hívás
/// (így egy pontos osztálynév nem marad le a több kifejezésre csak név-részlettel illő fájlok mögött). A
/// gráf-közelség (`Graph`) legfeljebb egy név-részletnyit ér.
pub(super) fn weight(kind: Kind) -> u64 {
    match kind {
        Kind::Whole => 1500,
        Kind::Definition => 1000,
        Kind::FileName => 800,
        Kind::RoleName => 700,
        Kind::PathPart => 400,
        Kind::NamePart => 300,
        Kind::StringLit => 300,
        Kind::Call => 200,
        Kind::Graph => 300,
        Kind::StringPart => 50,
    }
}

/// A fajta súlya a fájlban: a típusdeklarációs fájl definíciója kevesebbet ér.
fn file_weight(kind: Kind, declaration: bool) -> u64 {
    if declaration && matches!(kind, Kind::Whole | Kind::Definition) {
        DECLARATION_DEFINITION_WEIGHT
    } else {
        weight(kind)
    }
}

/// A több kifejezést egyesítő azonosító pontja: legalább két kifejezéstől, a kifejezések számával nő.
fn multi_bonus(multi: usize) -> u64 {
    if multi >= 2 {
        MULTI_TERM_WEIGHT * multi as u64
    } else {
        0
    }
}

/// Kifejezésenként a legerősebb egyezés fajtája.
fn best_kinds(hits: &[Hit]) -> HashMap<usize, Kind> {
    let mut best: HashMap<usize, Kind> = HashMap::new();
    for hit in hits {
        best.entry(hit.term)
            .and_modify(|kind| *kind = (*kind).min(hit.kind))
            .or_insert(hit.kind);
    }
    best
}

/// Hívatlan pontos metódus-definíció-e az egyezés (`Callers::uncalled`).
fn uncalled_method(hit: &Hit) -> bool {
    hit.kind == Kind::Definition
        && matches!(&hit.symbol, Symbol::Method { callers, .. } if callers.uncalled)
}

/// Kifejezésenként a fájlban elért súly: a legerősebb egyezésé (`dead`: a hívatlan definíció a kisebb súllyal), de
/// a szerep-név és a fogalom mappája együtt (`Refunds/RefundService.php`) összeadódik.
fn term_weights(
    hits: &[Hit],
    declaration: bool,
    dead: &dyn Fn(&Hit) -> bool,
) -> HashMap<usize, u64> {
    let mut best: HashMap<usize, u64> = HashMap::new();
    let mut role: HashSet<usize> = HashSet::new();
    let mut dir: HashSet<usize> = HashSet::new();
    for hit in hits {
        let full = file_weight(hit.kind, declaration);
        let value = if dead(hit) {
            UNCALLED_DEFINITION_WEIGHT.min(full)
        } else {
            full
        };
        best.entry(hit.term)
            .and_modify(|known| *known = (*known).max(value))
            .or_insert(value);
        match hit.kind {
            Kind::RoleName => {
                role.insert(hit.term);
            }
            Kind::PathPart => {
                dir.insert(hit.term);
            }
            _ => {}
        }
    }
    let home = weight(Kind::RoleName) + weight(Kind::PathPart);
    for term in role.intersection(&dir) {
        if let Some(known) = best.get_mut(term) {
            *known = (*known).max(home);
        }
    }
    best
}

/// A korlátos előny: az ismétlés és a definíció biztos hívói (a legtöbbet hívott egyező definícióé; a névegyezésből
/// sejtett hívók nem számítanak).
fn bonus(hits: &[Hit], distinct: usize) -> u64 {
    let repeats = (hits.len() as u64)
        .saturating_sub(distinct as u64)
        .min(BONUS_CAP);
    let callers = hits
        .iter()
        .filter(|hit| hit.kind == Kind::Definition)
        .filter_map(|hit| match &hit.symbol {
            Symbol::Method { callers, .. } => Some(callers.count as u64),
            _ => None,
        })
        .max()
        .unwrap_or(0)
        .min(BONUS_CAP);
    repeats + callers
}

/// Az alap-pontszám (ritkaság nélkül): kifejezésenként a legerősebb fajta súlya + korlátos előny az ismétlésért és
/// a definíció hívóiért.
pub(crate) fn score(hits: &[Hit]) -> u64 {
    let best = best_kinds(hits);
    best.values().map(|kind| weight(*kind)).sum::<u64>() + bonus(hits, best.len())
}

/// Tesztfájl-e az út (`tests/`, `__tests__/`, `*.spec.*`, `*.test.*`, `*Test.php`, `*_test.rs`…).
pub(crate) fn is_test_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    lower.starts_with("tests/")
        || lower.starts_with("test/")
        || [
            "/tests/",
            "/test/",
            "/__tests__/",
            "/spec/",
            "/androidtest/",
        ]
        .iter()
        .any(|dir| lower.contains(dir))
        || name.contains(".spec.")
        || name.contains(".test.")
        || name.ends_with("test.php")
        || name.ends_with("_test.rs")
        || name.ends_with("tests.swift")
        || name.ends_with("test.kt")
        || name.ends_with("tests.kt")
        || (name.starts_with("test_") && name.ends_with(".py"))
        || name.ends_with("_test.py")
        || name == "conftest.py"
        || name.ends_with("_test.go")
}

/// Fordítási / üzenet-katalógus fájl-e az út: a nyelvfájlok (`lang/hu.json`, `lang/hu/auth.php`, TS / JS szótárak,
/// ugyanaz a felismerés, mint a fordítási nézetben), `messages.*`, `.po` / `.pot` / `.xlf`, és a JSON a
/// nyelvi mappákban (`locales/`, `i18n/`, `translations/`).
pub(crate) fn is_translation_path(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    if crate::packages::crossref::is_lang_path(&norm) {
        return true;
    }
    let lower = norm.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    if matches!(ext, "po" | "pot" | "xlf" | "xliff") {
        return true;
    }
    if name.starts_with("messages.")
        && matches!(ext, "json" | "php" | "yml" | "yaml" | "properties")
    {
        return true;
    }
    ext == "json"
        && lower.split('/').rev().skip(1).any(|dir| {
            matches!(
                dir,
                "lang" | "langs" | "locales" | "locale" | "i18n" | "translations"
            )
        })
}

/// Csak típusokat tartalmazó deklarációs fájl-e az út (`*.d.ts`, `*.d.mts`, `*.d.cts`, `*.pyi`).
pub(crate) fn is_declaration_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    [".d.ts", ".d.mts", ".d.cts", ".pyi"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// A Laravel Wayfinder generált mappájában áll-e a (gyökérhez relatív) út: `resources/js/actions/`,
/// `resources/js/routes/`, `resources/js/wayfinder/`. A hívó csak Wayfinder-projektben kérdezi.
pub(crate) fn is_wayfinder_generated(path: &str) -> bool {
    let unix = path.replace('\\', "/");
    crate::packages::frameworks::laravel::wayfinder::generated_dir(&unix).is_some()
}

/// Rangsor: a pontszám a kifejezések ritkaságával súlyozva (IDF: `1 + ln(fájlok / a kifejezésre illő fájlok)`,
/// ezrelékben), tesztfájlnál (`is_test`: a gyökérhez relatív úton dönt, pl. `is_test_path`) kisebb szorzóval;
/// elöl a pontos egyezésű fájlok (`exact`), szinten belül csökkenő pontszám, holtversenyben út szerint növekvő
/// sorrend.
pub(crate) fn rank(mut files: Vec<FileMatch>, is_test: impl Fn(&str) -> bool) -> Vec<FileMatch> {
    let total = files.len().max(1) as f64;
    let mut df: HashMap<usize, usize> = HashMap::new();
    // kifejezésenként: hány fájl definiálja pontos névvel property-ként
    let mut property_df: HashMap<usize, usize> = HashMap::new();
    for file in &files {
        let terms: HashSet<usize> = file.hits.iter().map(|hit| hit.term).collect();
        for term in terms {
            *df.entry(term).or_default() += 1;
        }
        let properties: HashSet<usize> = file
            .hits
            .iter()
            .filter(|hit| exact_property(hit))
            .map(|hit| hit.term)
            .collect();
        for term in properties {
            *property_df.entry(term).or_default() += 1;
        }
    }
    let rare_property =
        |term: usize| property_df.get(&term).copied().unwrap_or(0) <= PROPERTY_EXACT_MAX_FILES;
    let general = general_terms(&files, &df);
    if !general.is_empty() {
        for file in &mut files {
            // a több kifejezést egyesítő azonosító maga is pontos jel
            file.demoted =
                file.multi < 2 && file.hits.iter().all(|hit| general.contains(&hit.term));
        }
    }
    // kifejezésenként: van-e élő erős egyezés (pontos név, fájlnév, szerep-név, ami nem hívatlan metódus) — csak
    // ekkor számít kevesebbet a hívatlan pontos metódus
    let live: HashSet<usize> = files
        .iter()
        .flat_map(|file| &file.hits)
        .filter(|hit| hit.kind <= Kind::RoleName && !uncalled_method(hit))
        .map(|hit| hit.term)
        .collect();
    let dead = |hit: &Hit| uncalled_method(hit) && live.contains(&hit.term);
    let idf_permille = |term: usize| -> u64 {
        let matched = df.get(&term).copied().unwrap_or(1).max(1) as f64;
        ((1.0 + (total / matched).ln()) * 1000.0).round() as u64
    };
    for file in &mut files {
        let declaration = is_declaration_path(&file.path);
        let best = term_weights(&file.hits, declaration, &dead);
        let weighted: u64 = best
            .iter()
            .map(|(term, weight)| weight * idf_permille(*term) / 1000)
            .sum();
        // a deklarációs fájlban a többkifejezéses név is a kisebb definíció-súllyal számít
        let multi = multi_bonus(file.multi) * file_weight(Kind::Definition, declaration)
            / weight(Kind::Definition);
        let mut score = weighted + multi + bonus(&file.hits, best.len());
        if is_test(&file.path) {
            score = score * TEST_FACTOR_PERMILLE / 1000;
        }
        if is_translation_path(&file.path) {
            score = score * TRANSLATION_FACTOR_PERMILLE / 1000;
        }
        if file.demoted {
            score = score * DEMOTED_FACTOR_PERMILLE / 1000;
        }
        file.score = score;
    }
    // a pontos szintre emelő egyezés: a szerep-név csak a nem széles körben illő kifejezésre (ahol szinte minden
    // fájl illik rá, ott a `PaymentService` nem pontosabb a többinél), a property csak ritkán definiáltként, a
    // metódus csak ha nem (valószínűleg) holt kód
    let files_total = files.len();
    let narrow = |term: usize| !wide(df.get(&term).copied().unwrap_or(0), files_total);
    let lifts = |hit: &Hit| match hit.kind {
        Kind::RoleName => narrow(hit.term),
        Kind::Definition if exact_property(hit) => rare_property(hit.term),
        Kind::Definition => !dead(hit),
        _ => true,
    };
    for file in &mut files {
        file.exact = exact(file, &lifts);
    }
    tests_behind_subjects(&mut files, &is_test);
    files.sort_by(|a, b| {
        b.exact
            .cmp(&a.exact)
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| a.path.cmp(&b.path))
    });
    files
}

/// A tesztfájl a tesztelt forrása mögé (`ChatListStoreTest.kt` → `ChatListStore.kt`, `test_api.py` → `api.py`):
/// ha a forrás is a listán van, és a teszt minden kifejezésére illik, a teszt pontszáma legfeljebb a forrásé
/// `TEST_FACTOR_PERMILLE`-szerese, és a pontos szintre emelő egyezése (pl. egy több kifejezést egyesítő
/// tesztnév) a forrást is a pontos szintre emeli — a teszt így nem előzheti meg a forrást.
fn tests_behind_subjects(files: &mut [FileMatch], is_test: &dyn Fn(&str) -> bool) {
    let mut sources: HashMap<String, usize> = HashMap::new();
    for (at, file) in files.iter().enumerate() {
        if !is_test(&file.path) {
            // azonos törzsű források közül az első (a többi nem egyértelmű, de ártalmatlan)
            sources.entry(file_stem(&file.path)).or_insert(at);
        }
    }
    let pairs: Vec<(usize, usize)> = files
        .iter()
        .enumerate()
        .filter(|(_, file)| is_test(&file.path))
        .filter_map(|(at, file)| {
            let source = *sources.get(&test_subject(&file.path)?)?;
            let mine = files[source].terms();
            file.terms()
                .iter()
                .all(|term| mine.contains(term))
                .then_some((at, source))
        })
        .collect();
    for (test, source) in pairs {
        let cap = files[source].score * TEST_FACTOR_PERMILLE / 1000;
        files[test].score = files[test].score.min(cap);
        if files[test].exact && !files[source].demoted && !is_translation_path(&files[source].path)
        {
            files[source].exact = true;
        }
    }
}

/// A fájlnév törzse kisbetűvel, az első pont előtt (`ChatListStore.kt` → `chatliststore`).
fn file_stem(path: &str) -> String {
    let unix = path.replace('\\', "/");
    let name = unix.rsplit('/').next().unwrap_or(&unix);
    name.split('.').next().unwrap_or(name).to_ascii_lowercase()
}

/// A tesztfájl tesztelt forrásának törzse (`ChatListStoreTest.kt`, `store.spec.ts`, `test_api.py`, `repo_test.go`
/// → `chatliststore`, `store`, `api`, `repo`); `None`, ha a névből nem olvasható ki.
fn test_subject(path: &str) -> Option<String> {
    let stem = file_stem(path);
    let stripped = stem
        .strip_suffix("tests")
        .or_else(|| stem.strip_suffix("test"))
        .or_else(|| stem.strip_prefix("test_"))
        .unwrap_or(&stem)
        .trim_matches('_');
    (!stripped.is_empty()).then(|| stripped.to_owned())
}

/// Széles körben illik-e a kifejezés: több mint `TOO_GENERAL` fájlban, vagy — legalább `GENERAL_MIN_FILES` egyező
/// fájlnál — az egyező fájlok több mint felében (`matched`: a kifejezésre illő fájlok, `total`: az összes).
pub(super) fn wide(matched: usize, total: usize) -> bool {
    matched > TOO_GENERAL || (total >= GENERAL_MIN_FILES && matched * 2 > total)
}

/// A túl általános kifejezések, amelyek csak pontosabb kifejezés mellett számítanak: több mint `TOO_GENERAL`
/// fájlban (vagy — legalább `GENERAL_MIN_FILES` egyező fájlnál — a fájlok több mint felében) illenek, és több mint
/// `ANCHOR_MAX_FILES` fájl definiálja őket pontosan (vagy egy sem). Üres, ha a kérdésben nincs pontosabb, találatot
/// adó kifejezés: csupa általános kifejezésnél a rangsor a régi.
fn general_terms(files: &[FileMatch], df: &HashMap<usize, usize>) -> HashSet<usize> {
    let total = files.len();
    // kifejezésenként: hány fájlban erős (összefűzött / pontos definíció, fájlnév) az egyezés
    let mut strong: HashMap<usize, usize> = HashMap::new();
    for file in files {
        let terms: HashSet<usize> = file
            .hits
            .iter()
            .filter(|hit| hit.kind <= Kind::FileName)
            .map(|hit| hit.term)
            .collect();
        for term in terms {
            *strong.entry(term).or_default() += 1;
        }
    }
    let general: HashSet<usize> = df
        .iter()
        .filter(|&(term, &matched)| {
            let defined = strong.get(term).copied().unwrap_or(0);
            wide(matched, total) && !(1..=ANCHOR_MAX_FILES).contains(&defined)
        })
        .map(|(term, _)| *term)
        .collect();
    // van-e pontosabb kifejezés, amely legalább egy fájlban erősen (definícióként / fájlnévként) illik: a csak
    // szövegben vagy névrészként előforduló ritka szó nem horgony — különben az általános kifejezés pontos
    // definícióit (pl. `read_csv`) egy szöveges találat (`'Heterogeneous …'`) mögé sorolná
    let anchored = df
        .keys()
        .any(|term| !general.contains(term) && strong.get(term).copied().unwrap_or(0) > 0);
    if anchored { general } else { HashSet::new() }
}

/// A pontos szinten van-e a fájl: egy definíció neve (osztály, komponens, függvény, konstans, útvonal-definíció,
/// ritka property) vagy a fájl neve / törzse maga egy kifejezés (vagy a kifejezés + szerep-utótag), vagy egy
/// azonosítója legalább két kifejezést egyesít. A típusdeklarációs fájl definíciója és többkifejezéses neve ehhez
/// nem elég (a fájlneve igen); a `lifts` dönti el, hogy egy erős egyezés tényleg emel-e (a sok fájlban definiált
/// property, az általános kifejezés szerep-neve és a hívatlan metódus nem).
fn exact(file: &FileMatch, lifts: &dyn Fn(&Hit) -> bool) -> bool {
    if is_translation_path(&file.path) || file.demoted {
        return false;
    }
    let declaration = is_declaration_path(&file.path);
    (file.multi >= 2 && !declaration)
        || file.hits.iter().any(|hit| match hit.kind {
            Kind::FileName => true,
            Kind::Whole | Kind::Definition | Kind::RoleName => !declaration && lifts(hit),
            _ => false,
        })
}

/// Pontos property-definíció-e az egyezés.
fn exact_property(hit: &Hit) -> bool {
    hit.kind == Kind::Definition && matches!(hit.symbol, Symbol::Property { .. })
}

/// Csillagok a kiíráshoz, a legjobb fájlhoz mért pontszám szerint (★★★ / ★★ / ★).
pub(crate) fn stars(score: u64, top: u64) -> &'static str {
    let top = top.max(1);
    if score * 4 >= top * 3 {
        "★★★"
    } else if score * 5 >= top * 2 {
        "★★"
    } else {
        "★"
    }
}
