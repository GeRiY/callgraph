//! A napi ping tesztjei rögzítő küldővel (hálózat nélkül): a pontos query-k, a régi állapotfájl átvétele, a CI
//! alak, a kikapcsolók és az állapotfájl.

use std::path::{Path, PathBuf};

use super::Telemetry;
use super::consent::{Choice, Consent};
use super::daily::{DailyPing, PingConfig};
use super::install::{BuildInfo, InstallMode};
use super::optin::OptIn;
use super::ping::Via;
use super::policy::Switches;
use super::state::{STATE_FILE, StateStore};
use super::transport::Recording;
use crate::cli::{CliArgs, DailyUse};
use crate::stats::buckets::{LatencyBucket, SizeBucket};
use crate::stats::event::{Client, CommandKind, Event, Outcome};
use crate::stats::{Day, StatsStore};

/// 2026-11-12 (csütörtök) 10:00 UTC.
const NOW: u64 = 1_794_477_600;
const DAY: u64 = 86_400;

fn temp_dir(name: &str) -> PathBuf {
    let dir = crate::stats::tests::temp_dir(&format!("ping-{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn switches(pairs: &[(&str, &str)]) -> Switches {
    Switches::read(|k| {
        pairs
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| (*v).to_owned())
    })
}

fn config(dir: &Path, pairs: &[(&str, &str)]) -> PingConfig {
    PingConfig {
        switches: switches(pairs),
        build: BuildInfo {
            debug: false,
            version: "0.9.4",
        },
        consent_files: vec![dir.join("stats/telemetry.json")],
        state: Some(StateStore::new(dir.join(STATE_FILE), false)),
        stats: Some(StatsStore::new(dir.join("stats"))),
        version: "0.9.4".into(),
        platform: "darwin-arm64".into(),
        inst: InstallMode::Skill,
    }
}

fn ping_in(dir: &Path, pairs: &[(&str, &str)]) -> (DailyPing, Recording) {
    let rec = Recording::default();
    let ping = DailyPing::new(config(dir, pairs), Box::new(rec.clone()));
    (ping, rec)
}

fn sent(rec: &Recording) -> Vec<String> {
    rec.0.lock().unwrap().clone()
}

fn state_text(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(STATE_FILE)).unwrap()
}

