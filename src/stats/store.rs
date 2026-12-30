//! A helyi napi összesítő: `<skill>/stats/YYYY-MM.json` (nap → parancs → számlálók és sávok). Kicsi JSON,
//! olvasás-módosítás-írás atomikus átnevezéssel (ideiglenes fájl + `rename`); minden hibát elnyel, a parancsot soha
//! nem lassítja érdemben és nem rontja el. Két párhuzamos folyamat elveszíthet egy-egy növelést (az utolsó írás
//! nyer) — ez elfogadott; folyamaton belül (MCP-szerver, párhuzamos eszköz-hívások) egy zár sorba rendezi az írást.
//! Legfeljebb ~90 nap marad meg: egy új hónap első írásakor a régebbi havi fájlok törlődnek.
//!
//! Naponként a parancsok mellett az átmenet-élek (`edges`: melyik parancs után melyik jött, a viszony és a szünet
//! sávja; `session.rs`) és a lezárt munkamenetek sávjai (`sessions`) is itt vannak — ezek is csak rögzített nevek
//! és sávok; az `uses` pedig hogy a következő hívás célja benne volt-e az előző kimenetben (csak sávok,
//! `reuse.rs`). Egy mért hívás (`record_call`) a munkamenet-állapotot (`session.json`) és a helyi eseménynaplót
//! (`events/`) is lépteti, ugyanazon zár alatt.
//!
//! A `local` (nap → `detail::LocalDay`: a hívások változata, a felhasználói hibák fajtája, a `locate` utáni „egyik
//! sem” esetek kategóriája) CSAK a helyi riporté: a beküldés (`telemetry::payload`) nem olvassa.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::buckets::{InputBucket, LatencyBucket, RankBucket, SizeBucket};
use super::day::Day;
use super::detail::{LocalDay, LocateMiss};
use super::event::{Client, CommandKind, ErrorKind, Event, Outcome};
use super::events::{EVENTS_DIR, EventLine, append as append_event, rfc3339_ms};
use super::measure::DayMeasure;
use super::reuse::{self, use_key};
use super::session::{SESSION_FILE, SessionState, Sessions, Visit, add_edge, rep_band};
use super::target::Call;

/// Ennyi napnál régebbi adat nem marad meg.
pub(crate) const RETENTION_DAYS: u32 = 90;

/// Az egyszeri „helyi számlálás” tájékoztatás jelzőfájlja a stats-mappában.
pub(crate) const NOTICE_MARKER: &str = "notice-shown";

/// A havi fájl formátum-verziója.
const FORMAT: u32 = 1;

/// A folyamaton belüli írások sorba rendezése.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Egy parancs számlálói egy napra (vagy összegezve egy időszakra). A tömbök a sávok sorrendjében
/// (`LatencyBucket::LABELS`, `SizeBucket::LABELS`; a `hits`: 1., 2–5., 6+., nem volt a listán).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Counters {
    pub(crate) calls: u64,
    pub(crate) clients: BTreeMap<Client, u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) errors: BTreeMap<ErrorKind, u64>,
    pub(crate) latency: [u64; LatencyBucket::COUNT],
    pub(crate) size: [u64; SizeBucket::COUNT],
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) truncated: u64,
    /// Csak a `locate`-nél: a következő megnyitott fájl helye a rangsorban.
    #[serde(skip_serializing_if = "all_zero")]
    pub(crate) hits: [u64; RankBucket::COUNT],
    /// Hányszor kapott javaslat-sort (`next`) ennek a parancsnak az eredménye.
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) next_shown: u64,
    /// Hányszor futtatták egy javaslatát (`next rN k`).
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) next_used: u64,
    /// A célfájl méretének sávjai (`InputBucket::LABELS`; fájl-cél nélküli hívás nem számít).
    #[serde(skip_serializing_if = "all_zero")]
    pub(crate) in_size: [u64; InputBucket::COUNT],
    /// A célfájl nyelve (rögzített lista, `target::language`) → hívások.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) lang: BTreeMap<String, u64>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn all_zero<const N: usize>(values: &[u64; N]) -> bool {
    values.iter().all(|n| *n == 0)
}

