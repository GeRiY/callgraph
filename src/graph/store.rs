//! `ProjectGraph`: a projekt fájljainak gráfjai egy hozzáfűzős packben (`.callgraph/graph.pack`), egy kis
//! manifesztben (`index.bin`: út → bélyeg + a rekord helye) és a szűkített fájlonkénti tényekben (`facts.bin`).
//! Indításkor csak a manifest töltődik; a teljes hatókörű lekérdezések (`--grep`, `--depth`, `callers`,
//! `--strings`, `--const`) a `facts.bin`-ből válaszolnak, a pack csak az egyfájlos nézetekhez (outline, `--body` …)
//! és a változott fájlokhoz kell. Egy meleg lekérdezés így a projekt méretétől függetlenül állandó számú fájlt nyit.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use super::codec::{self, ManifestEntry};
use super::persist;
use super::record::{FileFacts, FileStamp};
use super::warm::{Warm, WatchState};
use crate::analysis::Analyzer;
use crate::error::Result;
use crate::index::CallerIndex;
use crate::model::FileGraph;
use crate::query::snippet;

/// A manifest fájlneve a `.callgraph/` mappában.
const MANIFEST_FILE: &str = "index.bin";
/// A teljes rekordok packje.
const PACK_FILE: &str = "graph.pack";
/// A szűkített fájlonkénti tények.
const FACTS_FILE: &str = "facts.bin";
/// Az előre-irányú hívásgráf oldalfájlja (`persist`): a tényekből épül, a generációjuk szerint érvényes.
const CALLS_FILE: &str = "calls.bin";
/// A korábbi tárolók (JSONL gráf, JSON-cache, shardos változat): az új tároló első építésekor törlődnek.
const LEGACY_FILES: [&str; 4] = [
    "index.jsonl",
    "cache.jsonl",
    "cache.jsonl.lock",
    "callers.bin",
];
const LEGACY_DIR: &str = "graph";
/// A pack ennél kisebb méretnél nem tömörül (a holt terület ott nem számít); a tesztekben kicsi, hogy a tömörítés
/// kis fájlokkal is kipróbálható legyen.
const COMPACT_MIN: u64 = if cfg!(test) { 4096 } else { 1 << 20 };
/// Ennél több fájl egyszerre elemzésekor (hideg indexelés) a teljes rekordok nem maradnak a memóriában: a packbe
/// íródnak, a teljes hatókörű lekérdezésekhez a szűkített tények kellenek. Ha mégis kell egy teljes rekord, a
/// `load_full` a packből olvassa. Kis kötegnél (egyfájlos nézet, szerkesztett fájl) a teljes rekord kéznél marad.
const KEEP_FULL_MAX: usize = 64;

/// Egy ismert fájl: a bélyeg és a teljes rekordja helye a packben (`len == 0`: nincs a packben).
#[derive(Debug, Clone, Copy)]
struct Tracked {
    stamp: FileStamp,
    offset: u64,
    len: u32,
}

/// Egy fájl szűkített tényei (`FileFacts::slim`) és a tárolt kerete (újraírás kódolás nélkül).
struct FactEntry {
    stamp: FileStamp,
    facts: FileFacts,
    frame: Option<Vec<u8>>,
}

/// Az oldalfájl háttérben futó előre-olvasása: (a tárolt generáció, a gráf), ha a fájl ép.
type Prefetch = std::thread::JoinHandle<Option<(u64, crate::algo::CallGraph)>>;

/// Egy elemzendő fájl: az út és a frissítés előtti bélyeg.
type Work<'a> = (&'a Path, FileStamp);

/// Egy elemzés eredménye: kulcs, bélyeg, a teljes tények (ha a memóriában maradnak), a pack-keret, és a szűkített
/// tények a `facts.bin`-keretükkel — mind az elemző szálon készül, így a kiírás előtt nincs soros utómunka.
struct Analyzed {
    key: String,
    stamp: FileStamp,
    full: Option<FileFacts>,
    frame: Vec<u8>,
    slim: FileFacts,
    slim_frame: Option<Vec<u8>>,
}

/// Egy `ProjectGraph::update` eredménye: hány fájl elemződött újra, hány került ki (törölt), hány volt naprakész.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refreshed {
    pub updated: usize,
    pub removed: usize,
    pub unchanged: usize,
}

/// Mérőszámok a tesztekhez: hány tároló-fájlt nyitott meg és hány teljes rekordot olvasott a példány.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Stats {
    pub files_opened: usize,
    pub records_read: usize,
    pub analyzed: usize,
    /// Hányszor épült a hívásgráf a tényekből (az oldalfájlból betöltött nem számít).
    pub graph_builds: usize,
}

