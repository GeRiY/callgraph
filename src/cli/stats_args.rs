//! A `stats` parancs kapcsolói: `callgraph stats [--events] [--days N] | --clear` (1–90, alapból 7; az eseménynapló
//! legfeljebb 14 napot tart; a `--clear` magában áll). Külön fájlban, hogy az `args.rs` csak egy sorral bővüljön.

use crate::error::{CallgraphError, Result};
use crate::stats::{DEFAULT_DAYS, MAX_DAYS};

use super::CliArgs;

pub(super) fn stats_usage() -> String {
    crate::tf!(
        "callgraph stats [--events] [--days N] | --clear  (local usage stats of the last N days, 1–{MAX_DAYS}, default {DEFAULT_DAYS}; --events: the local event log, max 14 days, and the top command transitions; --clear: delete the local usage data, telemetry settings kept; what is sent: callgraph telemetry preview)",
        "callgraph stats [--events] [--days N] | --clear  (helyi használati statisztika az elmúlt N napról, 1–{MAX_DAYS}, alapból {DEFAULT_DAYS}; --events: a helyi eseménynapló, max. 14 nap, és a leggyakoribb parancs-átmenetek; --clear: a helyi használati adat törlése, a telemetria beállításai maradnak; mi megy el: callgraph telemetry preview)"
    )
}

/// `stats [--events] [--days N]` vagy `stats --clear`.
pub(crate) fn parse_stats(args: &[String]) -> Result<CliArgs> {
    let mut days = DEFAULT_DAYS;
    let mut days_given = false;
    let mut events = false;
    let mut clear = false;
    let mut i = 0;
    while i < args.len() {
        let value = match args[i].as_str() {
            "--events" => {
                events = true;
                i += 1;
                continue;
            }
            "--clear" => {
                clear = true;
                i += 1;
                continue;
            }
            "--days" if i + 1 < args.len() => {
                i += 2;
                args[i - 1].as_str()
            }
            value if value.starts_with("--days=") => {
                i += 1;
                &value["--days=".len()..]
            }
            _ => return Err(CallgraphError::Usage(stats_usage())),
        };
        days = value
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=MAX_DAYS).contains(n))
            .ok_or_else(|| CallgraphError::Usage(stats_usage()))?;
        days_given = true;
    }
    if clear && (events || days_given) {
        return Err(CallgraphError::Usage(stats_usage()));
    }
    Ok(CliArgs::Stats {
        days,
        events,
        clear,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn parses_stats_days() {
        assert_eq!(
            parse_stats(&[]).unwrap(),
            CliArgs::Stats {
                days: DEFAULT_DAYS,
                events: false,
                clear: false
            }
        );
        assert_eq!(
            parse_stats(&s(&["--days", "30"])).unwrap(),
            CliArgs::Stats {
                days: 30,
                events: false,
                clear: false
            }
        );
        assert_eq!(
            parse_stats(&s(&["--days=90"])).unwrap(),
            CliArgs::Stats {
                days: 90,
                events: false,
                clear: false
            }
        );
        for bad in [
            &["--days", "0"][..],
            &["--days", "91"],
            &["--days", "x"],
            &["--days"],
            &["--bogus"],
        ] {
            assert!(parse_stats(&s(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_stats_events() {
        assert_eq!(
            parse_stats(&s(&["--events"])).unwrap(),
            CliArgs::Stats {
                days: DEFAULT_DAYS,
                events: true,
                clear: false
            }
        );
        assert_eq!(
            parse_stats(&s(&["--days", "3", "--events"])).unwrap(),
            CliArgs::Stats {
                days: 3,
                events: true,
                clear: false
            }
        );
        assert!(parse_stats(&s(&["--events", "--days"])).is_err());
    }

    #[test]
    fn parses_stats_clear_alone() {
        assert_eq!(
            parse_stats(&s(&["--clear"])).unwrap(),
            CliArgs::Stats {
                days: DEFAULT_DAYS,
                events: false,
                clear: true
            }
        );
        for bad in [
            &["--clear", "--events"][..],
            &["--events", "--clear"],
            &["--clear", "--days", "3"],
            &["--days=7", "--clear"],
        ] {
            assert!(parse_stats(&s(bad)).is_err(), "{bad:?}");
        }
    }
}