#[test]
fn once_per_day_across_cli_and_mcp() {
    let dir = temp_dir("daily");
    let (cli, rec) = ping_in(&dir, &[]);
    cli.after_use(NOW, Via::Cli);
    cli.after_use(NOW + 60, Via::Cli);
    // egy másik folyamat (pl. az MCP-szerver) ugyanazon a napon: a fájl szerint már volt
    let (mcp, mcp_rec) = ping_in(&dir, &[]);
    mcp.after_use(NOW + 120, Via::Mcp);
    assert_eq!(
        sent(&rec),
        vec![
            "v=0.9.4&p=darwin-arm64&via=cli&n=1&w=1&m=1&inst=skill&age=0&d7=0&d30=0&c=0".to_owned()
        ]
    );
    assert!(sent(&mcp_rec).is_empty());
    // másnap az MCP küld (ugyanazon a héten, hónapban)
    mcp.after_use(NOW + DAY, Via::Mcp);
    assert_eq!(
        sent(&mcp_rec),
        vec![
            "v=0.9.4&p=darwin-arm64&via=mcp&n=0&w=0&m=0&inst=skill&age=1-7&d7=1&d30=1&c=0"
                .to_owned()
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn state_file_holds_only_days() {
    let dir = temp_dir("state");
    let (ping, _) = ping_in(&dir, &[]);
    ping.after_use(NOW, Via::Cli);
    assert_eq!(
        state_text(&dir),
        r#"{"first_day":"2026-11-12","last_day":"2026-11-12","days":["2026-11-12"]}"#
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_twelve_day_old_install_sends_its_bands() {
    let dir = temp_dir("bands");
    std::fs::write(
        dir.join(STATE_FILE),
        r#"{"first_day":"2026-10-31","last_day":"2026-11-11","days":["2026-10-31","2026-11-05","2026-11-06","2026-11-09","2026-11-10","2026-11-11"]}"#,
    )
    .unwrap();
    let store = StatsStore::new(dir.join("stats"));
    let yesterday = Day::from_secs(NOW - DAY);
    for n in 0..40 {
        // a hook automatikus hívásai nem számítanak
        let command = if n < 37 {
            CommandKind::Show
        } else {
            CommandKind::Hook
        };
        store.record(
            yesterday,
            &Event {
                command,
                client: Client::Cli,
                outcome: Outcome::Ok,
                latency: LatencyBucket::from_millis(20),
                size: SizeBucket::from_chars(900),
                truncated: false,
            },
        );
    }
    let (ping, rec) = ping_in(&dir, &[]);
    let query =
        "v=0.9.4&p=darwin-arm64&via=cli&n=0&w=0&m=0&inst=skill&age=8-30&d7=5&d30=6-15&c=11-50";
    let before = state_text(&dir);
    assert!(ping.preview_line(NOW).ends_with(query));
    assert_eq!(state_text(&dir), before, "preview writes nothing");
    ping.after_use(NOW, Via::Cli);
    assert_eq!(sent(&rec), vec![query.to_owned()]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn without_local_stats_the_ping_has_no_call_band() {
    let dir = temp_dir("no-stats");
    let rec = Recording::default();
    let ping = DailyPing::new(
        PingConfig {
            stats: None,
            ..config(&dir, &[])
        },
        Box::new(rec.clone()),
    );
    ping.after_use(NOW, Via::Cli);
    assert_eq!(
        sent(&rec),
        vec!["v=0.9.4&p=darwin-arm64&via=cli&n=1&w=1&m=1&inst=skill&age=0&d7=0&d30=0".to_owned()]
    );
    let _ = std::fs::remove_dir_all(dir);
}
#[test]
fn an_old_install_is_neither_new_nor_aged() {
    let dir = temp_dir("old");
    std::fs::write(dir.join(STATE_FILE), r#"{"last_day":"2026-11-11"}"#).unwrap();
    let (ping, rec) = ping_in(&dir, &[]);
    ping.after_use(NOW, Via::Cli);
    assert_eq!(
        sent(&rec),
        vec![
            "v=0.9.4&p=darwin-arm64&via=cli&n=0&w=0&m=0&inst=skill&age=old&d7=1&d30=1&c=0"
                .to_owned()
        ]
    );
    let (next, next_rec) = ping_in(&dir, &[]);
    next.after_use(NOW + DAY, Via::Cli);
    assert_eq!(
        sent(&next_rec),
        vec![
            "v=0.9.4&p=darwin-arm64&via=cli&n=0&w=0&m=0&inst=skill&age=old&d7=2&d30=2-5&c=0"
                .to_owned()
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ci_sends_only_the_ci_form_and_is_never_an_active_day() {
    let dir = temp_dir("ci");
    let (ci, rec) = ping_in(&dir, &[("CI", "true")]);
    ci.after_use(NOW, Via::Cli);
    ci.after_use(NOW + 60, Via::Mcp);
    let (again, again_rec) = ping_in(&dir, &[("CI", "true")]);
    again.after_use(NOW + 120, Via::Cli);
    assert_eq!(sent(&rec), vec!["v=0.9.4&p=darwin-arm64&ci=1".to_owned()]);
    assert!(sent(&again_rec).is_empty());
    assert_eq!(state_text(&dir), r#"{"ci_day":"2026-11-12"}"#);
    // ugyanez a gép CI nélkül: új telepítés
    let (user, user_rec) = ping_in(&dir, &[]);
    user.after_use(NOW + 180, Via::Cli);
    assert!(sent(&user_rec)[0].contains("&n=1&"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn every_off_switch_sends_nothing() {
    let cases: [&[(&str, &str)]; 6] = [
        &[("CALLGRAPH_TELEMETRY", "0")],
        &[("DO_NOT_TRACK", "1")],
        &[("CALLGRAPH_COUNT", "off")],
        &[("CALLGRAPH_UPDATE_CHECK", "0")],
        &[("CALLGRAPH_COUNT", "0"), ("CI", "1")],
        &[("CALLGRAPH_TELEMETRY", "no"), ("CI", "1")],
    ];
    for pairs in cases {
        let dir = temp_dir("off");
        let (ping, rec) = ping_in(&dir, pairs);
        ping.after_use(NOW, Via::Cli);
        assert!(sent(&rec).is_empty(), "{pairs:?}");
        assert!(!dir.join(STATE_FILE).exists(), "{pairs:?}");
        assert!(!ping.preview_line(NOW).contains("GET"), "{pairs:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn telemetry_off_and_never_stop_the_ping_too() {
    for (choice, pairs) in [
        (Choice::Off, &[][..]),
        (Choice::Never, &[][..]),
        (Choice::Off, &[("CALLGRAPH_COUNT", "1")][..]),
        (Choice::Off, &[("CI", "1")][..]),
    ] {
        let dir = temp_dir("consent");
        let mut consent = Consent::default();
        consent.decide(choice, NOW);
        consent.save(&dir.join("stats/telemetry.json")).unwrap();
        let (ping, rec) = ping_in(&dir, pairs);
        ping.after_use(NOW, Via::Cli);
        assert!(sent(&rec).is_empty(), "{choice:?} {pairs:?}");
        let expected = if choice == Choice::Never {
            "never"
        } else {
            "telemetry off"
        };
        assert!(ping.status_line().contains(expected), "{choice:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn status_names_the_ping_endpoint_and_the_last_day() {
    let dir = temp_dir("status");
    let (ping, _) = ping_in(&dir, &[]);
    assert!(
        ping.status_line()
            .contains("last: - · https://check.callgraph.eu/v1/check")
    );
    ping.after_use(NOW, Via::Cli);
    let line = ping.status_line();
    assert!(line.contains("last: 2026-11-12"), "{line}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn corrupt_state_counts_as_new_install_and_is_repaired() {
    let dir = temp_dir("corrupt");
    std::fs::write(dir.join(STATE_FILE), "{broken").unwrap();
    let (ping, rec) = ping_in(&dir, &[]);
    ping.after_use(NOW, Via::Cli);
    assert!(sent(&rec)[0].contains("&n=1&"));
    assert!(state_text(&dir).contains("2026-11-12"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unwritable_state_sends_nothing() {
    let dir = temp_dir("unwritable");
    let (ping, rec) = ping_in(&dir.join("no-such-dir"), &[]);
    ping.after_use(NOW, Via::Cli);
    ping.after_use(NOW + 10, Via::Cli);
    assert!(sent(&rec).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn disabled_does_nothing() {
    let ping = DailyPing::disabled();
    ping.after_use(NOW, Via::Cli);
    assert!(!ping.preview_line(NOW).contains("GET"));
}

/// A `main` útja (`cli::DailyUse`) rögzítő küldővel, hálózat nélkül.
fn cli_run(dir: &Path, line: &[&str], client: Option<&str>, stats: bool, now: u64) -> Vec<String> {
    let rec = Recording::default();
    let mut config = config(dir, &[]);
    if !stats {
        config.stats = None;
    }
    let telemetry = Telemetry {
        optin: OptIn::default(),
        ping: DailyPing::new(config, Box::new(rec.clone())),
    };
    let args = CliArgs::parse(line.iter().map(|a| (*a).to_owned())).unwrap();
    DailyUse::with_client(&args, client).send(&telemetry, now);
    sent(&rec)
}

#[test]
fn a_locate_run_pings_exactly_once_a_day() {
    let dir = temp_dir("cli-locate");
    let line = ["locate", "main"];
    assert_eq!(cli_run(&dir, &line, None, true, NOW).len(), 1);
    assert!(cli_run(&dir, &line, None, true, NOW + 60).is_empty());
    assert_eq!(cli_run(&dir, &line, None, true, NOW + DAY).len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hook_and_background_runs_send_nothing_and_write_nothing() {
    let dir = temp_dir("cli-client");
    let line = ["locate", "main"];
    for client in ["hook", "background"] {
        assert!(cli_run(&dir, &line, Some(client), true, NOW).is_empty());
    }
    assert!(!dir.join(STATE_FILE).exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_run_without_local_stats_still_pings() {
    let dir = temp_dir("cli-no-stats");
    let queries = cli_run(&dir, &["locate", "main"], None, false, NOW);
    assert_eq!(queries.len(), 1);
    assert!(!queries[0].contains("&c="), "{queries:?}");
    let _ = std::fs::remove_dir_all(dir);
}
