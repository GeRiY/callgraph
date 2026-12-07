//! A folyamatban betöltött projekt-gráfok (gyökerenként egy): az első lekérdezés a lemezről tölti be, a többi a
//! memóriában lévőt frissíti. A CLI-ben ez egy hívás; az MCP-szerver (`callgraph mcp`) egy hosszan futó folyamat,
//! ott a gráf és a hívó-index kérésről kérésre megmarad, és kérésenként csak a változott fájlok frissülnek.
//!
//! Korlátok (hosszan futó szerverhez): legfeljebb `CALLGRAPH_POOL_ROOTS` (alapból 3) gyökér él a memóriában — a
//! legrégebben használt kiszorul (előbb ment, a figyelője leáll; a lemezről újra betölthető) —, és a memóriában
//! tartott adatok becsült mérete (`ProjectGraph::approx_bytes`) `CALLGRAPH_POOL_MB` (alapból 256) alatt marad:
//! túllépésnél előbb a betöltött teljes rekordok dobódnak, utána a legrégebben használt gyökerek.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::ProjectGraph;
use crate::project::ProjectStore;

/// Egy projekt közösen használt gráfja.
pub(crate) type SharedGraph = Arc<Mutex<ProjectGraph>>;

/// Egy kiszorított gyökér: az út és a gráfja.
type Evicted = (PathBuf, SharedGraph);

/// Alapból ennyi gyökér marad a memóriában (a tesztekben, ahol sok ideiglenes gyökér él egy folyamatban, nincs
/// gyakorlati korlát).
const DEFAULT_ROOTS: usize = if cfg!(test) { 10_000 } else { 3 };
/// A memóriában tartott adatok alapértelmezett kerete (MB).
const DEFAULT_MB: usize = 256;
/// A keret-ellenőrzés legfeljebb ennyi időnként fut (a `shared` hívásokon belül).
const BUDGET_EVERY: Duration = Duration::from_secs(5);

/// Gyökerenkénti elem a legutóbbi használat szerinti kiszorítással (LRU).
pub(crate) struct RootPool<V> {
    entries: HashMap<PathBuf, (V, u64)>,
    tick: u64,
    max: usize,
}

impl<V: Clone> RootPool<V> {
    pub(crate) fn new(max: usize) -> Self {
        Self {
            entries: HashMap::new(),
            tick: 0,
            max: max.max(1),
        }
    }

    /// Az elem, és használtnak számít (a legfrissebb lesz).
    pub(crate) fn get(&mut self, root: &Path) -> Option<V> {
        self.tick += 1;
        let tick = self.tick;
        let (value, used) = self.entries.get_mut(root)?;
        *used = tick;
        Some(value.clone())
    }

    /// Beszúrás; a korlát fölé kerülő, legrégebben használt elemek kiszorulnak (ezeket adja vissza).
    pub(crate) fn insert(&mut self, root: PathBuf, value: V) -> Vec<(PathBuf, V)> {
        self.tick += 1;
        self.entries.insert(root.clone(), (value, self.tick));
        let mut out = Vec::new();
        while self.entries.len() > self.max {
            match self.evict_lru(&root) {
                Some(evicted) => out.push(evicted),
                None => break,
            }
        }
        out
    }

    /// A legrégebben használt elem kiszorítása, a `keep` kivételével.
    pub(crate) fn evict_lru(&mut self, keep: &Path) -> Option<(PathBuf, V)> {
        let oldest = self
            .entries
            .iter()
            .filter(|(root, _)| root.as_path() != keep)
            .min_by_key(|(_, (_, used))| *used)
            .map(|(root, _)| root.clone())?;
        let (value, _) = self.entries.remove(&oldest)?;
        Some((oldest, value))
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.values().map(|(value, _)| value)
    }
}

struct Pool {
    roots: RootPool<SharedGraph>,
    budget: usize,
    checked: Option<Instant>,
}

static POOL: OnceLock<Mutex<Pool>> = OnceLock::new();

fn pool() -> MutexGuard<'static, Pool> {
    POOL.get_or_init(|| {
        Mutex::new(Pool {
            roots: RootPool::new(parse_count(
                std::env::var("CALLGRAPH_POOL_ROOTS").ok().as_deref(),
                DEFAULT_ROOTS,
            )),
            budget: parse_count(
                std::env::var("CALLGRAPH_POOL_MB").ok().as_deref(),
                DEFAULT_MB,
            )
            .saturating_mul(1 << 20),
            checked: None,
        })
    })
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
}

/// Egy pozitív egész környezeti érték; üres / érvénytelen / 0 → az alapérték.
fn parse_count(value: Option<&str>, default: usize) -> usize {
    value
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(default)
}