impl Counters {
    /// Egy hívás hozzáadása.
    pub(crate) fn add_event(&mut self, event: &Event) {
        self.calls += 1;
        *self.clients.entry(event.client).or_default() += 1;
        if let Outcome::Error(kind) = event.outcome {
            *self.errors.entry(kind).or_default() += 1;
        }
        self.latency[event.latency.index()] += 1;
        self.size[event.size.index()] += 1;
        if event.truncated {
            self.truncated += 1;
        }
    }

    /// A hívás céljának nyelve és mérete (csak fájl-célnál).
    pub(crate) fn add_target(&mut self, lang: Option<&str>, input: Option<InputBucket>) {
        if let Some(lang) = lang {
            *self.lang.entry(lang.to_owned()).or_default() += 1;
        }
        if let Some(input) = input {
            self.in_size[input.index()] += 1;
        }
    }

    /// Egy másik számláló hozzáadása (napok összegzése).
    pub(crate) fn merge(&mut self, other: &Self) {
        self.calls += other.calls;
        for (client, n) in &other.clients {
            *self.clients.entry(*client).or_default() += n;
        }
        for (kind, n) in &other.errors {
            *self.errors.entry(*kind).or_default() += n;
        }
        add_arrays(&mut self.latency, &other.latency);
        add_arrays(&mut self.size, &other.size);
        self.truncated += other.truncated;
        add_arrays(&mut self.hits, &other.hits);
        self.next_shown += other.next_shown;
        self.next_used += other.next_used;
        add_arrays(&mut self.in_size, &other.in_size);
        for (lang, n) in &other.lang {
            *self.lang.entry(lang.clone()).or_default() += n;
        }
    }

    /// A hibák száma.
    pub(crate) fn error_count(&self) -> u64 {
        self.errors.values().sum()
    }

    /// A felhasználói hibák (használat, nincs meg, nem támogatott): számolva, de az `errors.jsonl`-be nem kerülnek.
    pub(crate) fn user_error_count(&self) -> u64 {
        self.errors
            .iter()
            .filter(|(kind, _)| kind.is_user_error())
            .map(|(_, n)| n)
            .sum()
    }

    /// A belső hibák (I/O, egyéb): ezek az `errors.jsonl`-ben is ott vannak.
    pub(crate) fn internal_error_count(&self) -> u64 {
        self.error_count() - self.user_error_count()
    }
}

fn add_arrays<const N: usize>(into: &mut [u64; N], from: &[u64; N]) {
    for (a, b) in into.iter_mut().zip(from) {
        *a += b;
    }
}

/// Egy havi fájl: nap → parancs → számlálók.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct MonthFile {
    pub(crate) v: u32,
    pub(crate) days: BTreeMap<Day, BTreeMap<CommandKind, Counters>>,
    /// Nap → átmenet-él kulcsa (`{előző}[!]>{ez}|{rel}|{szünet}`, `session.rs`) → darab; legfeljebb 500 kulcs
    /// naponként, a többi `other`. A régebbi (v0.9.4-es) fájlokban nincs: üres.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) edges: BTreeMap<Day, BTreeMap<String, u64>>,
    /// Nap → a lezárt munkamenetek sávjai (az utolsó hívásuk napjára számítva).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) sessions: BTreeMap<Day, Sessions>,
    /// Nap → az előző kimenet újrahasznosításának kulcsa (`{előző}[!]>{ez}|f:{sáv}|s:{sáv}`, `reuse.rs`) → darab; a
    /// munkamenet első hívása nem számít; legfeljebb 500 kulcs naponként, a többi `other`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) uses: BTreeMap<Day, BTreeMap<String, u64>>,
    /// Nap → a csak helyi részletek (`detail.rs`); SOHA nem megy el.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) local: BTreeMap<Day, LocalDay>,
    /// Nap → a 3-as sémájú alap-csomag számlálói (`measure.rs`): üres eredmények, kapcsoló-nevek, méret- és
    /// hely-rekeszek. Csak nevek és darabszámok.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) measure: BTreeMap<Day, DayMeasure>,
}

