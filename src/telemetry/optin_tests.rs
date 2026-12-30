//! A napi csomag tesztjei: egy helyi HTTP-szerverrel (std `TcpListener` egy szálon) a beküldés feltételei
//! (tájékoztatás előtt / után, ki / be, egy nap egyszer, nem 2xx, kemény tiltás, CI), a törzs adatvédelme, a
//! `preview` / `status` szövege, a régi döntések átvétele, az emlékeztető, az agent-tipp és a `telemetry on`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::consent::Choice;
use super::optin::{
    HINT_GAP, MAX_HINTS, MIN_CALLS, ORDER_NOTICE_MARKER, OptIn, REMIND_AFTER, SendOutcome,
    TelemetryEnv, Tty,
};
use super::transport::HttpSender;
use crate::stats::buckets::{LatencyBucket, SizeBucket};
use crate::stats::event::{Client, CommandKind, ErrorKind, Event, Outcome};
use crate::stats::target::{Call, Target};
use crate::stats::{Day, StatsEnv, StatsStore};

/// 2026-11-10 01:00 UTC.
const NOW: u64 = 1_794_268_800 + 3600;
const TTY: Tty = Tty {
    stdin: true,
    stderr: true,
};
const NO_TTY: Tty = Tty {
    stdin: false,
    stderr: true,
};

fn temp_dir(name: &str) -> PathBuf {
    crate::stats::tests::temp_dir(&format!("telemetry-{name}"))
}

/// Egy helyi szerver, ami minden kérésre `status`-szal válaszol, és megjegyzi a törzseket.
fn server(status: u16) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://{}/callgraph/telemetry",
        listener.local_addr().unwrap()
    );
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            seen.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&body).into_owned());
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
    });
    (url, bodies)
}

fn env(dir: &std::path::Path, url: &str) -> TelemetryEnv {
    TelemetryEnv {
        stats: StatsEnv {
            dir: Some(dir.to_path_buf()),
            ..StatsEnv::default()
        },
        killed: false,
        url: url.to_owned(),
        ..TelemetryEnv::default()
    }
}

fn event(command: CommandKind, outcome: Outcome) -> Event {
    Event {
        command,
        client: Client::Cli,
        outcome,
        latency: LatencyBucket::from_millis(20),
        size: SizeBucket::from_chars(900),
        truncated: false,
    }
}

/// Valószerű adat: ma, tegnap és tegnapelőtt; hibák, `locate`-találat, javaslat-számlálók.
fn populate(dir: &std::path::Path, calls_today: usize) {
    let store = StatsStore::new(dir.to_path_buf());
    let today = Day::from_secs(NOW);
    for n in 0..calls_today {
        let kind = if n % 2 == 0 {
            CommandKind::Show
        } else {
            CommandKind::Locate
        };
        store.record(today, &event(kind, Outcome::Ok));
    }
    for back in [1, 2] {
        let day = today.minus(back);
        store.record(day, &event(CommandKind::Locate, Outcome::Ok));
        store.record(
            day,
            &event(CommandKind::Show, Outcome::Error(ErrorKind::NotFound)),
        );
        store.record_hit(day, crate::stats::buckets::RankBucket::First, None);
        store.record_next(day, CommandKind::Locate, false);
    }
}

fn turned_on(dir: &std::path::Path, url: &str) -> OptIn {
    let telemetry = OptIn::new(env(dir, url), dir.to_path_buf());
    telemetry.decide(Choice::Yes, NOW - 10).unwrap();
    telemetry
}

