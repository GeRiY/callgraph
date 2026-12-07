//! Meleg MCP-index: a hosszan futó szerverben egy változatlan projekten az ismételt, projekt-szintű lekérdezés nem
//! járja be a könyvtárfát (a fájllista gyorsítótárból jön); az ismert fájlok bélyege viszont minden hívásnál
//! ellenőrzött, így egy szerkesztés a figyelő késése nélkül is azonnal látszik. A fájlfigyelő (`watch`) minden releváns
//! változásnál növeli a gyökér `WatchState` generációját és feljegyzi a változott utakat; a `WalkCache` az utolsó
//! bejárás eredményét tartja a generációval, amelynél készült. Egy lekérdezés (`project_files`):
//! - azonos generáció → találat: a tárolt fájllista, bejárás nélkül, az ismert fájlok `stat`-jával
//!   (`timing warm hit stat N`);
//! - csak ismert, létező fájlok változtak → a lista marad, szintén `stat` (`timing warm refresh N`: a jelzett utak);
//! - új / törölt / átnevezett fájl, mappa, ignore-fájl, eseménytúlcsordulás, a biztonsági idő lejárta, vagy nincs
//!   gyorsítótár → a régi út: teljes bejárás + teljes bélyeg-ellenőrzés.
//!
//! Figyelő nélkül (CLI, vagy a figyelő nem indult) a viselkedés pontosan a régi. A biztonsági háló: MCP-ben
//! legalább `CALLGRAPH_WARM_SAFETY_SECS` (alapból 60, 0 = kikapcsolva) másodpercenként teljes frissítés, ha egy
//! esemény elveszett volna.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use rayon::prelude::*;

use super::ProjectGraph;
use crate::analysis::Analyzer;
use crate::error::Result;
use crate::io::FileWalker;

/// A biztonsági teljes frissítés alapértelmezett időköze.
const DEFAULT_SAFETY_SECS: u64 = 60;
/// Ennél több függő út fölött nem követjük az utakat: teljes frissítés lesz belőle.
const MAX_PENDING: usize = 2000;

/// A figyelő által gyűjtött változások (egy zár alatt, hogy a generáció és az utak konzisztensek legyenek).
#[derive(Debug, Default)]
struct Events {
    generation: u64,
    pending: BTreeSet<PathBuf>,
    /// Az utak nem elegendők (ignore-fájl változott, túlcsordulás): teljes frissítés kell.
    full: bool,
}

/// Egy gyökér változás-állapota: a figyelő szál írja, a lekérdezések olvassák.
#[derive(Debug, Default)]
pub(crate) struct WatchState {
    events: Mutex<Events>,
    active: AtomicBool,
}

/// Egy `take` eredménye: a generáció, amelyig a változások beleértendők, és maguk a változások.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) generation: u64,
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) full: bool,
}

impl WatchState {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn events(&self) -> MutexGuard<'_, Events> {
        self.events.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Fut-e a figyelő (csak akkor megbízható a gyorsítótár, ha igen).
    pub(crate) fn active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    pub(crate) fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Relaxed);
    }

    /// Változás feljegyzése (a generáció nő). `full`: az utak nem elegendők. Üres, nem-teljes hívás semmit sem tesz.
    pub(crate) fn record(&self, paths: Vec<PathBuf>, full: bool) {
        if paths.is_empty() && !full {
            return;
        }
        let mut events = self.events();
        events.generation += 1;
        if full || events.pending.len() + paths.len() > MAX_PENDING {
            events.full = true;
            events.pending.clear();
        } else if !events.full {
            events.pending.extend(paths);
        }
    }

    /// A jelenlegi generáció.
    pub(crate) fn generation(&self) -> u64 {
        self.events().generation
    }

    /// A függő változások átvétele (kiürülnek); a visszaadott generációig minden benne van.
    pub(crate) fn take(&self) -> Taken {
        let mut events = self.events();
        Taken {
            generation: events.generation,
            paths: std::mem::take(&mut events.pending).into_iter().collect(),
            full: std::mem::take(&mut events.full),
        }
    }
}

/// Mit kell tenni egy átvett változás-adaggal.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Csak ezek az (ismert, létező) fájlok frissülnek.
    Paths(Vec<PathBuf>),
    /// Teljes bejárás és bélyeg-ellenőrzés.
    Full,
}