impl Default for MonthFile {
    fn default() -> Self {
        Self {
            v: FORMAT,
            days: BTreeMap::new(),
            edges: BTreeMap::new(),
            sessions: BTreeMap::new(),
            uses: BTreeMap::new(),
            local: BTreeMap::new(),
            measure: BTreeMap::new(),
        }
    }
}

impl MonthFile {
    /// Betöltés; hiányzó vagy sérült fájlnál üres.
    pub(crate) fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// A szöveg-alak (tömör JSON, sorvégi újsorral).
    pub(crate) fn to_json(&self) -> String {
        let mut text = serde_json::to_string(self).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Egy nap egy parancsának számlálói (létrehozza, ha nincs).
    pub(crate) fn counters(&mut self, day: Day, command: CommandKind) -> &mut Counters {
        self.days
            .entry(day)
            .or_default()
            .entry(command)
            .or_default()
    }
}

/// Összesítés egy időszakra, parancsonként.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) commands: BTreeMap<CommandKind, Counters>,
    /// A csak helyi részletek összege.
    pub(crate) local: LocalDay,
}

impl Totals {
    /// Az összes hívás.
    pub(crate) fn calls(&self) -> u64 {
        self.commands.values().map(|c| c.calls).sum()
    }

    /// A hívások egy klienstől.
    pub(crate) fn client_calls(&self, client: Client) -> u64 {
        self.commands
            .values()
            .filter_map(|c| c.clients.get(&client))
            .sum()
    }
}

/// A napi összesítők mappája (`<skill>/stats`, vagy a `CALLGRAPH_STATS_DIR`).
#[derive(Debug, Clone)]
pub(crate) struct StatsStore {
    dir: PathBuf,
}

impl StatsStore {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    fn month_file(&self, day: Day) -> PathBuf {
        self.dir.join(format!("{}.json", day.month_key()))
    }

    /// Csak a napi számlálók egy hívásra az adott napra (munkamenet és eseménynapló nélkül; a tesztek
    /// adat-feltöltése). Minden hibát elnyel.
    #[cfg(test)]
    pub(crate) fn record(&self, day: Day, event: &Event) {
        self.update(day, |file| {
            file.counters(day, event.command).add_event(event);
        });
    }

    /// Egy `locate`-rangsor-találat rögzítése az adott napra, és ha nem az első 5 közé esett, a helyi kategóriája;
    /// minden hibát elnyel.
    pub(crate) fn record_hit(&self, day: Day, hit: RankBucket, miss: Option<LocateMiss>) {
        self.update(day, |file| {
            file.counters(day, CommandKind::Locate).hits[hit.index()] += 1;
            if let Some(miss) = miss {
                *file
                    .local
                    .entry(day)
                    .or_default()
                    .locate_miss
                    .entry(miss)
                    .or_default() += 1;
            }
        });
    }

