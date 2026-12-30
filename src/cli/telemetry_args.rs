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

pub(super) fn telemetry_usage() -> String {
    crate::t!(
        "callgraph telemetry status|preview|on|off|reset|notice  (anonymous daily statistics, basic after the notice; on = detailed counts, only the user can turn it on; off = send nothing; reset = default again)",
        "callgraph telemetry status|preview|on|off|reset|notice  (névtelen napi statisztika, a tájékoztatás után alap szinten; on = részletes számok, csak a felhasználó kapcsolhatja be; off = semmi ne menjen; reset = újra alapállapot)"
    )
    .to_owned()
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
            _ => return Err(CallgraphError::Usage(telemetry_usage())),
        },
        _ => return Err(CallgraphError::Usage(telemetry_usage())),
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
        assert!(parse(&["maybe"]).is_err());
        assert!(parse(&["on", "off"]).is_err());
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