/// Az utolsó teljes bejárás eredménye és a generáció, amelynél készült.
#[derive(Debug)]
pub(crate) struct WalkCache {
    files: Arc<Vec<PathBuf>>,
    known: HashSet<PathBuf>,
    /// A bejárt mappák és a módosítási idejük a bejáráskor (`None`: nem megbízható — olvashatatlan, vagy a bejárással
    /// egy időben módosult —, ezért a következő híváskor mindenképp újra bejárunk).
    dirs: Vec<(PathBuf, Option<SystemTime>)>,
    generation: u64,
    /// Mikor volt utoljára teljes frissítés (a biztonsági háló ehhez mér).
    full_at: Instant,
}

impl WalkCache {
    pub(crate) fn new(
        files: Vec<PathBuf>,
        dirs: Vec<(PathBuf, Option<SystemTime>)>,
        generation: u64,
        now: Instant,
    ) -> Self {
        Self {
            known: files.iter().cloned().collect(),
            files: Arc::new(files),
            dirs,
            generation,
            full_at: now,
        }
    }

    /// Változatlanok-e a bejárt mappák (módosítási idő): egy mappa mtime-ja változik, ha bejegyzés jött létre /
    /// tűnt el / nevezték át benne — így egy épp létrehozott fájl a figyelő késésétől függetlenül kiderül.
    pub(crate) fn dirs_unchanged(&self) -> bool {
        self.dirs
            .par_iter()
            .all(|(dir, stamp)| stamp.is_some() && dir_mtime(dir) == *stamp)
    }

    fn stale(&self, now: Instant, safety: Option<Duration>) -> bool {
        safety.is_some_and(|limit| now.saturating_duration_since(self.full_at) >= limit)
    }

    /// Találat-e: azonos a generáció, és a biztonsági idő nem járt le.
    pub(crate) fn is_hit(&self, generation: u64, now: Instant, safety: Option<Duration>) -> bool {
        self.generation == generation && !self.stale(now, safety)
    }

    /// Az átvett változások kezelése: csak akkor útvonalas frissítés, ha minden út egy ismert, létező fájl (a
    /// fájllista így nem változhat); minden más (új / törölt fájl, mappa) teljes frissítés.
    pub(crate) fn plan(&self, taken: &Taken, now: Instant, safety: Option<Duration>) -> Plan {
        let paths_only = !taken.full
            && !self.stale(now, safety)
            && taken
                .paths
                .iter()
                .all(|path| self.known.contains(path) && path.is_file());
        if paths_only {
            Plan::Paths(taken.paths.clone())
        } else {
            Plan::Full
        }
    }
}

/// Egy gráf meleg állapota: a figyelő állapota és a bejárás-gyorsítótár.
pub(crate) struct Warm {
    state: Arc<WatchState>,
    cache: Option<WalkCache>,
}

impl Warm {
    pub(crate) fn new(state: Arc<WatchState>) -> Self {
        Self { state, cache: None }
    }
}

/// A biztonsági teljes frissítés időköze (`CALLGRAPH_WARM_SAFETY_SECS`; 0 = kikapcsolva), a folyamatban egyszer olvasva.
fn safety() -> Option<Duration> {
    static SAFETY: OnceLock<Option<Duration>> = OnceLock::new();
    *SAFETY
        .get_or_init(|| parse_safety(std::env::var("CALLGRAPH_WARM_SAFETY_SECS").ok().as_deref()))
}

/// A környezeti érték: üres / érvénytelen → alapérték, `0` → nincs biztonsági háló.
fn parse_safety(value: Option<&str>) -> Option<Duration> {
    let secs = value
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_SAFETY_SECS);
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Egy mappa módosítási ideje (`None`, ha nem olvasható).
fn dir_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).ok()?.modified().ok()
}

/// A bejárás kezdete körüli ennyi időn belül módosult mappa mtime-ja nem megbízható (a fájlrendszer időbélyeg-
/// felbontása miatt egy közben létrejött fájl nem látszana a különbségben).
const UNSTABLE_DIR: Duration = Duration::from_millis(250);