/// A projekt-gráf (a folyamatban gyökerenként egy példány: `graph::shared`).
pub(crate) struct ProjectGraph {
    dir: PathBuf,
    tracked: HashMap<String, Tracked>,
    /// Az utolsó teljes frissítés fájl-sorrendje (a régi bejárás sorrendje: a hívó-index holtversenyei ezt követik).
    order: Vec<String>,
    /// A memóriában lévő teljes rekordok (az egyfájlos nézetekhez; az MCP-szerverben kérésről kérésre megmaradnak).
    loaded: HashMap<String, FileFacts>,
    /// A `facts.bin` tartalma, ha már kellett.
    facts: Option<HashMap<String, FactEntry>>,
    /// A most elemzett fájlok szűkített tényei, amíg a `facts.bin` nincs betöltve (`facts == None`): a `load_facts`
    /// innen veszi át őket, újra-szűkítés és újrakódolás nélkül.
    fresh: HashMap<String, FactEntry>,
    callers: CallerIndex,
    /// A tények változás-számlálója: minden elemzett, törölt vagy átrendezett fájl növeli. A belőlük számolt
    /// szerkezetek (hívó-index, hívásgráf) azt jegyzik fel, melyik értékénél épültek.
    changes: u64,
    /// A `changes` értéke a hívó-index építésekor (`None`: még nem épült).
    callers_at: Option<u64>,
    /// Az előre-irányú hívásgráf (`crate::algo`): lustán jön, az oldalfájlból (`calls.bin`) vagy a tényekből építve;
    /// a hívó-indextől függetlenül (a gráf-módoknak az nem kell).
    algo: Option<crate::algo::CallGraph>,
    /// A `changes` értéke a hívásgráf betöltésekor / építésekor.
    algo_at: Option<u64>,
    /// Az oldalfájl előre-olvasása (`prefetch_call_graph`), amíg a `call_graph` át nem veszi.
    prefetch: Option<Prefetch>,
    /// A hívásgráfból számolt, kérésről kérésre megmaradó eredmények (PageRank, `arch`): a gráffal együtt cserélődik.
    derived: crate::algo::project::Derived,
    manifest_dirty: bool,
    facts_dirty: bool,
    stats: Stats,
    /// A meleg MCP-index állapota (csak figyelt gyökéren; `warm::project_files`).
    pub(super) warm: Option<Warm>,
}

impl ProjectGraph {
    /// Megnyitás: csak a manifest olvasódik be. Hiányzó, sérült, régi formátumú vagy más build által írt manifest:
    /// üres gráf, a régi tárolók (pack, `facts.bin`, a korábbi JSONL gráf, JSON-cache és shardok) törlődnek, és a
    /// következő frissítés csendben újraépít.
    pub(crate) fn open(dir: PathBuf) -> Self {
        let mut graph = Self {
            dir,
            tracked: HashMap::new(),
            order: Vec::new(),
            loaded: HashMap::new(),
            facts: None,
            fresh: HashMap::new(),
            callers: CallerIndex::build(std::iter::empty()),
            changes: 0,
            callers_at: None,
            algo: None,
            algo_at: None,
            prefetch: None,
            derived: crate::algo::project::Derived::default(),
            manifest_dirty: false,
            facts_dirty: false,
            stats: Stats::default(),
            warm: None,
        };
        graph.stats.files_opened += 1;
        match codec::read_manifest(&graph.dir.join(MANIFEST_FILE)) {
            Some(entries) => {
                for entry in entries {
                    graph.tracked.insert(
                        entry.path,
                        Tracked {
                            stamp: FileStamp {
                                mtime: entry.mtime,
                                size: entry.size,
                                ctime: entry.ctime,
                            },
                            offset: entry.offset,
                            len: entry.len,
                        },
                    );
                }
            }
            None => {
                graph.manifest_dirty = true;
                graph.reset_storage();
            }
        }
        graph
    }

    /// A gyökér fájlfigyelőjének bekötése: ettől a `warm::project_files` bejárás nélkül (csak az ismert fájlok
    /// `stat`-jával) válaszol a változatlan fájllistán.
    pub(crate) fn attach_watch(&mut self, state: std::sync::Arc<WatchState>) {
        self.warm = Some(Warm::new(state));
    }

    /// A memóriában tartott adatok becsült mérete bájtban: a betöltött teljes rekordok és a `facts.bin`-keretek
    /// kódolt hossza kétszerezve (a dekódolt alak nagyobb) — pontos mérés helyett olcsó becslés a pool keretéhez.
    pub(crate) fn approx_bytes(&self) -> usize {
        let loaded: usize = self
            .loaded
            .keys()
            .map(|key| {
                self.tracked
                    .get(key)
                    .map_or(0, |tracked| tracked.len as usize)
            })
            .sum();
        let facts: usize = self.facts.as_ref().map_or(0, |entries| {
            entries
                .values()
                .map(|entry| entry.frame.as_ref().map_or(0, Vec::len))
                .sum()
        });
        (loaded + facts) * 2
    }

