//! A csak helyi részletek tesztjei: a CLI-alakok besorolása (az `other` ritka), a változatok, a felhasználói hibák
//! fajtája, a `locate` utáni „egyik sem” kategóriák, a hookok kimaradása a parancs-sorrendből, és a riport új sorai.

use super::buckets::{LatencyBucket, RankBucket, SizeBucket};
use super::cli_probe::{classify, cli_variant};
use super::day::Day;
use super::detail::{Detail, LocateMiss, UserError, variant};
use super::event::{Client, CommandKind, ErrorKind, Event, Outcome};
use super::locate_hits::{LocateHits, WINDOW};
use super::render;
use super::store::{MonthFile, StatsStore};
use super::target::Call;
use super::tests::temp_dir;

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

/// Mint a `main`: előbb a `cli::normalize` (a puszta alak `show …` lesz), aztán a besorolás és a változat.
fn measured(v: &[&str]) -> Option<(CommandKind, Client, Option<String>)> {
    let args = crate::cli::normalize(args(v));
    let (command, client) = classify(&args, None)?;
    Some((command, client, cli_variant(command, &args)))
}

#[test]
fn the_common_cli_forms_get_a_real_command_not_other() {
    use CommandKind::*;
    let cases: &[(&[&str], CommandKind, Client, Option<&str>)] = &[
        (&["src/Order.php"], Show, Client::Cli, Some("outline")),
        (
            &["show", "src/Order.php"],
            Show,
            Client::Cli,
            Some("outline"),
        ),
        (
            &["wrap", "src", "--format", "flow"],
            Show,
            Client::Cli,
            Some("flow"),
        ),
        (
            &["src/Order.php::save", "--body"],
            Show,
            Client::Cli,
            Some("body"),
        ),
        (
            &[".", "--grep", "save", "--depth", "2"],
            Show,
            Client::Cli,
            Some("grep depth2"),
        ),
        (
            &["app", "--format", "arch"],
            Show,
            Client::Cli,
            Some("arch"),
        ),
        (
            &["app", "--format=flow", "--full"],
            Show,
            Client::Cli,
            Some("flow full"),
        ),
        (
            &["app", "--strings", "x"],
            Show,
            Client::Cli,
            Some("strings"),
        ),
        (
            &["a.php::m", "--lines", "3-9"],
            Show,
            Client::Cli,
            Some("outline lines"),
        ),
        (
            &["method_body", "a.php::m"],
            Show,
            Client::Cli,
            Some("body"),
        ),
        (&["outline", "src"], Show, Client::Cli, Some("outline")),
        (&["find-callers", "Order::save"], Callers, Client::Cli, None),
        (
            &["callers", "Order::save", "--depth", "3", "--full"],
            Callers,
            Client::Cli,
            Some("depth3 full"),
        ),
        (
            &["locate", "refund", "--all"],
            Locate,
            Client::Cli,
            Some("all"),
        ),
        (
            &["trace", "orders.index"],
            FrameworkView,
            Client::Cli,
            Some("trace"),
        ),
        (
            &["field", "Order.status"],
            FrameworkView,
            Client::Cli,
            Some("field"),
        ),
        (
            &["impact", "--depth", "2"],
            FindCallers,
            Client::Cli,
            Some("impact depth2"),
        ),
        (&["hook", "pre-nudge"], Hook, Client::Hook, Some("nudge")),
        (
            &["hook", "session-start"],
            Hook,
            Client::Hook,
            Some("session"),
        ),
        (&["hook", "install"], Setup, Client::Cli, Some("hook_admin")),
        (&["setup"], Setup, Client::Cli, Some("setup")),
        (&["set-lang", "hu"], Setup, Client::Cli, Some("set_lang")),
        (
            &["self-update", "--check"],
            Setup,
            Client::Cli,
            Some("self_update"),
        ),
        (
            &["telemetry", "status"],
            Setup,
            Client::Cli,
            Some("telemetry"),
        ),
        (&["prune", "--dry-run"], Setup, Client::Cli, Some("prune")),
        (&["feedback", "list"], Setup, Client::Cli, Some("feedback")),
        (&["--version"], Help, Client::Cli, Some("version")),
        (&["version"], Help, Client::Cli, Some("version")),
        (&["--help"], Help, Client::Cli, Some("help")),
        (&["help", "show"], Help, Client::Cli, Some("help")),
        (
            &["app", "--grep", "x", "-h"],
            Help,
            Client::Cli,
            Some("help"),
        ),
        (&["src", "--json"], Analyze, Client::Cli, None),
        (&["analyze", "src"], Analyze, Client::Cli, None),
        (&["profile", "--full"], Profile, Client::Cli, Some("full")),
        (
            &["uses", "guzzlehttp/guzzle"],
            PackageUsage,
            Client::Cli,
            None,
        ),
        (&["note", "list"], Notes, Client::Cli, None),
        (&["refresh", "--background"], Refresh, Client::Cli, None),
    ];
    for (input, command, client, expected) in cases {
        assert_eq!(
            measured(input),
            Some((*command, *client, expected.map(str::to_owned))),
            "{input:?}"
        );
    }
    // egy elgépelt parancsszó `show`-nak számít (és a futása ismeretlen-parancs hibát ad); az `other` maradék
    assert_eq!(measured(&["calers", "x"]).map(|m| m.0), Some(Show));
    assert_eq!(measured(&[]).map(|m| m.0), Some(Other));
    // a háttér-gyerek és a hook utáni frissítés-hook továbbra sem mér
    assert_eq!(
        classify(&args(&["hook", "pre-nudge"]), Some("background")),
        None
    );
    assert_eq!(classify(&args(&["hook", "post-edit"]), None), None);
}