/// A gyökér kódfájljai a régi bejárási sorrendben és a bejárt mappák mtime-jukkal.
fn walk_with_dirs(
    root: &Path,
    analyzer: &Analyzer,
) -> (Vec<PathBuf>, Vec<(PathBuf, Option<SystemTime>)>) {
    let _timing = crate::timing::span("walk");
    let start = SystemTime::now();
    let (files, dirs) = FileWalker::for_registry(analyzer.registry())
        .collect_with_dirs(&[root.to_path_buf()], &mut |_| {});
    let dirs = dirs
        .into_iter()
        // a saját gyorsítótár-mappa (`.callgraph/…`) kimarad: a mentés minden hívásnál írja, a mtime-ja így mindig
        // „változást” jelezne (kódfájl nincs benne)
        .filter(|dir| {
            !dir.components()
                .any(|part| part.as_os_str() == ".callgraph")
        })
        .map(|dir| {
            let stamp = dir_mtime(&dir).filter(|mtime| {
                start
                    .duration_since(*mtime)
                    .is_ok_and(|age| age >= UNSTABLE_DIR)
            });
            (dir, stamp)
        })
        .collect();
    (super::legacy_order(analyzer.registry(), files), dirs)
}

/// A gyökér kódfájljai a régi bejárási sorrendben.
fn walk(root: &Path, analyzer: &Analyzer) -> Vec<PathBuf> {
    walk_with_dirs(root, analyzer).0
}

/// A projekt fájljai (a bejárás sorrendjében) és a gráf naprakészre hozása. Meleg (figyelt) gyökéren a változatlan
/// projekt nem jár be és nem `stat`-ol (lásd a modul leírását); figyelő nélkül a régi bejárás + teljes frissítés.
/// A hívónak a gráf zárját kell tartania; a mentés a gráf piszkos jelzője szerint (`save`) a hívó dolga.
pub(crate) fn project_files(
    graph: &mut ProjectGraph,
    root: &Path,
    analyzer: &Analyzer,
) -> Result<Arc<Vec<PathBuf>>> {
    let Some(mut warm) = graph.warm.take() else {
        return cold(graph, root, analyzer);
    };
    if !warm.state.active() {
        // a figyelő nem fut (még nem indult / leállt): semmi sem garantált, a régi út
        warm.cache = None;
        graph.warm = Some(warm);
        return cold(graph, root, analyzer);
    }
    let result = warm_sync(&mut warm, graph, root, analyzer, Instant::now());
    if result.is_err() {
        warm.cache = None;
    }
    graph.warm = Some(warm);
    result
}

/// A régi út: bejárás + teljes bélyeg-ellenőrzés.
fn cold(graph: &mut ProjectGraph, root: &Path, analyzer: &Analyzer) -> Result<Arc<Vec<PathBuf>>> {
    let files = walk(root, analyzer);
    graph.refresh(&files, true, analyzer)?;
    Ok(Arc::new(files))
}

