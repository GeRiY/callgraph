//! Minta: Presenter. Az egyszeri, alapból küldött statisztikáról szóló tájékoztatás. Csak akkor számít látottnak, ha
//! valódi terminálra ment (a telepítő `telemetry notice`-a, `setup`, vagy egy CLI-parancs kimenete után); MCP-ből,
//! hookból, csőbe vagy CI-ban soha. Az alap csomag csak a látás napját követő naptól mehet (`policy::Policy::packet`).

use std::io::Write;

use super::optin::OptIn;
use super::policy::PacketVerdict;
use crate::stats::Day;

/// A tájékoztatás jóváhagyott szövege (az angol szöveg nem írható át).
pub(super) fn text() -> &'static str {
    crate::t!(
        "callgraph sends anonymous usage statistics once a day: version, platform,\n\
which commands and options ran, and how well the results worked (rates and\n\
ranges computed on your machine). Never code, names, paths or search terms.\n\
A daily count (version, platform, activity ranges) is sent as well.\n\
Turn off: callgraph telemetry off  (or DO_NOT_TRACK=1)\n\
See exactly what is sent: callgraph telemetry preview\n\
Details: https://callgraph.eu/privacy",
        "A callgraph naponta egyszer névtelen használati statisztikát küld: verzió, platform,\n\
mely parancsok és kapcsolók futottak, és mennyire váltak be az eredmények (a te\n\
gépeden számolt arányok és sávok). Kód, név, útvonal, keresőkifejezés soha.\n\
Emellett naponta egy számlálás is megy (verzió, platform, aktivitási sávok).\n\
Kikapcsolás: callgraph telemetry off  (vagy DO_NOT_TRACK=1)\n\
Pontosan mi megy el: callgraph telemetry preview\n\
Részletek: https://callgraph.eu/privacy"
    )
}

impl OptIn {
    /// Kiírja a tájékoztatást, ha még senki nem látta, küldhetnénk, és `terminal` (a stderr terminál). Előbb menti
    /// a napot: ha nem tudja, inkább hallgat (különben minden futásnál megjelenne).
    pub(super) fn show_notice(&self, terminal: bool, now: u64, err: &mut dyn Write) -> bool {
        if !terminal {
            return false;
        }
        let today = Day::from_secs(now);
        let mut consent = self.consent();
        if self.verdict(&consent, today) != PacketVerdict::NoticePending {
            return false;
        }
        consent.notice_day = Some(today);
        if self.save(&consent).is_err() {
            return false;
        }
        let _ = writeln!(err, "{}", text());
        true
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::stats::StatsEnv;
    use crate::telemetry::consent::Choice;
    use crate::telemetry::optin::TelemetryEnv;

    /// 2026-11-10 01:00 UTC.
    const NOW: u64 = 1_794_268_800 + 3600;

    fn env(dir: &Path) -> TelemetryEnv {
        TelemetryEnv {
            stats: StatsEnv {
                dir: Some(dir.to_path_buf()),
                ..StatsEnv::default()
            },
            ..TelemetryEnv::default()
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        crate::stats::tests::temp_dir(&format!("notice-{name}"))
    }

    fn show(telemetry: &OptIn, terminal: bool, now: u64) -> Option<String> {
        let mut err = Vec::new();
        telemetry
            .show_notice(terminal, now, &mut err)
            .then(|| String::from_utf8(err).unwrap())
    }

    #[test]
    fn the_text_is_the_approved_one() {
        let lines: Vec<&str> = text().lines().collect();
        assert_eq!(lines.len(), 7);
        if lines[0].starts_with("callgraph sends") {
            assert_eq!(
                lines,
                [
                    "callgraph sends anonymous usage statistics once a day: version, platform,",
                    "which commands and options ran, and how well the results worked (rates and",
                    "ranges computed on your machine). Never code, names, paths or search terms.",
                    "A daily count (version, platform, activity ranges) is sent as well.",
                    "Turn off: callgraph telemetry off  (or DO_NOT_TRACK=1)",
                    "See exactly what is sent: callgraph telemetry preview",
                    "Details: https://callgraph.eu/privacy",
                ]
            );
        }
    }

    #[test]
    fn shown_once_only_on_a_terminal_and_reset_keeps_it() {
        let dir = temp_dir("once");
        let telemetry = OptIn::new(env(&dir), dir.clone());
        assert_eq!(show(&telemetry, false, NOW), None);
        assert_eq!(telemetry.consent().notice_day, None);
        let shown = show(&telemetry, true, NOW).unwrap();
        assert!(shown.contains("callgraph telemetry off"), "{shown}");
        assert_eq!(telemetry.consent().notice_day, Some(Day::from_secs(NOW)));
        assert_eq!(show(&telemetry, true, NOW + 86_400), None);
        // a visszaállítás nem mutatja újra, de a küldés a visszaállítás napjától számít
        telemetry.reset(NOW + 3 * 86_400).unwrap();
        assert_eq!(
            telemetry.consent().notice_day,
            Some(Day::from_secs(NOW + 3 * 86_400))
        );
        assert_eq!(show(&telemetry, true, NOW + 3 * 86_400), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn never_shown_when_blocked_or_already_decided() {
        let dir = temp_dir("blocked");
        let mut killed = env(&dir);
        killed.killed = true;
        let mut ci = env(&dir);
        ci.stats.ci = true;
        let mut stats_off = env(&dir);
        stats_off.stats.setting = Some("0".into());
        for blocked in [killed, ci, stats_off] {
            let telemetry = OptIn::new(blocked, dir.clone());
            assert_eq!(show(&telemetry, true, NOW), None);
            assert_eq!(telemetry.consent().notice_day, None);
        }
        for choice in [Choice::Off, Choice::Never, Choice::Yes] {
            let telemetry = OptIn::new(env(&dir), dir.clone());
            telemetry.decide(choice, NOW).unwrap();
            assert_eq!(show(&telemetry, true, NOW), None, "{choice:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_installer_shows_the_notice_instead_of_asking() {
        let script = include_str!("../../skill/install.sh");
        assert!(script.contains("\"./$RPG\" telemetry notice"));
        assert!(!script.contains("telemetry ask"));
    }
}