#[test]
fn variants_hold_only_fixed_names() {
    let v = |command, sub, flags: &[&str]| variant(command, sub, &args(flags));
    // az MCP-lekérdezések kapcsolói (`mcp::request::ShowQuery`)
    assert_eq!(
        v(CommandKind::FrameworkView, None, &["--format", "routes"]).as_deref(),
        Some("routes")
    );
    assert_eq!(
        v(CommandKind::FrameworkView, Some("trace"), &[]).as_deref(),
        Some("trace")
    );
    assert_eq!(
        v(CommandKind::Outline, None, &["--format", "Secret<script>"]).as_deref(),
        Some("format_other")
    );
    assert_eq!(
        v(
            CommandKind::FindCallers,
            None,
            &["--grep", "SecretName", "--depth", "1"]
        )
        .as_deref(),
        Some("grep")
    );
    assert_eq!(
        v(
            CommandKind::FindCallers,
            None,
            &["--grep", "x", "--depth", "3", "--by-layer"]
        )
        .as_deref(),
        Some("grep depth3 by_layer")
    );
    assert_eq!(
        v(CommandKind::MethodBody, None, &[]).as_deref(),
        Some("body")
    );
    assert_eq!(
        v(CommandKind::MethodBody, None, &["--lines", "10-20"]).as_deref(),
        Some("body lines")
    );
    assert_eq!(
        v(CommandKind::Search, None, &["--strings", "payment_status"]).as_deref(),
        Some("strings")
    );
    assert_eq!(
        v(
            CommandKind::Outline,
            None,
            &["--format", "flow", "--grep", "save"]
        )
        .as_deref(),
        Some("flow grep")
    );
    assert_eq!(v(CommandKind::Locate, None, &["refund"]), None);
    assert_eq!(
        v(CommandKind::Locate, None, &["--all"]).as_deref(),
        Some("all")
    );
}

