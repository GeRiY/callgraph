//! A `telemetry` parancs kapcsolói: `callgraph telemetry on|off|status|preview|reset|notice` (és a belső `send`:
//! a háttér-beküldés).

use crate::error::{CallgraphError, Result};

use super::CliArgs;

/// A `telemetry` alparancsa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryAction {
    On,
    Off,
    Status,
    Preview,
    /// Vissza a „még nem döntött” állapotba (be nem kapcsol).
    Reset,
    /// Belső: a leválasztott háttér-beküldés.
    Send,
    /// A tájékoztatás kiírása, ha még nem látta (a telepítő hívja; csak terminálban számít látottnak).
    Notice,
}

/// A `help telemetry` tömbje (a tények: `telemetry::policy`, `ping`, `bands`, `tier`).
pub(super) fn telemetry_usage() -> String {
    let cmd = crate::telemetry::command_name();
    crate::tf!(
        "{cmd} telemetry status|preview|notice|off|reset|on  (anonymous statistics; default: status)\n\
Daily count (once a day, on first use, to check.callgraph.eu, no ID): v version, p platform, via cli|mcp, n/w/m first ever / this week / this month,\n  \
inst install type, age install age range, d7/d30 active days in the last 7 / 30, c calls on the previous active day (range); in CI only v, p, ci=1.\n\
Statistics packet (once a day, closed days, from the day after you saw the notice on a terminal): version, platform, ranges of calls, errors, empty results,\n  \
time and output size per command, options used, result quality, command order. Never code, names, paths or search terms.\n\
status: what is on · preview: exactly what goes out · notice: the one-time text · off: stop sending · reset: default again\n\
on: the older, more detailed daily counts instead (only you can: y/N in a terminal)\n\
Off: telemetry off, DO_NOT_TRACK=1 or CALLGRAPH_TELEMETRY=0 stop the daily count and the packet.\n  \
CALLGRAPH_COUNT=0: the daily count and the basic packet (not the detailed one); CALLGRAPH_UPDATE_CHECK=0: all network access.\n  \
CALLGRAPH_STATS=0: local counts and the packet, NOT the daily count. CALLGRAPH_COUNT=1: daily count despite DO_NOT_TRACK.\n\
Local data: the directory shown by `{cmd} stats` (raw counts never leave) · clear: {cmd} stats --clear · https://callgraph.eu/privacy",
        "{cmd} telemetry status|preview|notice|off|reset|on  (névtelen statisztika; alapból: status)\n\
Napi számlálás (naponta egyszer, az első használatkor, a check.callgraph.eu-ra, azonosító nélkül): v verzió, p platform, via cli|mcp, n/w/m első valaha / a héten / a hónapban,\n  \
inst telepítés módja, age a telepítés kora (sáv), d7/d30 aktív napok az elmúlt 7 / 30-ban, c hívások az előző aktív napon (sáv); CI-ban csak v, p, ci=1.\n\
Statisztika-csomag (naponta egyszer, lezárt napok, a tájékoztatás terminálos megjelenése utáni naptól): verzió, platform, parancsonként a hívások, hibák, üres eredmények,\n  \
idő és kimenet-méret sávjai, használt kapcsolók, az eredmények minősége, parancs-sorrend. Kód, név, útvonal, keresőkifejezés soha.\n\
status: mi van bekapcsolva · preview: pontosan mi megy el · notice: az egyszeri szöveg · off: küldés leállítása · reset: újra alapállapot\n\
on: helyette a régebbi, részletesebb napi számok (csak te kapcsolhatod be: y/N terminálban)\n\
Kikapcsolás: a telemetry off, a DO_NOT_TRACK=1 és a CALLGRAPH_TELEMETRY=0 a napi számlálást és a csomagot is leállítja.\n  \
CALLGRAPH_COUNT=0: a napi számlálás és az alap-csomag (a részletes nem); CALLGRAPH_UPDATE_CHECK=0: minden hálózati hozzáférés.\n  \
CALLGRAPH_STATS=0: a helyi számlálás és a csomag, a napi számlálás NEM. CALLGRAPH_COUNT=1: napi számlálás a DO_NOT_TRACK ellenére.\n\
Helyi adat: a `{cmd} stats` által kiírt mappa (a nyers számok nem mennek el) · törlés: {cmd} stats --clear · https://callgraph.eu/privacy"
    )
}

/// Egysoros használati hiba a rossz szóval.
fn telemetry_error(problem: String) -> CallgraphError {
    let cmd = crate::telemetry::command_name();
    CallgraphError::Usage(format!(
        "telemetry: {problem}; {cmd} telemetry status|preview|notice|off|reset|on (callgraph help telemetry)"
    ))
}

/// `telemetry <action>`.
pub(crate) fn parse_telemetry(args: &[String]) -> Result<CliArgs> {
    let action = match args {
        [] => TelemetryAction::Status,
        [one] => match one.as_str() {
            "on" => TelemetryAction::On,
            "off" => TelemetryAction::Off,
            "status" => TelemetryAction::Status,
            "preview" => TelemetryAction::Preview,
            "reset" => TelemetryAction::Reset,
            "send" => TelemetryAction::Send,
            "notice" | "ask" => TelemetryAction::Notice,
            bad => {
                return Err(telemetry_error(crate::tf!(
                    "unknown subcommand \"{bad}\"",
                    "ismeretlen alparancs: \"{bad}\""
                )));
            }
        },
        [_, extra, ..] => {
            return Err(telemetry_error(crate::tf!(
                "unexpected argument \"{extra}\"",
                "váratlan argumentum: \"{extra}\""
            )));
        }
    };
    Ok(CliArgs::Telemetry { action })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_telemetry_actions() {
        let parse =
            |v: &[&str]| parse_telemetry(&v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(
            parse(&["on"]).unwrap(),
            CliArgs::Telemetry {
                action: TelemetryAction::On
            }
        );
        assert_eq!(
            parse(&[]).unwrap(),
            CliArgs::Telemetry {
                action: TelemetryAction::Status
            }
        );
        let message = |args: &[&str]| parse(args).unwrap_err().to_string();
        assert!(
            message(&["bogus"]).contains("unknown subcommand \"bogus\""),
            "{}",
            message(&["bogus"])
        );
        for args in [&["on", "off"][..], &["status", "extra"]] {
            assert!(message(args).contains("unexpected argument"), "{args:?}");
        }
        // a régi telepítő `ask` hívása ma a tájékoztatást írja ki
        for name in ["notice", "ask"] {
            assert_eq!(
                parse(&[name]).unwrap(),
                CliArgs::Telemetry {
                    action: TelemetryAction::Notice
                }
            );
        }
    }
}
