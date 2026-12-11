//! Az `UpdateCheck` tesztjei ideiglenes skill-mappában, számláló hamis indítóval — valódi folyamat nélkül.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

const NOW: u64 = 1_800_000_000;

/// Csak megszámolja az indításokat.
struct CountingSpawner(Arc<AtomicU32>);

impl Spawner for CountingSpawner {
    fn spawn(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn temp_skill(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("callgraph-check-{tag}-{}", std::process::id()));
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

fn check(dir: &Path, env: CheckEnv) -> (UpdateCheck, Arc<AtomicU32>) {
    let spawned = Arc::new(AtomicU32::new(0));
    let check = UpdateCheck::new(&home(dir), env, Box::new(CountingSpawner(spawned.clone())))
        .with_current(Version::parse("0.1.0").unwrap());
    (check, spawned)
}

fn on() -> CheckEnv {
    CheckEnv {
        setting: None,
        ci: false,
        in_skill: true,
    }
}

fn run(check: &UpdateCheck, now: u64, succeeded: bool) -> String {
    let mut out = Vec::new();
    check.after_command(now, succeeded, &mut out);
    String::from_utf8(out).unwrap()
}

#[test]
fn first_run_spawns_once_then_notices_once() {
    let dir = temp_skill("flow");
    let (check, spawned) = check(&dir, on());
    assert_eq!(run(&check, NOW, true), "");
    assert_eq!(spawned.load(Ordering::SeqCst), 1);
    // a checked_at azonnal beírva: a következő futás nem indít újat
    assert_eq!(CheckState::load(&dir.join(STATE_FILE)).checked_at, NOW);
    assert_eq!(run(&check, NOW + 1, true), "");
    assert_eq!(spawned.load(Ordering::SeqCst), 1);

    // a háttér-gyerek beírja a latest-et → egyszer szól, utána 4 óráig nem
    record_latest(
        &home(&dir),
        NOW + 2,
        Ok(Some(Version::parse("0.2.0").unwrap())),
    );
    assert_eq!(run(&check, NOW + 3, false), "");
    let line = run(&check, NOW + 4, true);
    assert_eq!(line.lines().count(), 1, "{line}");
    assert!(line.starts_with("ℹ callgraph 0.2.0"), "{line}");
    assert!(
        line.contains("0.1.0")
            && line
                .trim_end()
                .ends_with("`bash /skill/callgraph.sh update`")
    );
    assert!(line.contains("tell the user"), "{line}");
    assert_eq!(run(&check, NOW + 5, true), "");

    // 4 órán belül nem, utána újra szól; 6 óra után új ellenőrzés is
    assert_eq!(run(&check, NOW + NOTICE_REPEAT_SECS - 10, true), "");
    assert_eq!(spawned.load(Ordering::SeqCst), 1);
    let later = run(&check, NOW + CHECK_INTERVAL_SECS + 10, true);
    assert!(later.starts_with("ℹ callgraph 0.2.0"), "{later}");
    assert_eq!(spawned.load(Ordering::SeqCst), 2);

    // hálózati hiba: a latest marad, csak az idő frissül
    record_latest(&home(&dir), NOW + 7, Err(()));
    let state = CheckState::load(&dir.join(STATE_FILE));
    assert_eq!(
        (state.checked_at, state.latest.as_deref()),
        (NOW + 7, Some("0.2.0"))
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disabled_check_touches_nothing() {
    let dir = temp_skill("off");
    let env = CheckEnv {
        setting: Some("0".into()),
        ..on()
    };
    let (check, spawned) = check(&dir, env);
    assert_eq!(run(&check, NOW, true), "");
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
    assert!(!dir.join(STATE_FILE).exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn channels_are_rate_limited_separately() {
    let dir = temp_skill("channels");
    let (cli, _) = check(&dir, on());
    record_latest(&home(&dir), NOW, Ok(Some(Version::parse("0.2.0").unwrap())));
    assert!(cli.poll_line(NOW + 1, true).is_some());
    assert!(cli.poll_line(NOW + 2, true).is_none());
    let (mcp, spawned) = check(&dir, on());
    let mcp = mcp.with_channel(Channel::Mcp);
    let line = mcp.poll_line(NOW + 3, true).unwrap();
    assert!(
        line.starts_with("ℹ callgraph 0.2.0 is available (you have 0.1.0)"),
        "{line}"
    );
    assert!(mcp.poll_line(NOW + 4, true).is_none());
    // friss gyorsítótár: az MCP sem indít ellenőrzést
    assert_eq!(spawned.load(Ordering::SeqCst), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn dev_build_notice_points_to_update_dev() {
    let dir = temp_skill("devnotice");
    let (check, _) = check(&dir, on());
    let check = check.with_current(Version::parse("1.5.2-dev.abc1234").unwrap());
    record_latest(&home(&dir), NOW, Ok(Some(Version::parse("1.5.1").unwrap())));
    let dev = Version::parse("1.6.0-dev.def5678").unwrap();
    record_dev_latest(&home(&dir), Ok(Some(dev.clone())));
    // hiba: a régi dev_latest marad
    record_dev_latest(&home(&dir), Err(()));
    assert_eq!(
        CheckState::load(&dir.join(STATE_FILE))
            .dev_latest
            .as_deref(),
        Some("1.6.0-dev.def5678")
    );
    let line = check.poll_line(NOW + 1, true).unwrap();
    assert!(
        line.starts_with(
            "ℹ callgraph dev 1.6.0-dev.def5678 is available (you have 1.5.2-dev.abc1234)"
        ) && line.ends_with("update --dev`"),
        "{line}"
    );
    // kikapcsolt dev-figyelés: a háttér-gyerek None-t ír, nincs több értesítés
    assert!(
        !dev_check_enabled(Some("0")) && dev_check_enabled(None) && dev_check_enabled(Some("1"))
    );
    record_dev_latest(&home(&dir), Ok(None));
    assert_eq!(check.poll_line(NOW + NOTICE_REPEAT_SECS + 2, true), None);
    let _ = std::fs::remove_dir_all(dir);
}
