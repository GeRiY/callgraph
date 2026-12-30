//! Az alap-csomag tesztjei: egy fixtúra-napból pontos (arany) JSON, és szivárgás-próba felismerhető szövegekkel.

use super::basic::build;
use crate::stats::buckets::{LatencyBucket, SizeBucket};
use crate::stats::detail::Detail;
use crate::stats::event::{Client, CommandKind, ErrorKind, Event, Outcome};
use crate::stats::reuse::OutputItems;
use crate::stats::target::{Call, Target};
use crate::stats::{Day, StatsStore};

/// 2026-11-09 01:00 UTC.
const START_MS: u64 = (1_794_268_800 - 86_400 + 3600) * 1000;

struct Fixture {
    command: CommandKind,
    outcome: Outcome,
    ms: u64,
    at: u64,
    detail: Detail,
    path: Option<&'static str>,
    symbol: Option<&'static str>,
    output: &'static str,
}

fn record(store: &StatsStore, f: Fixture) {
    store.record_call(&Call {
        event: Event {
            command: f.command,
            client: Client::Cli,
            outcome: f.outcome,
            latency: LatencyBucket::from_millis(u128::from(f.ms)),
            size: SizeBucket::from_chars(f.detail.chars),
            truncated: false,
        },
        end_ms: START_MS + f.at,
        ms: f.ms,
        target: f
            .path
            .and_then(|p| Target::from_text(Some("ZebraProject"), p)),
        symbols: f.symbol.map(str::to_owned).into_iter().collect(),
        output: OutputItems::from_text(f.output),
        detail: f.detail,
    });
}

fn detail(chars: usize, opts: Vec<&'static str>, empty: bool) -> Detail {
    Detail {
        chars,
        opts,
        empty,
        // a csak helyi változat: a csomagba nem kerülhet
        variant: Some("zebraVariant".to_owned()),
        ..Detail::default()
    }
}

/// Öt hívás egy munkamenetben, 40 perc szünet után egy hatodik (ez zárja le az elsőt).
fn fixture_day(store: &StatsStore) {
    let file = "app/Zebra/ZebraSecret.php";
    let listing = "1. app/Zebra/ZebraSecret.php\n   zebraSymbol (exact method)\n";
    let ok = |command, ms, at, detail, path, symbol, output| Fixture {
        command,
        outcome: Outcome::Ok,
        ms,
        at,
        detail,
        path,
        symbol,
        output,
    };
    let locate = CommandKind::Locate;
    record(
        store,
        ok(
            locate,
            20,
            0,
            detail(500, vec!["all"], false),
            None,
            None,
            listing,
        ),
    );
    record(
        store,
        ok(
            CommandKind::Outline,
            100,
            3_000,
            detail(2_000, vec!["full"], false),
            Some(file),
            None,
            listing,
        ),
    );
    record(
        store,
        ok(
            CommandKind::MethodBody,
            300,
            6_000,
            detail(5_000, Vec::new(), false),
            Some(file),
            Some("zebraSymbol"),
            "zebraBody",
        ),
    );
    let search = CommandKind::Search;
    record(
        store,
        ok(
            search,
            1_500,
            9_000,
            detail(20, vec!["strings"], true),
            None,
            None,
            "(no matches)",
        ),
    );
    record(
        store,
        Fixture {
            outcome: Outcome::Error(ErrorKind::Usage),
            ..ok(
                search,
                1_500,
                12_000,
                detail(20, vec!["strings"], false),
                None,
                None,
                "",
            )
        },
    );
    record(
        store,
        ok(
            locate,
            20,
            40 * 60 * 1000,
            detail(100, Vec::new(), true),
            None,
            None,
            "zebraNothing",
        ),
    );
}

fn json(store: &StatsStore) -> String {
    let day = Day::parse("2026-11-09").unwrap();
    let report = build(store, &[day], "1.9.2", "linux-x86_64", &|| "B".to_owned());
    serde_json::to_string(&report).unwrap()
}

#[test]
fn a_fixture_day_gives_exactly_this_packet() {
    let dir = crate::stats::tests::temp_dir("tier-golden");
    let store = StatsStore::new(dir.clone());
    fixture_day(&store);
    let expected = concat!(
        r#"{"schema":3,"version":"1.9.2","platform":"linux-x86_64","days":[{"day":"2026-11-09","batch":"B","#,
        r#""commands":{"#,
        r#""outline":{"calls":"1-10","err":"0","empty":"0","lat":"50-200ms","size":"1-4k"},"#,
        r#""method_body":{"calls":"1-10","err":"0","lat":"200ms-1s","size":"4-16k"},"#,
        r#""search":{"calls":"1-10","err":"50p","empty":"50p","lat":"1-5s","size":"lt1k"},"#,
        r#""locate":{"calls":"1-10","err":"0","empty":"50p","lat":"lt50ms","size":"lt1k"}},"#,
        r#""opts":{"locate.all":"1-10","outline.full":"1-10","search.strings":"1-10"},"#,
        r#""quality":{"used":"20-50","rank":"1","reask":"5-20","session":"2-5"},"#,
        r#""order":{"locate>outline":"1-10","method_body>search":"1-10","outline>method_body":"1-10","#,
        r#""search>search":"1-10"}}]}"#,
    );
    assert_eq!(json(&store), expected);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn nothing_recognisable_leaks_into_the_packet() {
    let dir = crate::stats::tests::temp_dir("tier-leak");
    let store = StatsStore::new(dir.clone());
    fixture_day(&store);
    // a nevek a fehérlistán át jönnek: az ismeretlen kapcsoló és minden érték kimarad
    let args: Vec<String> = [
        "show",
        "--grep",
        "zebraTerm",
        "--zebraFlag",
        "--lines=zebra",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let mut call = detail(10, crate::stats::options::names(&args), false);
    call.user_error = Some(crate::stats::detail::UserError::NoSuchMethod);
    record(
        &store,
        Fixture {
            command: CommandKind::Show,
            outcome: Outcome::Ok,
            ms: 1,
            at: 41 * 60 * 1000,
            detail: call,
            path: Some("zebra/dir"),
            symbol: Some("zebraTerm"),
            output: "zebraOutput.php",
        },
    );
    let text = json(&store);
    assert!(text.contains("\"show.grep\""), "{text}");
    let lower = text.to_lowercase();
    for secret in [
        "zebra",
        "/",
        "\\",
        ".php",
        "variant",
        "no_such_method",
        "lang",
        "clients",
    ] {
        assert!(!lower.contains(secret), "{secret}: {text}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_day_without_calls_has_no_entry() {
    let dir = crate::stats::tests::temp_dir("tier-empty");
    let store = StatsStore::new(dir.clone());
    let day = Day::parse("2026-11-09").unwrap();
    store.record_next(day, CommandKind::Locate, false);
    assert!(json(&store).ends_with(r#""days":[]}"#));
    let _ = std::fs::remove_dir_all(dir);
}