#[test]
fn nothing_is_sent_before_the_notice_or_after_off() {
    let (url, bodies) = server(200);
    let dir = temp_dir("undecided");
    populate(&dir, 3);
    let telemetry = OptIn::new(env(&dir, &url), dir.clone());
    assert_eq!(telemetry.send_now(&HttpSender, NOW), SendOutcome::Skipped);
    telemetry.decide(Choice::Off, NOW).unwrap();
    assert_eq!(telemetry.send_now(&HttpSender, NOW), SendOutcome::Skipped);
    telemetry.decide(Choice::Later, NOW).unwrap();
    assert_eq!(telemetry.send_now(&HttpSender, NOW), SendOutcome::Skipped);
    assert!(bodies.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn turned_on_sends_closed_days_once_a_day() {
    let (url, bodies) = server(204);
    let dir = temp_dir("on");
    populate(&dir, 3);
    let telemetry = turned_on(&dir, &url);
    assert_eq!(telemetry.send_now(&HttpSender, NOW), SendOutcome::Sent(2));
    assert_eq!(
        telemetry.send_now(&HttpSender, NOW + 60),
        SendOutcome::Skipped
    );
    let sent = bodies.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let body: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
    let days: Vec<&str> = body["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["day"].as_str().unwrap())
        .collect();
    assert_eq!(days, ["2026-11-08", "2026-11-09"]);
    assert_eq!(body["schema"], 2);
    let consent = telemetry.consent();
    assert_eq!(consent.last_sent_day.as_deref(), Some("2026-11-09"));
    // a következő nap: csak az új lezárt nap menne (ma nincs új adat: nincs mit küldeni)
    assert!(telemetry.pending(&consent, Day::from_secs(NOW)).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failed_send_leaves_the_days_pending() {
    let (url, bodies) = server(503);
    let dir = temp_dir("fail");
    populate(&dir, 1);
    let telemetry = turned_on(&dir, &url);
    assert!(matches!(
        telemetry.send_now(&HttpSender, NOW),
        SendOutcome::Failed(_)
    ));
    assert_eq!(bodies.lock().unwrap().len(), 1);
    let consent = telemetry.consent();
    assert_eq!(consent.last_sent_day, None);
    assert_eq!(telemetry.pending(&consent, Day::from_secs(NOW)).len(), 2);
    // a következő kísérlet legkorábban egy óra múlva
    assert_eq!(
        telemetry.send_now(&HttpSender, NOW + 60),
        SendOutcome::Skipped
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn kill_switch_stats_off_and_ci_block_sending_even_when_on() {
    let (url, bodies) = server(200);
    let dir = temp_dir("blocked");
    populate(&dir, 1);
    turned_on(&dir, &url);
    let mut killed = env(&dir, &url);
    killed.killed = true;
    let mut stats_off = env(&dir, &url);
    stats_off.stats.setting = Some("0".into());
    let mut ci = env(&dir, &url);
    ci.stats.ci = true;
    for blocked in [killed, stats_off, ci] {
        let telemetry = OptIn::new(blocked, dir.clone());
        assert_eq!(telemetry.send_now(&HttpSender, NOW), SendOutcome::Skipped);
        assert!(telemetry.agent_hint(NOW).is_none());
    }
    assert!(bodies.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_payload_has_no_paths_or_names() {
    let dir = temp_dir("payload");
    populate(&dir, 5);
    let telemetry = turned_on(&dir, "http://127.0.0.1:1/");
    let text = telemetry.preview(NOW);
    let dir_text = dir.display().to_string();
    assert!(!text.contains('/') && !text.contains('\\'), "{text}");
    for secret in [
        dir_text.as_str(),
        ".php",
        ".rs",
        "callgraph-stats",
        "telemetry-payload",
    ] {
        assert!(!text.contains(secret), "{secret}: {text}");
    }
    assert!(
        text.contains("\"batch\"") && text.contains("\"platform\""),
        "{text}"
    );
    assert!(!text.contains("2026-11-10"), "today is not closed: {text}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_old_not_now_gets_one_reminder_about_the_detailed_counts() {
    let dir = temp_dir("later");
    let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
    telemetry.decide(Choice::Later, NOW).unwrap();
    assert!(!telemetry.consent().enabled);
    // a régi telepítői kérdés már egyet számolt
    let mut consent = telemetry.consent();
    consent.asked_count = 1;
    telemetry.save(&consent).unwrap();
    assert!(telemetry.stats_hint(NOW + 60).is_none());
    assert!(telemetry.stats_hint(NOW + REMIND_AFTER).is_some());
    assert!(telemetry.stats_hint(NOW + 2 * REMIND_AFTER).is_none());
    // a tájékoztatás után nincs emlékeztető
    telemetry.reset(NOW).unwrap();
    let mut err = Vec::new();
    assert!(telemetry.show_notice(true, NOW, &mut err));
    telemetry.decide(Choice::Later, NOW).unwrap();
    assert!(telemetry.stats_hint(NOW + REMIND_AFTER).is_none());
    assert!(telemetry.agent_hint(NOW + REMIND_AFTER).is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// A régi `telemetry.json` döntései: a „most nem” / nem döntött a tájékoztatás után alap szint, a nem marad nem.
#[test]
fn old_decisions_carry_over() {
    let day = 86_400;
    for (stored, sends) in [
        (r#"{"enabled":false,"asked_count":0}"#, true),
        (r#"{"choice":"later","asked_count":1,"decided_at":1}"#, true),
        (
            r#"{"choice":"never","asked_count":1,"decided_at":1}"#,
            false,
        ),
        (r#"{"choice":"off","decided_at":1}"#, false),
    ] {
        let (url, bodies) = server(200);
        let dir = temp_dir("migrate");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("telemetry.json"), stored).unwrap();
        populate(&dir, 1);
        let telemetry = OptIn::new(env(&dir, &url), dir.clone());
        let mut err = Vec::new();
        // a tájékoztatás tegnapelőtt: a tegnapelőtti és a tegnapi nap mehet
        assert_eq!(
            telemetry.show_notice(true, NOW - 2 * day, &mut err),
            sends,
            "{stored}"
        );
        let expected = if sends {
            SendOutcome::Sent(2)
        } else {
            SendOutcome::Skipped
        };
        assert_eq!(telemetry.send_now(&HttpSender, NOW), expected, "{stored}");
        if sends {
            let body = bodies.lock().unwrap()[0].clone();
            assert!(body.starts_with(r#"{"schema":3,"#), "{body}");
            assert!(!body.contains('\n'), "compact: {body}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn preview_and_status_say_the_tier_or_why_nothing_goes_out() {
    let dir = temp_dir("texts");
    populate(&dir, 1);
    let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
    let text = telemetry.preview(NOW);
    assert!(text.contains("callgraph telemetry notice"), "{text}");
    let text = telemetry.status(NOW);
    assert!(text.contains("basic"), "{text}");
    assert!(text.contains("callgraph telemetry notice"), "{text}");
    let mut err = Vec::new();
    assert!(telemetry.show_notice(true, NOW - 86_400, &mut err));
    // a tájékoztatás napja előtti nap nem megy el, a napja már igen
    let body: serde_json::Value = serde_json::from_str(&telemetry.preview(NOW)).unwrap();
    assert_eq!(body["schema"], 3);
    assert_eq!(body["days"].as_array().unwrap().len(), 1);
    assert_eq!(body["days"][0]["day"], "2026-11-09");
    telemetry.decide(Choice::Off, NOW).unwrap();
    for text in [telemetry.preview(NOW), telemetry.status(NOW)] {
        assert!(text.contains("telemetry off"), "{text}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn preview_shows_a_sample_packet_while_only_the_notice_or_a_closed_day_is_missing() {
    let dir = temp_dir("gated");
    let store = StatsStore::new(dir.clone());
    store.record(Day::from_secs(NOW), &event(CommandKind::Show, Outcome::Ok));
    let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
    let check = |reason: &str| {
        let text = telemetry.preview(NOW);
        let (head, json) = text.split_once('\n').unwrap();
        assert!(
            head.contains(reason) && head.contains("today so far"),
            "{head}"
        );
        let body: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(body["schema"], 3);
        assert_eq!(body["days"][0]["day"], "2026-11-10");
    };
    check("not been shown on a terminal yet");
    assert_eq!(
        telemetry.consent().notice_day,
        None,
        "preview marks nothing"
    );
    assert!(telemetry.show_notice(true, NOW, &mut Vec::new()));
    check("shown today");
    let mut consent = telemetry.consent();
    consent.notice_day = Some(Day::from_secs(NOW - 86_400));
    telemetry.save(&consent).unwrap();
    check("no closed day is waiting");
    assert_eq!(telemetry.skip_reason(NOW), "nothing waiting");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_skipped_send_and_a_repeated_notice_say_why() {
    let dir = temp_dir("why");
    let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
    assert!(telemetry.skip_reason(NOW).contains("telemetry notice"));
    let note = telemetry.notice_note(false, NOW).unwrap();
    assert!(note.contains("not a terminal"), "{note}");
    telemetry.decide(Choice::Never, NOW).unwrap();
    assert_eq!(telemetry.skip_reason(NOW), "blocked by never");
    telemetry.decide(Choice::Off, NOW).unwrap();
    assert_eq!(telemetry.skip_reason(NOW), "blocked by telemetry off");
    let note = telemetry.notice_note(true, NOW).unwrap();
    assert!(note.contains("off here: telemetry off"), "{note}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_agent_hint_is_daily_capped_and_stops_after_never_or_on() {
    let dir = temp_dir("hint");
    let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
    populate(&dir, MIN_CALLS as usize - 5);
    assert!(telemetry.agent_hint(NOW).is_none(), "too little usage");
    populate(&dir, 10);
    let hint = telemetry.agent_hint(NOW).unwrap();
    assert!(hint.contains("telemetry on"), "{hint}");
    assert!(hint.contains("do not turn it on yourself"), "{hint}");
    assert!(telemetry.agent_hint(NOW + 60).is_none(), "once a day");
    for n in 1..MAX_HINTS {
        assert!(
            telemetry
                .agent_hint(NOW + u64::from(n) * HINT_GAP)
                .is_some(),
            "day {n}"
        );
    }
    assert!(
        telemetry
            .agent_hint(NOW + u64::from(MAX_HINTS) * HINT_GAP)
            .is_none(),
        "at most MAX_HINTS"
    );
    let _ = std::fs::remove_dir_all(&dir);

    for choice in [Choice::Never, Choice::Yes, Choice::Off] {
        let dir = temp_dir("hint-decided");
        populate(&dir, MIN_CALLS as usize);
        let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
        telemetry.decide(choice, NOW).unwrap();
        assert!(telemetry.agent_hint(NOW).is_none(), "{choice:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn turning_on_needs_a_terminal_and_a_yes() {
    let dir = temp_dir("confirm");
    let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
    let mut err = Vec::new();
    let refused = telemetry.confirm_on(NO_TTY, &mut "y\n".as_bytes(), &mut err, NOW);
    assert!(refused.is_err());
    assert!(!telemetry.consent().enabled);
    assert_eq!(
        telemetry.confirm_on(TTY, &mut "\n".as_bytes(), &mut err, NOW),
        Ok(false)
    );
    assert!(!telemetry.consent().enabled);
    assert_eq!(
        telemetry.confirm_on(TTY, &mut "y\n".as_bytes(), &mut err, NOW),
        Ok(true)
    );
    assert!(telemetry.consent().enabled);
    let _ = std::fs::remove_dir_all(dir);
}

/// A tegnapi napra két munkamenet (40 perc szünettel), fájl-céllal: élek és egy lezárt munkamenet.
fn populate_flow(dir: &std::path::Path) {
    let store = StatsStore::new(dir.to_path_buf());
    let yesterday_ms = (NOW - 86_400) * 1000;
    let call = |command, end_ms: u64| Call {
        event: event(command, Outcome::Ok),
        end_ms,
        ms: 20,
        target: Target::from_text(Some("SecretShop"), "app/Http/RefundController.php"),
        symbols: vec!["processRefund".to_owned()],
        output: crate::stats::reuse::OutputItems::from_text(
            "1. app/Http/RefundController.php  ★★★\n   processRefund (exact method)\n",
        ),
        // a csak helyi részletek (változat, hiba-fajta): a beküldésbe nem kerülhetnek
        detail: crate::stats::detail::Detail {
            variant: Some("flow full".to_owned()),
            user_error: Some(crate::stats::detail::UserError::NoSuchMethod),
            ..Default::default()
        },
    };
    store.record_call(&call(CommandKind::Locate, yesterday_ms));
    store.record_call(&call(CommandKind::Show, yesterday_ms + 3_000));
    store.record_call(&call(
        CommandKind::Show,
        yesterday_ms + 3_000 + 40 * 60 * 1000,
    ));
}

#[test]
fn payload_schema_2_adds_edges_and_sessions_without_names() {
    let dir = temp_dir("schema2");
    populate(&dir, 2);
    populate_flow(&dir);
    let telemetry = turned_on(&dir, "http://127.0.0.1:1/");
    let text = telemetry.preview(NOW);
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["schema"], 2);
    let days = body["days"].as_array().unwrap();
    let yesterday = days
        .iter()
        .find(|d| d["day"] == "2026-11-09")
        .expect("yesterday is a closed day");
    let edges = yesterday["edges"].as_object().unwrap();
    for key in [
        "start>locate|none|-",
        "locate>show|same_file|<5s",
        "show>end|none|-",
        "start>show|none|-",
    ] {
        assert_eq!(edges.get(key), Some(&serde_json::json!(1)), "{key}: {text}");
    }
    for key in edges.keys() {
        assert!(crate::stats::tracking_tests::is_edge_key(key), "{key}");
    }
    assert_eq!(yesterday["sessions"]["count"], 1);
    assert_eq!(
        yesterday["sessions"]["len"],
        serde_json::json!([0, 1, 0, 0, 0])
    );
    assert_eq!(yesterday["commands"]["show"]["lang"]["php"], 2);
    // az előző kimenet felhasználása: csak sávnevek (a munkamenet első hívása nem számít)
    let uses = yesterday["uses"].as_object().unwrap();
    assert_eq!(
        uses.get("locate>show|f:hit1|s:hit"),
        Some(&serde_json::json!(1)),
        "{text}"
    );
    assert_eq!(uses.len(), 1, "{text}");
    for key in uses.keys() {
        assert!(crate::stats::tracking_tests::is_use_key(key), "{key}");
    }
    assert!(!text.contains("processRefund"), "{text}");
    // a csak helyi részletek (`local`) nem mennek el
    for local in [
        "local",
        "variants",
        "user_errors",
        "locate_miss",
        "no_such_method",
        "flow full",
    ] {
        assert!(!text.contains(local), "{local}: {text}");
    }
    // a napbejegyzés mezői; az élek nélküli nap nem kap üres `edges`-t
    for day in days {
        for key in day.as_object().unwrap().keys() {
            assert!(
                ["day", "batch", "commands", "edges", "sessions", "uses"].contains(&key.as_str()),
                "{key}"
            );
        }
    }
    let before = days.iter().find(|d| d["day"] == "2026-11-08").unwrap();
    assert!(before.get("edges").is_none() && before.get("sessions").is_none());
    // út, név, hash nincs benne (a munkamenet-állapot és az eseménynapló nem megy el)
    assert!(!text.contains('/') && !text.contains('\\'), "{text}");
    for secret in ["SecretShop", "RefundController", "Http", ".php"] {
        assert!(!text.contains(secret), "{secret}: {text}");
    }
    let session = std::fs::read_to_string(dir.join("session.json")).unwrap();
    let key: serde_json::Value = serde_json::from_str(&session).unwrap();
    assert!(!text.contains(key["key"].as_str().unwrap()));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_command_order_notice_is_shown_once_and_only_when_already_on() {
    // már bekapcsolt beküldés: egyszer
    let dir = temp_dir("order-on");
    let telemetry = turned_on(&dir, "http://127.0.0.1:1/");
    let notice = telemetry.order_notice().unwrap();
    let cmd = crate::telemetry::command_name();
    assert!(
        notice.contains(&format!("{cmd} telemetry preview")),
        "{notice}"
    );
    assert!(notice.contains(&format!("{cmd} telemetry off")), "{notice}");
    assert!(telemetry.order_notice().is_none());
    let _ = std::fs::remove_dir_all(dir);

    // nem döntött: semmi, és később bekapcsolva sem (az új leírást már látta)
    let dir = temp_dir("order-off");
    let telemetry = OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone());
    assert!(telemetry.order_notice().is_none());
    telemetry.decide(Choice::Yes, NOW).unwrap();
    assert!(telemetry.order_notice().is_none());
    let _ = std::fs::remove_dir_all(dir);

    // tiltott környezetben a jelző sem jön létre
    let dir = temp_dir("order-killed");
    turned_on(&dir, "http://127.0.0.1:1/");
    let mut killed = env(&dir, "http://127.0.0.1:1/");
    killed.killed = true;
    assert!(OptIn::new(killed, dir.clone()).order_notice().is_none());
    assert!(!dir.join(ORDER_NOTICE_MARKER).exists());
    assert!(
        OptIn::new(env(&dir, "http://127.0.0.1:1/"), dir.clone())
            .order_notice()
            .is_some()
    );
    let _ = std::fs::remove_dir_all(dir);
}