#[test]
fn user_errors_are_counted_by_kind() {
    use ErrorKind::*;
    use UserError as U;
    let cases = [
        (
            Usage,
            "usage: Unknown command: calers; did you mean callers? (callgraph help)",
            U::UnknownCommand,
        ),
        (
            Usage,
            "Unknown project alias: shop (see: bash ~/.claude/skills/callgraph/projects.sh list)",
            U::UnknownProject,
        ),
        (
            Usage,
            "használat: Ismeretlen projekt: x (se nem regisztrált alias, se nem mappa)",
            U::UnknownProject,
        ),
        (
            NotFound,
            "No such method: a.php::fnd (see --format outline for the file's full list)\nDid you mean: find",
            U::NoSuchMethod,
        ),
        (
            NotFound,
            "Nincs ilyen metódus: a.php::x (lásd: --format outline a fájl teljes listájához)",
            U::NoSuchMethod,
        ),
        (
            NotFound,
            "Not found: app/Model/User.php (relative to the --project p root)",
            U::NoSuchFile,
        ),
        (NotFound, "Nem található: x.php", U::NoSuchFile),
        (NotFound, "something else", U::NoSuchFile),
        (Unsupported, "x.bin: binary file, skipped", U::Unsupported),
        (
            Unsupported,
            "x.zz: nincs hozzá regisztrált nyelv",
            U::Unsupported,
        ),
        (
            Usage,
            "usage: --grep expects a value (callgraph help show)",
            U::MissingParam,
        ),
        (
            Usage,
            "usage: missing <path>: callgraph <file|dir>[::method] (callgraph help show)",
            U::MissingParam,
        ),
        (Usage, "A 'pattern' nem lehet üres.", U::MissingParam),
        (
            Usage,
            "method_body needs 'method' (a name or an array) or 'lines'",
            U::MissingParam,
        ),
        (
            Usage,
            "usage: unknown option --bogus for show (callgraph help show)",
            U::BadParam,
        ),
        (
            Usage,
            "használat: ismeretlen kapcsoló: --x (show)",
            U::BadParam,
        ),
        (
            Usage,
            "usage: Unknown format: hotspot; did you mean hotspots? (outline|api)",
            U::BadParam,
        ),
        (
            Usage,
            "'depth' must be between 1 and 5 (got: 9).",
            U::BadParam,
        ),
        (
            Usage,
            "ambiguous package name: guzzlehttp → guzzlehttp/guzzle, guzzlehttp/psr7",
            U::Ambiguous,
        ),
        (Usage, "usage: callgraph <file>", U::BadParam),
    ];
    for (kind, message, expected) in cases {
        assert_eq!(UserError::of(kind, message), Some(expected), "{message}");
    }
    assert_eq!(UserError::of(Failed, "Not found"), None);
    assert_eq!(UserError::of(Io, "x: cannot be read"), None);
    assert_eq!(
        UserError::of_output(
            "(lines 5-9 are outside save (L10-20); for a file range drop the method: x)\n"
        ),
        Some(U::LinesOutside)
    );
    assert_eq!(
        UserError::of_output("(a(z) 5-9 sorok kívül esnek a(z) save metóduson (L10-20); …)\n"),
        Some(U::LinesOutside)
    );
    assert_eq!(UserError::of_output("FILE a.php\n  save L10-20\n"), None);
}