/// A gyökér projekt-gráfja (a `.callgraph/` tárolót létrehozza). `None`, ha a tároló nem hozható létre (pl.
/// írásvédett projekt) — ilyenkor a lekérdezés a gráf nélkül, fájlonként fut.
pub(crate) fn shared(root: &Path) -> Option<SharedGraph> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let store = ProjectStore::at_root(&root);
    store.ensure().ok()?;
    let mut pool = pool();
    if let Some(graph) = pool.roots.get(&root) {
        let evicted = enforce_budget(&mut pool, &root, false);
        drop(pool);
        retire(evicted);
        return Some(graph);
    }
    let graph = Arc::new(Mutex::new(ProjectGraph::open(store.dir().to_path_buf())));
    // az MCP-szerverben (`watch::enable`) az első betöltéskor a gyökér figyelése is elindul
    if super::watch::enabled() {
        let state = super::warm::WatchState::new();
        lock(&graph).attach_watch(Arc::clone(&state));
        super::watch::start_with(root.clone(), Arc::clone(&graph), state);
    }
    let mut evicted = pool.roots.insert(root.clone(), Arc::clone(&graph));
    evicted.extend(enforce_budget(&mut pool, &root, true));
    drop(pool);
    retire(evicted);
    Some(graph)
}

/// A memória-keret betartatása: túllépésnél előbb a betöltött teljes rekordok dobódnak, majd a legrégebben
/// használt gyökerek (a `current` kivételével). Zárolt (épp használt) gráfhoz nem nyúl. `force`: az időkorlát
/// nélkül is fut. A kiszorított gyökereket adja vissza, hogy a pool zárolása nélkül menthetők legyenek.
fn enforce_budget(pool: &mut Pool, current: &Path, force: bool) -> Vec<Evicted> {
    let now = Instant::now();
    if !force
        && pool
            .checked
            .is_some_and(|at| now.duration_since(at) < BUDGET_EVERY)
    {
        return Vec::new();
    }
    pool.checked = Some(now);
    if measure(&pool.roots) <= pool.budget {
        return Vec::new();
    }
    for graph in pool.roots.values() {
        if let Ok(mut graph) = graph.try_lock() {
            graph.shed_loaded();
        }
    }
    let mut evicted = Vec::new();
    while pool.roots.len() > 1 && measure(&pool.roots) > pool.budget {
        match pool.roots.evict_lru(current) {
            Some(item) => evicted.push(item),
            None => break,
        }
    }
    evicted
}

/// A pool gráfjainak becsült összmérete (a zárolt, épp használt gráfok kimaradnak).
fn measure(roots: &RootPool<SharedGraph>) -> usize {
    roots
        .values()
        .filter_map(|graph| graph.try_lock().ok().map(|graph| graph.approx_bytes()))
        .sum()
}

/// A kiszorított gyökerek lezárása: a még mentetlen változások kiírása (ha a gráf éppen nincs használatban); a
/// figyelő magától leáll, amint az utolsó hivatkozás is megszűnik.
fn retire(evicted: Vec<Evicted>) {
    for (_, graph) in evicted {
        if let Ok(mut graph) = graph.try_lock() {
            let _ = graph.save();
        }
    }
}

/// A gráf zárolása; egy korábbi, pánikkal megszakadt kérés után is használható (a gráf minden kérésnél frissül).
pub(crate) fn lock(graph: &SharedGraph) -> MutexGuard<'_, ProjectGraph> {
    graph.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_recently_used_root_is_evicted_beyond_the_limit() {
        let mut pool: RootPool<u32> = RootPool::new(2);
        assert!(pool.insert(PathBuf::from("/a"), 1).is_empty());
        assert!(pool.insert(PathBuf::from("/b"), 2).is_empty());
        // /a használata után /b a legrégebbi
        assert_eq!(pool.get(Path::new("/a")), Some(1));
        let evicted = pool.insert(PathBuf::from("/c"), 3);
        assert_eq!(evicted, vec![(PathBuf::from("/b"), 2)]);
        assert_eq!(pool.len(), 2);
        assert_eq!(pool.get(Path::new("/b")), None);
        assert_eq!(pool.get(Path::new("/a")), Some(1));
    }

    #[test]
    fn eviction_never_removes_the_kept_root_and_a_limit_of_zero_still_holds_one() {
        let mut pool: RootPool<u32> = RootPool::new(0);
        assert!(pool.insert(PathBuf::from("/a"), 1).is_empty());
        assert_eq!(pool.evict_lru(Path::new("/a")), None);
        let evicted = pool.insert(PathBuf::from("/b"), 2);
        assert_eq!(evicted, vec![(PathBuf::from("/a"), 1)]);
        assert_eq!(pool.len(), 1);
    }

    #[test]
    fn env_counts_parse_with_a_default() {
        assert_eq!(parse_count(None, 3), 3);
        assert_eq!(parse_count(Some("0"), 3), 3);
        assert_eq!(parse_count(Some("x"), 3), 3);
        assert_eq!(parse_count(Some(" 5 "), 3), 5);
    }
}