    /// Az egyszeri tájékoztatás jelzőfájlja: `true`, ha most jött létre (akkor kell kiírni a tájékoztatást),
    /// `false`, ha már volt, vagy nem hozható létre (ilyenkor sem írunk ki semmit, hogy ne ismétlődjön).
    pub(crate) fn claim_notice(&self) -> bool {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return false;
        }
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.dir.join(NOTICE_MARKER))
            .is_ok()
    }

    /// Egy javaslat-sor (`used: false`) vagy egy elfogadott javaslat (`used: true`) rögzítése.
    pub(crate) fn record_next(&self, day: Day, command: CommandKind, used: bool) {
        self.update(day, |file| {
            let counters = file.counters(day, command);
            if used {
                counters.next_used += 1;
            } else {
                counters.next_shown += 1;
            }
        });
    }

    /// Egy mért hívás: a napi számlálók (a cél nyelvével és méretével), a munkamenet léptetése (`session.json`), az
    /// átmenet-él, egy lezárult előző munkamenet sávjai és vég-éle, és egy sor a helyi eseménynaplóba. Minden
    /// hibát elnyel.
    pub(crate) fn record_call(&self, call: &Call) {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let day = Day::from_secs(call.end_ms / 1000);
        // a Claude Code-hookok (minden Grep / Read / Bash előtt) csak számolódnak: a munkamenetet, a parancs-sorrendet
        // és az eseménynaplót nem léptetik (különben minden él `…>hook` lenne)
        if call.event.command == CommandKind::Hook {
            self.update_locked(day, true, |file| add_counts(file, day, call));
            return;
        }
        let start_ms = call.end_ms.saturating_sub(call.ms);
        let session_path = self.dir.join(SESSION_FILE);
        let mut state = SessionState::load(&session_path);
        let key = state.key_bytes();
        let error = match call.event.outcome {
            Outcome::Ok => None,
            Outcome::Error(kind) => Some(kind),
        };
        // egy nem létező cél nem viszony-alap: se ez a hívás, se a következő ne kapjon tőle `other_project`-et
        let keys = call
            .target
            .as_ref()
            .filter(|_| error != Some(ErrorKind::NotFound))
            .map(|t| t.keys(&key));
        let step = state.advance(Visit {
            start_ms,
            end_ms: call.end_ms,
            day,
            command: call.event.command,
            failed: error.is_some(),
            keys,
        });
        // az előző kimenet elemeivel való összevetés, mielőtt ennek a hívásnak az elemei a helyére kerülnek
        // a használt elem helye: még az előző kimenet elemei vannak az állapotban
        let rank = (state.has_out && call.event.client != Client::Hook)
            .then(|| reuse::file_position(&key, &state.out_files, call.target.as_ref()))
            .flatten();
        let uses = reuse::step(&mut state, &key, call);
        let _ = write_atomic(&session_path, &state.to_json());
        let use_edge = step
            .from
            .as_deref()
            .filter(|_| call.event.client != Client::Hook)
            .map(|from| use_key(from, call.event.command, uses));
        let target = call.target.as_ref();
        append_event(
            &self.dir,
            day,
            &EventLine {
                t0: rfc3339_ms(start_ms),
                ms: call.ms,
                cmd: call.event.command,
                via: call.event.client,
                ok: error.is_none(),
                err: error,
                lang: target.and_then(|t| t.lang).map(str::to_owned),
                input: target.and_then(|t| t.input).map(|b| b.label().to_owned()),
                out: call.event.size.label().to_owned(),
                rel: step.rel,
                rep: step.rep.map(|n| rep_band(n).to_owned()),
                sess: step.sess,
                seq: step.seq,
                use_file: uses.file.name().to_owned(),
                use_sym: uses.sym.name().to_owned(),
            },
        );
        // a lezárult munkamenet az utolsó hívásának napjára számít (csak ha annak a hónapnak még van fájlja)
        if let Some(closed) = &step.closed {
            let same_month = closed.day.month_start() == day.month_start();
            self.update_locked(closed.day, same_month, |file| {
                add_edge(
                    file.edges.entry(closed.day).or_default(),
                    &closed.end_edge(),
                );
                file.sessions.entry(closed.day).or_default().add(closed);
            });
        }
        self.update_locked(day, true, |file| {
            add_counts(file, day, call);
            add_edge(file.edges.entry(day).or_default(), &step.edge);
            if let Some(key) = &use_edge {
                add_edge(file.uses.entry(day).or_default(), key);
            }
            if let Some(position) = rank {
                file.measure.entry(day).or_default().add_rank(position);
            }
        });
    }

    /// Olvasás → módosítás → atomikus írás; egy új hónap első írásakor a lejárt hónapok törlése.
    fn update(&self, day: Day, change: impl FnOnce(&mut MonthFile)) {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        self.update_locked(day, true, change);
    }

    /// Mint az `update`, a zár már a hívónál; `create: false` = nem létező havi fájlt nem hoz létre.
    fn update_locked(&self, day: Day, create: bool, change: impl FnOnce(&mut MonthFile)) {
        let path = self.month_file(day);
        let new_month = !path.is_file();
        if new_month && (!create || std::fs::create_dir_all(&self.dir).is_err()) {
            return;
        }
        let mut file = MonthFile::load(&path);
        change(&mut file);
        let _ = write_atomic(&path, &file.to_json());
        if new_month {
            self.prune(day);
        }
    }

    /// A `today`-hez képest `RETENTION_DAYS`-nél régebbi hónapok fájljainak törlése.
    pub(crate) fn prune(&self, today: Day) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let names: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        for name in expired_months(&names, today) {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
    }

    /// `stats --clear`: a helyi használati adat törlése, és CSAK azé, amit ez a modul ír: a havi fájlok
    /// (`YYYY-MM.json`), a munkamenet-állapot (`session.json`), ezek félbemaradt `.tmp-<pid>` másolatai, és az
    /// eseménynapló napi fájljai. Minden más marad (`telemetry.json`, jelzőfájlok, zárfájl, idegen fájlok). Nem
    /// rekurzív, és csak közönséges fájlt töröl (symlinket nem követ és nem bánt). Visszaadja a törölt fájlok számát.
    pub(crate) fn clear(&self) -> std::io::Result<usize> {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut removed = remove_files(&self.dir, is_data_file)?;
        let events = self.dir.join(EVENTS_DIR);
        if std::fs::symlink_metadata(&events).is_ok_and(|m| m.is_dir()) {
            removed += remove_files(&events, is_event_file)?;
        }
        Ok(removed)
    }

    /// Egy nap parancsonkénti számlálói (üres, ha nincs adat).
    pub(crate) fn day_counters(&self, day: Day) -> BTreeMap<CommandKind, Counters> {
        MonthFile::load(&self.month_file(day))
            .days
            .remove(&day)
            .unwrap_or_default()
    }

    /// Egy nap átmenet-élei és lezárt munkamenetei (üres / `None`, ha nincs adat).
    pub(crate) fn day_flow(&self, day: Day) -> (BTreeMap<String, u64>, Option<Sessions>) {
        let mut file = MonthFile::load(&self.month_file(day));
        let edges = file.edges.remove(&day).unwrap_or_default();
        let sessions = file.sessions.remove(&day).filter(|s| !s.is_empty());
        (edges, sessions)
    }

    /// Egy nap újrahasznosítás-kulcsai (üres, ha nincs adat).
    pub(crate) fn day_uses(&self, day: Day) -> BTreeMap<String, u64> {
        MonthFile::load(&self.month_file(day))
            .uses
            .remove(&day)
            .unwrap_or_default()
    }

    /// Egy nap alap-csomag számlálói (üres, ha nincs adat).
    pub(crate) fn day_measure(&self, day: Day) -> DayMeasure {
        MonthFile::load(&self.month_file(day))
            .measure
            .remove(&day)
            .unwrap_or_default()
    }

    /// Az átmenet-élek összege a `from..=to` napokra.
    pub(crate) fn edge_totals(&self, from: Day, to: Day) -> BTreeMap<String, u64> {
        self.key_totals(from, to, |file| &file.edges)
    }

    /// Az újrahasznosítás-kulcsok összege a `from..=to` napokra.
    pub(crate) fn use_totals(&self, from: Day, to: Day) -> BTreeMap<String, u64> {
        self.key_totals(from, to, |file| &file.uses)
    }

    /// Egy napi kulcs → darab térkép összege a `from..=to` napokra.
    fn key_totals(
        &self,
        from: Day,
        to: Day,
        pick: impl Fn(&MonthFile) -> &BTreeMap<Day, BTreeMap<String, u64>>,
    ) -> BTreeMap<String, u64> {
        let mut totals = BTreeMap::new();
        let mut month = from.month_start();
        while month <= to {
            let file = MonthFile::load(&self.month_file(month));
            for edges in pick(&file).range(from..=to).map(|(_, edges)| edges) {
                for (key, n) in edges {
                    *totals.entry(key.clone()).or_default() += n;
                }
            }
            month = month.next_month_start();
        }
        totals
    }

    /// Az összesítés a `from..=to` napokra.
    pub(crate) fn totals(&self, from: Day, to: Day) -> Totals {
        let mut totals = Totals::default();
        let mut month = from.month_start();
        while month <= to {
            let file = MonthFile::load(&self.month_file(month));
            for commands in file.days.range(from..=to).map(|(_, commands)| commands) {
                for (command, counters) in commands {
                    totals.commands.entry(*command).or_default().merge(counters);
                }
            }
            for local in file.local.range(from..=to).map(|(_, local)| local) {
                totals.local.merge(local);
            }
            month = month.next_month_start();
        }
        totals
    }
}

