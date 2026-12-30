use super::*;

/// 2026-11-12 (csütörtök) 10:00 UTC.
const NOW: u64 = 1_794_477_600;

fn day(text: &str) -> i64 {
    parse_day(text).expect(text)
}

#[test]
fn civil_round_trips_and_rejects_bad_days() {
    for text in [
        "1970-01-01",
        "2000-02-29",
        "2024-12-31",
        "2026-11-12",
        "2027-01-01",
    ] {
        assert_eq!(format_day(day(text)), text);
    }
    assert_eq!(day("1970-01-01"), 0);
    assert_eq!(format_day(day_number(NOW)), "2026-11-12");
    for bad in ["2026-02-30", "2026-13-01", "2026-00-10", "x", "", "2026-11"] {
        assert_eq!(parse_day(bad), None, "{bad}");
    }
}

#[test]
fn direct_download_maps_only_our_urls() {
    let ours = download_url("v0.9.4", "callgraph-linux-x86_64.zip", "0.9.3");
    assert_eq!(
        ours,
        "https://update.callgraph.eu/v1/download/v0.9.4/callgraph-linux-x86_64.zip?k=update&v=0.9.3"
    );
    assert_eq!(
        direct_download_url(&ours).as_deref(),
        Some(
            "https://github.com/GeRiY/callgraph/releases/download/v0.9.4/callgraph-linux-x86_64.zip"
        )
    );
    assert_eq!(
        direct_download_url(
            "https://update.callgraph.eu/v1/download/latest/callgraph-darwin-arm64.zip?k=install"
        )
        .as_deref(),
        Some(
            "https://github.com/GeRiY/callgraph/releases/latest/download/callgraph-darwin-arm64.zip"
        )
    );
    for other in [
        "https://github.com/GeRiY/callgraph/releases/download/v0.9.4/callgraph-linux-x86_64.zip",
        "https://update.callgraph.eu/v1/latest?v=1",
        "https://update.callgraph.eu/v1/download/v0.9.4/a/b",
        "https://update.callgraph.eu/v1/download//x.zip",
        "https://evil.example/v1/download/v0.9.4/x.zip",
    ] {
        assert_eq!(direct_download_url(other), None, "{other}");
    }
}

#[test]
fn latest_url_carries_version_and_platform() {
    assert_eq!(
        latest_url("0.9.3", "windows-x86_64"),
        "https://update.callgraph.eu/v1/latest?v=0.9.3&p=windows-x86_64"
    );
}