    /// A betöltött teljes rekordok eldobása (a packből újra betölthetők); a szűkített tények maradnak.
    pub(crate) fn shed_loaded(&mut self) {
        self.loaded.clear();
    }

    /// Az érvénytelen tároló eltakarítása (a `notes.jsonl` és a `.gitignore` marad).
    fn reset_storage(&self) {
        let _ = fs::remove_file(self.dir.join(PACK_FILE));
        let _ = fs::remove_file(self.dir.join(FACTS_FILE));
        let _ = fs::remove_file(self.dir.join(CALLS_FILE));
        let _ = fs::remove_dir_all(self.dir.join(LEGACY_DIR));
        for name in LEGACY_FILES {
            let _ = fs::remove_file(self.dir.join(name));
        }
    }

    /// A példány mérőszámai (a tesztek ezzel ellenőrzik, hogy a meleg lekérdezés állandó számú fájlt nyit).
    #[cfg(test)]
    pub(crate) fn stats(&self) -> Stats {
        self.stats
    }

    /// A megadott fájlok bélyegének ellenőrzése (stat, tartalom-olvasás nélkül); a változott / új fájlok elemzése
    /// (párhuzamosan), a rekordjaik egyetlen hozzáfűzéssel a packbe. `full`: a `files` a teljes projekt a bejárás
    /// sorrendjében — a benne nem szereplő (törölt, átnevezett) fájlok kikerülnek, és ez lesz a hívó-index sorrendje.
    pub(crate) fn refresh(
        &mut self,
        files: &[PathBuf],
        full: bool,
        analyzer: &Analyzer,
    ) -> Result<()> {
        let _timing = crate::timing::span("refresh");
        let stamps: Vec<FileStamp> = files.par_iter().map(|file| FileStamp::of(file)).collect();
        let work: Vec<Work<'_>> = files
            .iter()
            .zip(stamps)
            .filter(|(file, stamp)| {
                self.tracked
                    .get(file.to_string_lossy().as_ref())
                    .is_none_or(|tracked| tracked.stamp != *stamp)
            })
            .map(|(file, stamp)| (file.as_path(), stamp))
            .collect();
        crate::timing::count("reparsed_files", work.len());
        let analyze = crate::timing::span("analyze");
        self.analyze(&work, analyzer, work.len() <= KEEP_FULL_MAX)?;
        drop(analyze);
        if full {
            let order: Vec<String> = files
                .iter()
                .map(|file| file.to_string_lossy().into_owned())
                .collect();
            self.prune(&order);
            if order != self.order {
                self.order = order;
                self.changes += 1;
            }
        }
        Ok(())
    }

    /// Frissítés a `callgraph refresh` / az MCP-figyelő számára: a `files` bélyegének ellenőrzése, a változott /
    /// új fájlok elemzése (mint a `refresh`), a `gone` kulcsok (törölt fájlok) eltávolítása, és a `files` szűkített
    /// tényei naprakészen (`facts.bin`) — így a következő lekérdezés semmit sem elemez. `full`: mint a `refresh`.
    pub(crate) fn update(
        &mut self,
        files: &[PathBuf],
        gone: &[String],
        full: bool,
        analyzer: &Analyzer,
    ) -> Result<Refreshed> {
        let pruned = if full {
            let keep: HashSet<String> = files
                .iter()
                .map(|file| file.to_string_lossy().into_owned())
                .collect();
            self.tracked
                .keys()
                .filter(|key| !keep.contains(*key))
                .count()
        } else {
            0
        };
        let analyzed = self.stats.analyzed;
        self.refresh(files, full, analyzer)?;
        let updated = self.stats.analyzed - analyzed;
        self.load_facts(files, analyzer)?;
        let removed = pruned + self.forget(gone);
        Ok(Refreshed {
            updated,
            removed,
            unchanged: files.len().saturating_sub(updated),
        })
    }