/// Egy hívás napi számlálói (a cél nyelvével és méretével) és a csak helyi részletei (változat, felhasználói hiba).
fn add_counts(file: &mut MonthFile, day: Day, call: &Call) {
    let counters = file.counters(day, call.event.command);
    counters.add_event(&call.event);
    if let Some(target) = &call.target {
        counters.add_target(target.lang, target.input);
    }
    file.measure
        .entry(day)
        .or_default()
        .add(call.event.command, &call.detail);
    let local = file.local.entry(day).or_default();
    local.add_variant(
        call.event.command,
        call.detail.variant.as_deref(),
        call.event.size,
        call.event.truncated,
    );
    if let Some(kind) = call.detail.user_error {
        *local.user_errors.entry(kind).or_default() += 1;
    }
}

/// A mappa (nem rekurzív) azon közönséges fájljainak törlése, amelyek neve `ours`; nem létező mappa: 0.
fn remove_files(dir: &Path, ours: fn(&str) -> bool) -> std::io::Result<usize> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry?;
        // a `file_type` nem követi a symlinket
        if entry.file_name().to_str().is_some_and(ours) && entry.file_type()?.is_file() {
            std::fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// A stats-mappa saját adatfájlja: `YYYY-MM.json` vagy `session.json` (vagy ezek `.tmp-<pid>` másolata).
fn is_data_file(name: &str) -> bool {
    let name = match name.rsplit_once(".tmp-") {
        Some((base, pid)) if !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => name,
    };
    name == SESSION_FILE
        || name
            .strip_suffix(".json")
            .is_some_and(|m| Day::parse_month(m).is_some_and(|day| day.month_key() == m))
}

/// Az eseménynapló napi fájlja: `YYYY-MM-DD.jsonl`.
fn is_event_file(name: &str) -> bool {
    name.strip_suffix(".jsonl")
        .is_some_and(|d| Day::parse(d).is_some_and(|day| day.to_string() == d))
}

/// A lejárt havi fájlok nevei: `YYYY-MM.json`, amelynek az utolsó napja is régebbi `RETENTION_DAYS` napnál.
/// Más nevű fájlhoz nem nyúl.
pub(crate) fn expired_months(names: &[String], today: Day) -> Vec<String> {
    let cutoff = today.minus(RETENTION_DAYS);
    names
        .iter()
        .filter(|name| {
            name.strip_suffix(".json")
                .and_then(Day::parse_month)
                .is_some_and(|month| month.next_month_start() <= cutoff)
        })
        .cloned()
        .collect()
}

/// Írás ideiglenes fájlba, majd átnevezés (a párhuzamos olvasó nem lát félkész fájlt).
pub(crate) fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp-{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