#[test]
fn locate_misses_get_a_category() {
    let files: Vec<String> = (1..=12).map(|i| format!("src/Billing/F{i}.php")).collect();
    let mut hits = LocateHits::default();
    // a 7. és a 12. hely
    hits.listed(None, files.clone());
    assert_eq!(
        hits.followed(None, Some("src/Billing/F7.php")),
        Some(RankBucket::Beyond)
    );
    assert_eq!(hits.take_miss(), Some(LocateMiss::Rank6To10));
    assert_eq!(hits.take_miss(), None);
    hits.listed(None, files.clone());
    hits.followed(None, Some("src/Billing/F12.php"));
    assert_eq!(hits.take_miss(), Some(LocateMiss::RankOver10));
    // az első 5 közül: nincs kategória
    hits.listed(None, files.clone());
    assert_eq!(
        hits.followed(None, Some("src/Billing/F2.php")),
        Some(RankBucket::Top5)
    );
    assert_eq!(hits.take_miss(), None);

    // listán kívül: az első megnyitott fájl dönt (teszt, az 1. mappája, máshol)
    for (opened, expected) in [
        ("tests/Feature/BillingTest.php", LocateMiss::TestFile),
        ("src/Billing/Other.php", LocateMiss::SameDirAsFirst),
        (
            "/home/me/shop/src/Billing/Other.php",
            LocateMiss::SameDirAsFirst,
        ),
        ("lib/Invoice.php", LocateMiss::Unmatched),
    ] {
        hits.listed(None, files.clone());
        assert_eq!(hits.followed(None, Some(opened)), None);
        for _ in 2..WINDOW {
            assert_eq!(hits.followed(None, Some("lib/Later.php")), None);
        }
        assert_eq!(hits.followed(None, None), Some(RankBucket::NotListed));
        assert_eq!(hits.take_miss(), Some(expected), "{opened}");
    }
    // fájlt sem nyitott meg: új `locate` zárja le
    hits.listed(None, files.clone());
    hits.followed(None, None);
    assert_eq!(
        hits.listed(None, files.clone()),
        Some(RankBucket::NotListed)
    );
    assert_eq!(hits.take_miss(), Some(LocateMiss::NothingOpened));
    // más projekt fájlja nem számít megnyitottnak
    hits.listed(Some("shop"), files);
    hits.followed(Some("other"), Some("src/Billing/Other.php"));
    for _ in 1..WINDOW {
        hits.followed(Some("shop"), None);
    }
    assert_eq!(hits.take_miss(), Some(LocateMiss::NothingOpened));
}

fn call(command: CommandKind, client: Client, chars: usize, detail: Detail, end_ms: u64) -> Call {
    let outcome = match detail.user_error {
        Some(UserError::NoSuchMethod) => Outcome::Error(ErrorKind::NotFound),
        Some(UserError::BadParam) => Outcome::Error(ErrorKind::Usage),
        _ => Outcome::Ok,
    };
    Call {
        event: Event {
            command,
            client,
            outcome,
            latency: LatencyBucket::from_millis(5),
            size: SizeBucket::from_chars(chars),
            truncated: false,
        },
        end_ms,
        ms: 5,
        target: None,
        symbols: Vec::new(),
        output: None,
        detail,
    }
}

fn detail(variant: Option<&str>, user_error: Option<UserError>) -> Detail {
    Detail {
        variant: variant.map(str::to_owned),
        user_error,
        ..Detail::default()
    }
}