fn warm_sync(
    warm: &mut Warm,
    graph: &mut ProjectGraph,
    root: &Path,
    analyzer: &Analyzer,
    now: Instant,
) -> Result<Arc<Vec<PathBuf>>> {
    let safety = safety();
    // találat: a fájllista a figyelő szerint nem változott (új / törölt fájl nincs) — a bejárás kimarad, de az
    // ismert fájlok bélyege minden hívásnál ellenőrzött (`stat`), így egy szerkesztés a figyelő késése nélkül is látszik
    if let Some(cache) = &warm.cache
        && cache.is_hit(warm.state.generation(), now, safety)
    {
        let files = Arc::clone(&cache.files);
        crate::timing::count("warm hit stat", files.len() + cache.dirs.len());
        let _timing = crate::timing::span("warm hit");
        // egy közben törölt fájl hibát ad, egy megváltozott mappa új / törölt fájlt jelez: ilyenkor a teljes
        // (bejárásos) út dönt
        if graph.refresh(&files, false, analyzer).is_ok() && cache.dirs_unchanged() {
            return Ok(files);
        }
        warm.cache = None;
    }
    let taken = warm.state.take();
    let plan = warm
        .cache
        .as_ref()
        .map_or(Plan::Full, |cache| cache.plan(&taken, now, safety));
    if let Plan::Paths(paths) = plan
        && let Some(cache) = warm.cache.as_mut()
    {
        // a jelzett fájlok változtak, a lista nem: itt is az összes ismert fájl bélyege ellenőrzött (a jelzés még
        // nem jött meg minden szerkesztésről), a jelzett utak száma csak a méréshez
        crate::timing::count("warm refresh", paths.len());
        let _timing = crate::timing::span("warm refresh time");
        if graph.refresh(&cache.files, false, analyzer).is_ok() && cache.dirs_unchanged() {
            cache.generation = taken.generation;
            return Ok(Arc::clone(&cache.files));
        }
        warm.cache = None;
    }
    let (files, dirs) = walk_with_dirs(root, analyzer);
    graph.refresh(&files, true, analyzer)?;
    let cache = WalkCache::new(files, dirs, taken.generation, now);
    let files = Arc::clone(&cache.files);
    warm.cache = Some(cache);
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "callgraph-warm-{}-{}",
            std::process::id(),
            name.replace('/', "_")
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.php");
        std::fs::write(&file, "<?php\n").unwrap();
        file
    }

    #[test]
    fn the_generation_counts_recorded_changes_and_take_drains_them() {
        let state = WatchState::new();
        assert_eq!(state.generation(), 0);
        state.record(Vec::new(), false);
        assert_eq!(state.generation(), 0);
        state.record(vec![PathBuf::from("/p/a.php")], false);
        state.record(
            vec![PathBuf::from("/p/a.php"), PathBuf::from("/p/b.php")],
            false,
        );
        assert_eq!(state.generation(), 2);
        let taken = state.take();
        assert_eq!(taken.generation, 2);
        assert_eq!(taken.paths.len(), 2);
        assert!(!taken.full);
        let again = state.take();
        assert!(again.paths.is_empty());
        assert_eq!(again.generation, 2);
    }

    #[test]
    fn a_full_record_or_an_overflow_drops_the_paths() {
        let state = WatchState::new();
        state.record(vec![PathBuf::from("/p/a.php")], true);
        let taken = state.take();
        assert!(taken.full && taken.paths.is_empty());
        let many: Vec<PathBuf> = (0..=MAX_PENDING)
            .map(|n| PathBuf::from(format!("/p/{n}.php")))
            .collect();
        state.record(many, false);
        assert!(state.take().full);
    }

    #[test]
    fn a_cache_hits_only_on_the_same_generation_within_the_safety_window() {
        let t0 = Instant::now();
        let cache = WalkCache::new(vec![PathBuf::from("/p/a.php")], Vec::new(), 3, t0);
        let safety = Some(Duration::from_secs(60));
        assert!(cache.is_hit(3, t0 + Duration::from_secs(5), safety));
        assert!(!cache.is_hit(4, t0, safety));
        // a biztonsági idő lejárta után nem találat; kikapcsolva (None) sosem jár le
        assert!(!cache.is_hit(3, t0 + Duration::from_secs(61), safety));
        assert!(cache.is_hit(3, t0 + Duration::from_secs(3600), None));
    }

    #[test]
    fn known_existing_files_refresh_by_path_anything_else_is_full() {
        let file = temp_file("plan");
        let t0 = Instant::now();
        let cache = WalkCache::new(vec![file.clone()], Vec::new(), 1, t0);
        let taken = |paths: Vec<PathBuf>, full| Taken {
            generation: 2,
            paths,
            full,
        };
        let safety = Some(Duration::from_secs(60));
        assert_eq!(
            cache.plan(&taken(vec![file.clone()], false), t0, safety),
            Plan::Paths(vec![file.clone()])
        );
        // ismeretlen (új) fájl, mappa, teljes jelzés, lejárt biztonsági idő → teljes
        let unknown = file.with_file_name("new.php");
        assert_eq!(
            cache.plan(&taken(vec![unknown], false), t0, safety),
            Plan::Full
        );
        let dir = file.parent().unwrap().to_path_buf();
        assert_eq!(cache.plan(&taken(vec![dir], false), t0, safety), Plan::Full);
        assert_eq!(cache.plan(&taken(Vec::new(), true), t0, safety), Plan::Full);
        let late = t0 + Duration::from_secs(120);
        assert_eq!(
            cache.plan(&taken(vec![file.clone()], false), late, safety),
            Plan::Full
        );
        // törölt fájl → teljes
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            cache.plan(&taken(vec![file.clone()], false), t0, safety),
            Plan::Full
        );
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn the_safety_interval_parses_with_a_default_and_zero_disables() {
        assert_eq!(parse_safety(None), Some(Duration::from_secs(60)));
        assert_eq!(parse_safety(Some("abc")), Some(Duration::from_secs(60)));
        assert_eq!(parse_safety(Some(" 5 ")), Some(Duration::from_secs(5)));
        assert_eq!(parse_safety(Some("0")), None);
    }
}
