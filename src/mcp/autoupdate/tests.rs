//! Az MCP-frissítés tesztjei ideiglenes skill-mappában, hamis frissítővel / lekérdezéssel — hálózat és valódi
//! folyamat-indítás nélkül.

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::mcp::params::OutlineParams;
use crate::update::check::{NOTICE_REPEAT_SECS, STATE_FILE, Spawner};

const NOW: u64 = 1_800_000_000;
const DAY: u64 = crate::update::check::CHECK_INTERVAL_SECS;

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn temp_skill(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("callgraph-mcp-au-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn home(dir: &Path) -> SkillHome {
    SkillHome::new(
        dir.to_path_buf(),
        "/skill".into(),
        dir.join("projects.json"),
    )
}

fn on() -> CheckEnv {
    CheckEnv {
        setting: None,
        ci: false,
        in_skill: true,
    }
}

fn load(dir: &Path) -> CheckState {
    CheckState::load(&dir.join(STATE_FILE))
}

/// Hamis frissítő: megszámolja a hívásokat, és a megadott eredményt adja.
struct FakeUpdater {
    calls: Cell<u32>,
    result: Result<Option<(Version, PathBuf)>, String>,
}

impl FakeUpdater {
    fn new(result: Result<Option<(Version, PathBuf)>, String>) -> Self {
        Self {
            calls: Cell::new(0),
            result,
        }
    }
}

impl Updater for FakeUpdater {
    fn update(&self) -> Result<Option<(Version, PathBuf)>, String> {
        self.calls.set(self.calls.get() + 1);
        self.result.clone()
    }
}

fn auto(dir: &Path, env: CheckEnv, reexec: bool) -> AutoUpdate {
    AutoUpdate::new(&home(dir), env, reexec).with_current(v("0.1.0"))
}

#[test]
fn auto_update_runs_once_a_day_and_reports_the_install() {
    let dir = temp_skill("daily");
    let binary = dir.join("bin/linux-x86_64/callgraph");
    let updated = FakeUpdater::new(Ok(Some((v("0.2.0"), binary.clone()))));
    assert_eq!(
        auto(&dir, on(), false).run(NOW, &updated),
        Outcome::Updated {
            version: v("0.2.0"),
            binary
        }
    );
    assert_eq!(updated.calls.get(), 1);
    // a kísérlet ideje a frissítés előtt mentve: ugyanazon a napon nincs újabb próbálkozás
    assert_eq!(load(&dir).auto_update_at, Some(NOW));
    let again = FakeUpdater::new(Ok(None));
    assert_eq!(
        auto(&dir, on(), false).run(NOW + 60, &again),
        Outcome::Skipped
    );
    assert_eq!(again.calls.get(), 0);
    // egy nap múlva újra megnézi
    assert_eq!(
        auto(&dir, on(), false).run(NOW + DAY, &again),
        Outcome::UpToDate
    );
    assert_eq!(again.calls.get(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reexec_marker_prevents_a_loop() {
    let dir = temp_skill("reexec");
    let updater = FakeUpdater::new(Ok(Some((v("0.2.0"), dir.join("x")))));
    assert_eq!(auto(&dir, on(), true).run(NOW, &updater), Outcome::Skipped);
    assert_eq!(updater.calls.get(), 0);
    assert!(!dir.join(STATE_FILE).exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn opt_out_ci_and_dev_builds_touch_nothing() {
    let dir = temp_skill("optout");
    for env in [
        CheckEnv {
            setting: Some("0".into()),
            ..on()
        },
        CheckEnv { ci: true, ..on() },
        CheckEnv {
            in_skill: false,
            ..on()
        },
    ] {
        let updater = FakeUpdater::new(Ok(Some((v("0.2.0"), dir.join("x")))));
        assert_eq!(auto(&dir, env, false).run(NOW, &updater), Outcome::Skipped);
        assert_eq!(updater.calls.get(), 0);
        assert!(!dir.join(STATE_FILE).exists());
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn failure_continues_and_is_not_retried_the_same_day() {
    let dir = temp_skill("fail");
    // pl. eltérő SHA-256 (a `self-update` tesztjei mutatják, hogy ilyenkor semmi nem települ)
    let failing = FakeUpdater::new(Err("SHA-256 mismatch\nnothing was installed".into()));
    let outcome = auto(&dir, on(), false).run(NOW, &failing);
    let Outcome::Failed(message) = &outcome else {
        panic!("{outcome:?}");
    };
    let line = failed_line(&v("0.1.0"), message);
    assert_eq!(line.lines().count(), 1, "{line}");
    assert!(line.contains("0.1.0") && line.contains("nothing was installed"));
    // offline / rate limit: holnapig nem próbálja újra (nem lassít minden indítást)
    assert_eq!(
        auto(&dir, on(), false).run(NOW + 60, &failing),
        Outcome::Skipped
    );
    assert_eq!(failing.calls.get(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unwritable_state_means_no_attempt() {
    let dir = temp_skill("ro");
    // az állapotfájl helyén egy mappa: a mentés nem sikerül
    std::fs::create_dir_all(dir.join(STATE_FILE).join("x")).unwrap();
    let updater = FakeUpdater::new(Ok(None));
    let outcome = auto(&dir, on(), false).run(NOW, &updater);
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    assert_eq!(updater.calls.get(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

// --- értesítés ---------------------------------------------------------------------------------------------------

/// Hamis végrehajtó: minden hívásra ugyanazt a szöveget adja.
struct Echo;

impl QueryRunner for Echo {
    fn run(&self, _query: &ShowQuery) -> Result<String, String> {
        Ok("outline\n".into())
    }

    fn projects(&self) -> Result<String, String> {
        Ok("app\t/srv/app\n".into())
    }
}

/// Egy lekérdezés, amelyet a hamis végrehajtó nem is néz.
fn query() -> ShowQuery {
    ShowQuery::outline(OutlineParams {
        path: "a.php".into(),
        ..OutlineParams::default()
    })
    .unwrap()
}

/// Csak megszámolja a háttér-ellenőrzés indításait (valódi folyamat nélkül).
struct CountingSpawner(Arc<AtomicU32>);

impl Spawner for CountingSpawner {
    fn spawn(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Az MCP-értesítés a hamis indítóval és a megadott saját verzióval; a számláló a háttér-indításoké.
fn noticed(dir: &Path, env: CheckEnv, current: &str) -> (Arc<dyn QueryRunner>, Arc<AtomicU32>) {
    let spawned = Arc::new(AtomicU32::new(0));
    let check = UpdateCheck::new(
        &home(dir),
        env,
        Box::new(CountingSpawner(Arc::clone(&spawned))),
    )
    .with_current(v(current));
    (
        with_notice_from(Arc::new(Echo), check, Installed::default()),
        spawned,
    )
}

fn save(dir: &Path, state: &CheckState) {
    state.save(&dir.join(STATE_FILE)).unwrap();
}

#[test]
fn notice_rides_on_one_tool_result_then_repeats_after_four_hours() {
    let dir = temp_skill("notice");
    save(
        &dir,
        &CheckState {
            checked_at: now_secs(),
            latest: Some("0.2.0".into()),
            ..CheckState::default()
        },
    );
    let (runner, spawned) = noticed(&dir, on(), "0.1.0");

    let first = runner.run(&query()).unwrap();
    assert!(first.starts_with("outline\n"), "{first}");
    let notice = first.strip_prefix("outline\n").unwrap();
    assert_eq!(notice.lines().count(), 1, "{first}");
    assert!(
        notice.starts_with("ℹ callgraph 0.2.0 is available (you have 0.1.0) — tell the user"),
        "{notice}"
    );
    assert!(
        notice.contains("`bash /skill/callgraph.sh update`"),
        "{notice}"
    );
    // a többi eredmény változatlan (és egy új munkamenet sem szól 4 órán belül)
    assert_eq!(runner.run(&query()).unwrap(), "outline\n");
    assert_eq!(runner.projects().unwrap(), "app\t/srv/app\n");
    let (next, _) = noticed(&dir, on(), "0.1.0");
    assert_eq!(next.projects().unwrap(), "app\t/srv/app\n");
    // friss gyorsítótár: nincs háttér-ellenőrzés
    assert_eq!(spawned.load(Ordering::SeqCst), 0);

    // az MCP-csatorna rögzítve; a CLI-csatornát nem fogyasztja el
    let state = load(&dir);
    let mcp_at = state.notices["mcp"].at;
    assert_eq!(state.notices["mcp"].version, "0.2.0");
    assert!(!state.notices.contains_key("cli"));

    // 4 óra múlva (pl. egy napokig futó munkamenetben) újra szól
    let stale = CheckState {
        notices: [(
            "mcp".to_owned(),
            crate::update::check::Notified {
                at: mcp_at - NOTICE_REPEAT_SECS,
                version: "0.2.0".into(),
            },
        )]
        .into(),
        ..state
    };
    save(&dir, &stale);
    let again = runner.run(&query()).unwrap();
    assert!(again.contains("ℹ callgraph 0.2.0"), "{again}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn no_notice_when_up_to_date_or_disabled() {
    let dir = temp_skill("nonotice");
    let state = CheckState {
        checked_at: now_secs(),
        latest: Some("0.1.0".into()),
        ..CheckState::default()
    };
    save(&dir, &state);
    let (runner, _) = noticed(&dir, on(), "0.1.0");
    assert_eq!(runner.run(&query()).unwrap(), "outline\n");

    let newer = CheckState {
        latest: Some("0.2.0".into()),
        ..state
    };
    save(&dir, &newer);
    let off = CheckEnv {
        setting: Some("off".into()),
        ..on()
    };
    let (runner, spawned) = noticed(&dir, off, "0.1.0");
    assert_eq!(runner.run(&query()).unwrap(), "outline\n");
    assert_eq!(load(&dir), newer);
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stale_cache_starts_one_background_check_from_a_tool_call() {
    let dir = temp_skill("lookup");
    let old = now_secs() - DAY;
    save(
        &dir,
        &CheckState {
            checked_at: old,
            ..CheckState::default()
        },
    );
    let (runner, spawned) = noticed(&dir, on(), "0.1.0");
    assert_eq!(runner.run(&query()).unwrap(), "outline\n");
    assert_eq!(spawned.load(Ordering::SeqCst), 1);
    // a checked_at azonnal beírva: a következő hívás (és a párhuzamos munkamenetek) nem indítanak újat
    assert!(load(&dir).checked_at > old);
    assert_eq!(runner.run(&query()).unwrap(), "outline\n");
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    // a háttér-gyerek beírja az eredményt: a következő eszközhívás szól
    crate::update::check::record_latest(&home(&dir), now_secs(), Ok(Some(v("0.2.0"))));
    let line = runner.run(&query()).unwrap();
    assert!(line.contains("ℹ callgraph 0.2.0"), "{line}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn dev_build_hears_about_a_newer_dev_build() {
    let dir = temp_skill("devnotice");
    save(
        &dir,
        &CheckState {
            checked_at: now_secs(),
            latest: Some("1.5.1".into()),
            dev_latest: Some("1.6.0-dev.def5678".into()),
            ..CheckState::default()
        },
    );
    let (runner, _) = noticed(&dir, on(), "1.5.2-dev.abc1234");
    let text = runner.run(&query()).unwrap();
    assert!(
        text.contains(
            "ℹ callgraph dev 1.6.0-dev.def5678 is available (you have 1.5.2-dev.abc1234)"
        ) && text.trim_end().ends_with("update --dev`"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

// --- háttér-frissítés: az indulást nem tartja fel --------------------------------------------------------------

/// Lassú hamis frissítő: addig blokkol, amíg a teszt jelet nem küld (a szálba küldhető).
struct SlowUpdater(Mutex<std::sync::mpsc::Receiver<()>>);

impl Updater for SlowUpdater {
    fn update(&self) -> Result<Option<(Version, PathBuf)>, String> {
        let _ = self.0.lock().unwrap().recv();
        Ok(Some((v("0.2.0"), PathBuf::from("/skill/bin/callgraph"))))
    }
}

#[test]
fn startup_does_not_wait_for_the_updater_and_the_install_becomes_a_notice() {
    let dir = temp_skill("bg");
    let (release, gate) = std::sync::mpsc::channel();
    let slot = Installed::default();
    let started = std::time::Instant::now();
    let handle = spawn_update(
        auto(&dir, on(), false),
        Box::new(SlowUpdater(Mutex::new(gate))),
        Arc::clone(&slot),
    )
    .unwrap();
    // az indulás visszatért, a frissítő még blokkol: nincs értesítés
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(!handle.is_finished());
    assert!(slot.lock().unwrap().is_none());
    release.send(()).unwrap();
    handle.join().unwrap();
    // telepítés után: értesítő sor (nincs újraindítás), a következő eszköz-eredmény végén, egyszer
    let line = slot.lock().unwrap().clone().expect("notice line");
    assert!(
        line.contains("0.2.0") && line.contains("reconnect"),
        "{line}"
    );
    let off = CheckEnv {
        setting: Some("0".into()),
        ..on()
    };
    let check = UpdateCheck::new(&home(&dir), off, Box::new(CountingSpawner(Arc::default())));
    let runner = with_notice_from(Arc::new(Echo), check, slot);
    let first = runner.run(&query()).unwrap();
    assert!(
        first.starts_with("outline\n") && first.contains(&line),
        "{first}"
    );
    assert_eq!(runner.run(&query()).unwrap(), "outline\n");
    let _ = std::fs::remove_dir_all(dir);
}