    /// A megadott kulcsú (törölt) fájlok eltávolítása a gráfból; a ténylegesen ismert fájlok száma.
    fn forget(&mut self, keys: &[String]) -> usize {
        if keys.is_empty() {
            return 0;
        }
        let drop: HashSet<&str> = keys.iter().map(String::as_str).collect();
        let before = self.tracked.len();
        self.tracked.retain(|path, _| !drop.contains(path.as_str()));
        let removed = before - self.tracked.len();
        self.loaded.retain(|path, _| !drop.contains(path.as_str()));
        self.fresh.retain(|path, _| !drop.contains(path.as_str()));
        if let Some(facts) = self.facts.as_mut() {
            let before = facts.len();
            facts.retain(|path, _| !drop.contains(path.as_str()));
            self.facts_dirty |= facts.len() != before;
        }
        let order = self.order.len();
        self.order.retain(|path| !drop.contains(path.as_str()));
        if removed > 0 || order != self.order.len() {
            self.manifest_dirty = true;
            self.changes += 1;
        }
        removed
    }

    /// Az ismert fájlok kulcsai, amelyek a megadott út (fájl vagy mappa) alatt vannak — a `refresh` ezekből tudja,
    /// melyik fájl tűnt el.
    pub(crate) fn tracked_under(&self, path: &Path) -> Vec<String> {
        let mut keys: Vec<String> = self
            .tracked
            .keys()
            .filter(|key| Path::new(key.as_str()).starts_with(path))
            .cloned()
            .collect();
        keys.sort();
        keys
    }

    /// A teljes projekt-listában nem szereplő fájlok eltávolítása (a pack-rekordjuk holt terület lesz).
    fn prune(&mut self, order: &[String]) {
        let keep: HashSet<&str> = order.iter().map(String::as_str).collect();
        let before = self.tracked.len();
        self.tracked.retain(|path, _| keep.contains(path.as_str()));
        if self.tracked.len() != before {
            self.manifest_dirty = true;
            self.changes += 1;
        }
        self.loaded.retain(|path, _| keep.contains(path.as_str()));
        self.fresh.retain(|path, _| keep.contains(path.as_str()));
        if let Some(facts) = self.facts.as_mut() {
            let before = facts.len();
            facts.retain(|path, _| keep.contains(path.as_str()));
            if facts.len() != before {
                self.facts_dirty = true;
                self.changes += 1;
            }
        }
    }