#[test]
fn hook_calls_are_counted_but_stay_out_of_the_command_order() {
    let dir = temp_dir("hook-flow");
    let store = StatsStore::new(dir.clone());
    let day_ms = 1_794_200_000_000;
    let hook = || {
        call(
            CommandKind::Hook,
            Client::Hook,
            0,
            detail(Some("nudge"), None),
            day_ms,
        )
    };
    store.record_call(&hook());
    store.record_call(&call(
        CommandKind::Show,
        Client::Cli,
        100,
        detail(Some("outline"), None),
        day_ms + 1_000,
    ));
    store.record_call(&hook());
    store.record_call(&call(
        CommandKind::Show,
        Client::Cli,
        100,
        detail(Some("outline"), None),
        day_ms + 2_000,
    ));
    let day = Day::from_secs(day_ms / 1000);
    let totals = store.totals(day, day);
    assert_eq!(totals.commands[&CommandKind::Hook].calls, 2);
    assert_eq!(
        totals.commands[&CommandKind::Hook].clients[&Client::Hook],
        2
    );
    assert_eq!(totals.local.variants["hook|nudge"].calls, 2);
    // a parancs-sorrendben csak a két `show`; az eseménynaplóban sincs hook-sor
    let edges = store.edge_totals(day, day);
    assert!(edges.keys().all(|k| !k.contains("hook")), "{edges:?}");
    assert!(
        edges.keys().any(|k| k.starts_with("show>show|")),
        "{edges:?}"
    );
    let events = super::events::read(store.dir(), day, day);
    assert_eq!(events.len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn report_adds_heavy_variants_user_errors_and_locate_misses() {
    let dir = temp_dir("detail-report");
    let store = StatsStore::new(dir.clone());
    let day_ms = 1_794_200_000_000;
    let today = Day::from_secs(day_ms / 1000);
    let mut at = day_ms;
    let mut record = |command, chars, detail: Detail| {
        at += 1_000;
        store.record_call(&call(command, Client::Mcp, chars, detail, at));
    };
    for _ in 0..5 {
        record(
            CommandKind::FrameworkView,
            40_000,
            detail(Some("routes"), None),
        );
    }
    record(
        CommandKind::FrameworkView,
        100,
        detail(Some("events"), None),
    );
    record(CommandKind::Show, 10_000, detail(Some("flow full"), None));
    record(CommandKind::Show, 100, detail(Some("outline"), None));
    for _ in 0..2 {
        record(
            CommandKind::MethodBody,
            100,
            detail(Some("body"), Some(UserError::NoSuchMethod)),
        );
    }
    record(
        CommandKind::Show,
        100,
        detail(Some("grep"), Some(UserError::BadParam)),
    );
    store.record_hit(today, RankBucket::NotListed, Some(LocateMiss::TestFile));
    store.record_hit(today, RankBucket::Beyond, Some(LocateMiss::Rank6To10));
    store.record_hit(today, RankBucket::First, None);
    let totals = store.totals(today, today);
    let text = render(&totals, today, 1, &dir, None);
    let lang = crate::i18n::lang();
    for expected in [
        lang.pick(
            "heavy outputs (2k+ tokens) by variant:\n",
            "nagy kimenetek (2k+ token) változatonként:\n",
        ),
        lang.pick(
            "  framework_view routes  5 calls · 8k+: 5\n",
            "  framework_view routes  5 hívás · 8k+: 5\n",
        ),
        lang.pick(
            "  show flow full  1 calls · 2k-8k: 1\n",
            "  show flow full  1 hívás · 2k-8k: 1\n",
        ),
        lang.pick(
            "user errors: no such method 2 · bad param 1\n",
            "felhasználói hibák: nincs ilyen metódus 2 · hibás paraméter 1\n",
        ),
        lang.pick(
            "locate, not in the top 5: rank 6-10 1 · test file 1\n",
            "locate, nem az első 5 közül: 6-10. hely 1 · tesztfájl 1\n",
        ),
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    // a kis kimenetű változatok nem kapnak sort
    assert!(!text.contains("framework_view events"), "{text}");
    assert!(!text.contains("show outline"), "{text}");
    // a régi sorok sorrendje marad: táblázat, magyarázat, … locate-találat, … lábléc; az újak köztük
    let at_line = |needle: &str| {
        text.lines()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("{needle}: {text}"))
    };
    let legend = at_line("errors.jsonl");
    let heavy = at_line(lang.pick("heavy outputs", "nagy kimenetek"));
    let hits = at_line(lang.pick("locate hits", "locate-találat"));
    let misses = at_line(lang.pick("locate, not in", "locate, nem az"));
    let footer = at_line("CALLGRAPH_STATS=0");
    assert!(
        legend < heavy && heavy < hits && hits < misses && misses < footer,
        "{text}"
    );
    // a havi fájlban a `local` rész; a napi parancs-számlálókban nincs változat
    let month = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "json") && !p.ends_with("session.json"))
        .unwrap();
    let file = MonthFile::load(&month);
    assert_eq!(file.local[&today].locate_miss[&LocateMiss::TestFile], 1);
    let days = serde_json::to_string(&file.days).unwrap();
    assert!(!days.contains("routes"), "{days}");
    let _ = std::fs::remove_dir_all(dir);
}