    /// Elemzés párhuzamosan; a rekordok egyetlen írással a packbe (üres manifestnél új pack). Hibánál a sorrendben
    /// első hibás fájl hibája (mint a gráf nélküli úton). A szűkített tények és a `facts.bin`-keretük is az elemző
    /// szálon készülnek. `keep_full`: a teljes rekordok a memóriában maradnak-e (`loaded`); ha nem, a szálon
    /// felszabadulnak, amint a keretük elkészült — a hideg indexelés így nem tartja egyszerre minden fájl törzsét.
    fn analyze(&mut self, work: &[Work<'_>], analyzer: &Analyzer, keep_full: bool) -> Result<()> {
        if work.is_empty() {
            return Ok(());
        }
        let results: Vec<Result<Analyzed>> = work
            .par_iter()
            .map(|&(path, stamp)| {
                // a hívás-sorok az elemzett szövegből jönnek (a fájl nem olvasódik be másodszor)
                let (analysis, source) = analyzer.analyze_with_source(path)?;
                let graph = analysis.graph;
                let lines = graph.calls.iter().map(|call| call.line);
                let snippets = snippet::call_snippets_in(&source.text, lines);
                let key = path.to_string_lossy().into_owned();
                let facts = FileFacts { graph, snippets };
                let frame = codec::encode_record(&key, stamp, &facts)?;
                // ugyanaz a keret, amit a `save` kódolna (kulcs, bélyeg, szűkített tények)
                let slim = facts.slim();
                let slim_frame = codec::encode_record(&key, stamp, &slim).ok();
                Ok(Analyzed {
                    key,
                    stamp,
                    full: keep_full.then_some(facts),
                    frame,
                    slim,
                    slim_frame,
                })
            })
            .collect();
        let done = results.into_iter().collect::<Result<Vec<Analyzed>>>()?;
        self.stats.analyzed += done.len();
        let places = {
            let frames: Vec<&[u8]> = done.iter().map(|item| item.frame.as_slice()).collect();
            let pack = self.dir.join(PACK_FILE);
            // a kiírás hibája nem állítja meg a lekérdezést (a fájl legközelebb újraelemződik)
            if self.tracked.is_empty() {
                codec::write_pack(&pack, &frames).ok()
            } else {
                codec::append_pack(&pack, &frames).ok()
            }
        };
        for (at, item) in done.into_iter().enumerate() {
            let Analyzed {
                key,
                stamp,
                full,
                slim,
                slim_frame,
                ..
            } = item;
            match places.as_ref().and_then(|places| places.get(at)) {
                Some(&(offset, len)) => {
                    self.tracked
                        .insert(key.clone(), Tracked { stamp, offset, len });
                }
                None => {
                    self.tracked.remove(&key);
                }
            }
            let entry = FactEntry {
                stamp,
                facts: slim,
                frame: slim_frame,
            };
            match self.facts.as_mut() {
                Some(entries) => {
                    entries.insert(key.clone(), entry);
                    self.fresh.remove(&key);
                    self.facts_dirty = true;
                }
                None => {
                    self.fresh.insert(key.clone(), entry);
                }
            }
            self.manifest_dirty = true;
            self.changes += 1;
            match full {
                Some(facts) => {
                    self.loaded.insert(key, facts);
                }
                // a korábban betöltött (régi) teljes rekord sem maradhat
                None => {
                    self.loaded.remove(&key);
                }
            }
        }
        Ok(())
    }

    /// A megadott fájlok teljes rekordjai a memóriába: a packből egyetlen megnyitással, párhuzamos dekódolással; a
    /// sérült / hiányzó rekord fájlja újraelemződik. A `refresh` után hívandó.
    pub(crate) fn load_full(&mut self, files: &[PathBuf], analyzer: &Analyzer) -> Result<()> {
        let want: Vec<(&Path, String)> = files
            .iter()
            .map(|file| (file.as_path(), file.to_string_lossy().into_owned()))
            .filter(|(_, key)| !self.loaded.contains_key(key))
            .collect();
        if want.is_empty() {
            return Ok(());
        }
        let places: Vec<Option<(u64, u32)>> = want
            .iter()
            .map(|(_, key)| {
                self.tracked
                    .get(key)
                    .filter(|tracked| tracked.len > 0)
                    .map(|tracked| (tracked.offset, tracked.len))
            })
            .collect();
        let ask: Vec<(u64, u32)> = places.iter().flatten().copied().collect();
        let fetched = if ask.is_empty() {
            Vec::new()
        } else {
            self.stats.files_opened += 1;
            self.stats.records_read += ask.len();
            codec::read_pack(&self.dir.join(PACK_FILE), &ask)
        };
        let mut read = fetched.into_iter();
        let frames: Vec<Option<Vec<u8>>> = places
            .iter()
            .map(|place| place.and_then(|_| read.next().flatten()))
            .collect();
        let decoded: Vec<Option<FileFacts>> = {
            let tracked = &self.tracked;
            frames
                .par_iter()
                .zip(want.par_iter())
                .map(|(frame, (_, key))| {
                    let (path, stamp, facts) = codec::decode_record(frame.as_deref()?)?;
                    let expected = tracked.get(key)?.stamp;
                    (path == *key && stamp == expected).then_some(facts)
                })
                .collect()
        };
        let mut broken: Vec<Work<'_>> = Vec::new();
        for ((path, key), facts) in want.into_iter().zip(decoded) {
            match facts {
                Some(facts) => {
                    self.loaded.insert(key, facts);
                }
                None => broken.push((path, FileStamp::of(path))),
            }
        }
        // a hívó a teljes rekordokat kéri: ezek a memóriában maradnak
        self.analyze(&broken, analyzer, true)
    }

    /// A megadott fájlok szűkített tényei naprakészen: a `facts.bin`-ből (egyetlen olvasás, párhuzamos dekódolás);
    /// a hiányzó / elavult fájloké a teljes rekordjukból (csak ezekhez kell a pack). A `refresh` után hívandó.
    pub(crate) fn load_facts(&mut self, files: &[PathBuf], analyzer: &Analyzer) -> Result<()> {
        let _timing = crate::timing::span("load_facts");
        if self.facts.is_none() {
            self.facts = Some(self.read_facts());
        }
        let stale: Vec<PathBuf> = {
            let entries = self.facts.as_ref();
            files
                .iter()
                .filter(|file| {
                    let key = file.to_string_lossy();
                    let stored = entries.and_then(|entries| entries.get(key.as_ref()));
                    let current = self.tracked.get(key.as_ref()).map(|tracked| tracked.stamp);
                    stored.is_none_or(|entry| Some(entry.stamp) != current)
                })
                .cloned()
                .collect()
        };
        if stale.is_empty() {
            return Ok(());
        }
        // a most elemzett fájlok szűkített tényei készen vannak (`fresh`): csak a többihez kell a teljes rekord
        let need: Vec<PathBuf> = stale
            .iter()
            .filter(|path| !self.fresh.contains_key(path.to_string_lossy().as_ref()))
            .cloned()
            .collect();
        let borrowed: HashSet<String> = need
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .filter(|key| !self.loaded.contains_key(key))
            .collect();
        self.load_full(&need, analyzer)?;
        let mut entries = self.facts.take().unwrap_or_default();
        for path in &stale {
            let key = path.to_string_lossy().into_owned();
            let stamp = self
                .tracked
                .get(&key)
                .map(|tracked| tracked.stamp)
                .unwrap_or_default();
            let entry = match self.fresh.remove(&key) {
                Some(mut entry) => {
                    // a keret a bélyeget is hordozza: eltérő bélyegnél (a pack-írás nem sikerült) újrakódolandó
                    if entry.stamp != stamp {
                        entry.stamp = stamp;
                        entry.frame = None;
                    }
                    entry
                }
                None => {
                    let Some(facts) = self.loaded.get(&key) else {
                        continue;
                    };
                    FactEntry {
                        stamp,
                        facts: facts.slim(),
                        frame: None,
                    }
                }
            };
            entries.insert(key, entry);
        }
        // a csak a tényekhez betöltött teljes rekordok nem maradnak a memóriában
        self.loaded.retain(|key, _| !borrowed.contains(key));
        self.facts = Some(entries);
        self.facts_dirty = true;
        Ok(())
    }

    /// A `facts.bin` beolvasása (egyetlen olvasás, a keretek párhuzamos dekódolása); a sérült keret kimarad.
    fn read_facts(&mut self) -> HashMap<String, FactEntry> {
        self.stats.files_opened += 1;
        codec::read_facts(&self.dir.join(FACTS_FILE))
            .into_par_iter()
            .filter_map(|frame| {
                let (path, stamp, facts) = codec::decode_record(&frame)?;
                Some((
                    path,
                    FactEntry {
                        stamp,
                        facts,
                        frame: Some(frame),
                    },
                ))
            })
            .collect()
    }

    /// A fájl teljes gráfja (a `load_full` után; az út a bejárás / lekérdezés alakjában).
    pub(crate) fn graph(&self, path: &str) -> Option<&FileGraph> {
        self.loaded.get(path).map(|facts| &facts.graph)
    }

    /// A fájl szűkített gráfja (a `load_facts` után) — a teljes hatókörű lekérdezések sorai.
    pub(crate) fn slim_graph(&self, path: &str) -> Option<&FileGraph> {
        self.facts
            .as_ref()?
            .get(path)
            .map(|entry| &entry.facts.graph)
    }

    /// A fájl hívás-sorai tömörítve (`(sor, kód)`), a `SourceLines::remember`-hez.
    pub(crate) fn snippets(&self, path: &str) -> Option<&[(u32, String)]> {
        self.facts_of(path).map(|facts| facts.snippets.as_slice())
    }

    fn facts_of(&self, path: &str) -> Option<&FileFacts> {
        self.loaded
            .get(path)
            .or_else(|| self.facts.as_ref()?.get(path).map(|entry| &entry.facts))
            // a most elemzett, a `facts.bin`-be még át nem vett fájl
            .or_else(|| self.fresh.get(path).map(|entry| &entry.facts))
    }

    /// Van-e a metódusnak dinamikus (`dynamic_call`) hívása a tárolt tényekben.
    pub(crate) fn has_dynamic_call(&self, file: &str, container: Option<&str>, name: &str) -> bool {
        self.facts_of(file).is_some_and(|facts| {
            facts.graph.calls.iter().any(|call| {
                call.is_dynamic()
                    && call.container.as_deref() == container
                    && call.caller.as_deref().unwrap_or("__top__") == name
            })
        })
    }

    /// Szimbólum-keresés: egy metódus / függvény sortartománya (az első egyező definíció).
    pub(crate) fn method_range(
        &self,
        file: &str,
        container: Option<&str>,
        name: &str,
    ) -> Option<(u32, u32)> {
        self.facts_of(file)?
            .graph
            .methods
            .iter()
            .find(|method| method.container.as_deref() == container && method.name == name)
            .map(|method| (method.line, method.end_line.unwrap_or(method.line)))
    }

    /// A bejárás sorrendjének (`order`) szűkített tényei naprakészen; a már nem követett fájloké kikerül.
    fn sync_facts(&mut self, analyzer: &Analyzer) -> Result<()> {
        let files: Vec<PathBuf> = self.order.iter().map(PathBuf::from).collect();
        self.load_facts(&files, analyzer)?;
        if let Some(entries) = self.facts.as_mut() {
            let keep: HashSet<&str> = self.order.iter().map(String::as_str).collect();
            let before = entries.len();
            entries.retain(|path, _| keep.contains(path.as_str()));
            if entries.len() != before {
                self.facts_dirty = true;
            }
        }
        Ok(())
    }

    /// A hívó-index naprakészre hozása (a teljes `refresh` után) a `facts.bin`-ből. Ha semmi sem változott az utolsó
    /// építés óta, a régi marad — a folyamatban élő gráf (pl. az MCP-szerveré) így kérésenként csak a változást fizeti.
    pub(crate) fn ensure_callers(&mut self, analyzer: &Analyzer) -> Result<()> {
        if self.callers_at == Some(self.changes) {
            return Ok(());
        }
        let _timing = crate::timing::span("ensure_callers");
        self.sync_facts(analyzer)?;
        let built = {
            let entries = self.facts.as_ref();
            CallerIndex::build(self.order.iter().filter_map(|path| {
                let entry = entries?.get(path)?;
                Some((path.as_str(), &entry.facts.graph))
            }))
        };
        self.callers = built;
        // a tények betöltése közben újraelemzett (sérült rekordú) fájl is növelhette a számlálót
        self.callers_at = Some(self.changes);
        Ok(())
    }

    /// A hívásgráf bemenetének ujjlenyomata (az oldalfájl generációja): a fájlok útja a bejárás sorrendjében és a
    /// szűkített tényeik bélyege. Azonos érték ⇒ ugyanaz a build ugyanazt a gráfot építené.
    fn generation(&self) -> u64 {
        let mut hash = persist::Fingerprint::new();
        let entries = self.facts.as_ref();
        for path in &self.order {
            hash.text(path);
            match entries.and_then(|entries| entries.get(path)) {
                Some(entry) => {
                    hash.number(1);
                    hash.number(entry.stamp.mtime);
                    hash.number(entry.stamp.size);
                    hash.number(entry.stamp.ctime);
                }
                None => hash.number(0),
            }
        }
        hash.finish()
    }

    /// A teljes projekt előre-irányú hívásgráfja (a teljes `refresh` után). Az első híváskor az oldalfájlból
    /// (`calls.bin`) jön, ha annak generációja a mostani tényeké; különben a `facts.bin` tényeiből épül, és kiíródik
    /// (a kiírás hibája — írásvédett tároló, túl nagy gráf — nem hiba: legközelebb újra épül). A hívó-indexet nem
    /// építi. A folyamatban változatlan tényeknél a már meglévő gráf marad. A mutex-et nem veszi föl: csak a
    /// `&mut self` gráfot használja.
    pub(crate) fn call_graph(&mut self, analyzer: &Analyzer) -> Result<&crate::algo::CallGraph> {
        if self.algo.is_none() || self.algo_at != Some(self.changes) {
            self.sync_facts(analyzer)?;
            let _timing = crate::timing::span("call_graph");
            let generation = self.generation();
            let side = self.dir.join(CALLS_FILE);
            // az előre-olvasott oldalfájl (ha indult ilyen), különben most olvassuk
            let stored = match self.prefetch.take() {
                Some(reader) => reader
                    .join()
                    .ok()
                    .flatten()
                    .filter(|(found, _)| *found == generation)
                    .map(|(_, graph)| graph),
                None => persist::read::<crate::algo::CallGraph>(&side, generation),
            };
            let graph = match stored {
                Some(stored) => stored,
                None => {
                    let built = {
                        let entries = self.facts.as_ref();
                        crate::algo::CallGraph::build(self.order.iter().filter_map(|path| {
                            let entry = entries?.get(path)?;
                            Some((path.as_str(), &entry.facts.graph))
                        }))
                    };
                    self.stats.graph_builds += 1;
                    crate::timing::count("call_graph_built", built.len());
                    persist::write(&side, generation, &built);
                    built
                }
            };
            self.algo = Some(graph);
            self.algo_at = Some(self.changes);
            // a régi gráfból számolt eredmények a gráffal együtt évülnek el
            self.derived = crate::algo::project::Derived::default();
        }
        // itt már mindig van gráf: a lezárás nem fut
        Ok(self
            .algo
            .get_or_insert_with(|| crate::algo::CallGraph::build(std::iter::empty())))
    }

    /// Az oldalfájl (`calls.bin`) olvasásának és kibontásának indítása egy háttérszálon, hogy a tények betöltésével
    /// párhuzamosan fusson; a `call_graph` veszi át, és csak egyező generációnál használja. Ha a gráf már megvan
    /// (hosszan futó folyamat) vagy az olvasás már fut, semmit sem tesz; ha a szál nem indítható, a `call_graph`
    /// maga olvas.
    pub(crate) fn prefetch_call_graph(&mut self) {
        if self.algo.is_some() || self.prefetch.is_some() {
            return;
        }
        let side = self.dir.join(CALLS_FILE);
        self.prefetch = std::thread::Builder::new()
            .name("callgraph-calls".to_owned())
            .spawn(move || persist::read_any::<crate::algo::CallGraph>(&side))
            .ok();
    }

    /// A hívásgráfból számolt, a gráf élettartamára megjegyzett eredmények (a `call_graph` után).
    pub(crate) fn derived(&self) -> &crate::algo::project::Derived {
        &self.derived
    }

    /// Az utoljára épített hívásgráf (a `call_graph` hívás után; `&self`-ből olvasható, a fájl-gráfok mellett).
    pub(crate) fn built_call_graph(&self) -> Option<&crate::algo::CallGraph> {
        self.algo.as_ref()
    }

    /// A fájlok szűkített gráfjai a bejárás sorrendjében (az `ensure_callers` / `call_graph` után).
    pub(crate) fn slim_graphs(&self) -> impl Iterator<Item = (&str, &FileGraph)> {
        self.order
            .iter()
            .filter_map(|path| Some((path.as_str(), self.slim_graph(path)?)))
    }

    /// A teljes projekt fordított hívó-indexe (az `ensure_callers` után naprakész).
    pub(crate) fn caller_index(&self) -> &CallerIndex {
        &self.callers
    }

    /// Kiírás, ha változott valami: ha a packben a holt terület a felénél több, előbb tömörítés (a pack
    /// újraírása); utána a manifest és a `facts.bin` — mind atomikusan.
    pub(crate) fn save(&mut self) -> Result<()> {
        let _timing = crate::timing::span("save");
        if self.manifest_dirty {
            self.compact_if_needed();
            let mut entries: Vec<ManifestEntry> = self
                .tracked
                .iter()
                .map(|(path, tracked)| ManifestEntry {
                    path: path.clone(),
                    mtime: tracked.stamp.mtime,
                    size: tracked.stamp.size,
                    ctime: tracked.stamp.ctime,
                    offset: tracked.offset,
                    len: tracked.len,
                })
                .collect();
            entries.sort_by(|a, b| a.path.cmp(&b.path));
            codec::write_manifest(&self.dir.join(MANIFEST_FILE), &entries)?;
            self.manifest_dirty = false;
        }
        if self.facts_dirty
            && let Some(entries) = self.facts.as_mut()
        {
            entries.par_iter_mut().for_each(|(path, entry)| {
                if entry.frame.is_none() {
                    entry.frame = codec::encode_record(path, entry.stamp, &entry.facts).ok();
                }
            });
            let mut frames: Vec<(&String, &[u8])> = entries
                .iter()
                .filter_map(|(path, entry)| Some((path, entry.frame.as_deref()?)))
                .collect();
            frames.sort_by(|a, b| a.0.cmp(b.0));
            let frames: Vec<&[u8]> = frames.into_iter().map(|(_, frame)| frame).collect();
            codec::write_facts(&self.dir.join(FACTS_FILE), &frames)?;
            self.facts_dirty = false;
        }
        Ok(())
    }

    /// A pack újraírása csak az élő rekordokkal, ha a holt terület (felülírt / törölt fájlok régi rekordjai) a pack
    /// felénél több. Hibánál a régi pack marad (a holt terület nem baj).
    fn compact_if_needed(&mut self) {
        let pack = self.dir.join(PACK_FILE);
        let size = codec::pack_len(&pack);
        let live: u64 = self
            .tracked
            .values()
            .filter(|tracked| tracked.len > 0)
            .map(|tracked| u64::from(tracked.len) + 4)
            .sum();
        if size < COMPACT_MIN || live.saturating_mul(2) >= size {
            return;
        }
        let mut keys: Vec<(String, (u64, u32))> = self
            .tracked
            .iter()
            .filter(|(_, tracked)| tracked.len > 0)
            .map(|(path, tracked)| (path.clone(), (tracked.offset, tracked.len)))
            .collect();
        keys.sort_by_key(|(_, place)| place.0);
        let places: Vec<(u64, u32)> = keys.iter().map(|(_, place)| *place).collect();
        let frames = codec::read_pack(&pack, &places);
        let kept: Vec<(&String, &[u8])> = keys
            .iter()
            .zip(&frames)
            .filter_map(|((path, _), frame)| Some((path, frame.as_deref()?)))
            .collect();
        let bytes: Vec<&[u8]> = kept.iter().map(|(_, frame)| *frame).collect();
        let Ok(written) = codec::write_pack(&pack, &bytes) else {
            return;
        };
        let moved: HashMap<&str, (u64, u32)> = kept
            .iter()
            .map(|(path, _)| path.as_str())
            .zip(written)
            .collect();
        for (path, tracked) in &mut self.tracked {
            match moved.get(path.as_str()) {
                Some(&(offset, len)) => {
                    tracked.offset = offset;
                    tracked.len = len;
                }
                None => tracked.len = 0,
            }
        }
    }
}
