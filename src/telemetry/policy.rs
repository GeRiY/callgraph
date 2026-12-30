//! Minta: Policy Object. Az EGYETLEN hely, ami a kikapcsolókat és (a ping esetén) a build-őrt olvassa; tiszta
//! függvény egy környezet-olvasón, a tárolt hozzájáruláson és a build adatain, hogy minden kombináció táblázatból
//! tesztelhető legyen. A környezeti változók ÉRTÉKE sehova nem kerül (csak a kapcsoló neve jelenik meg).

use super::consent::Choice;
use super::install::BuildInfo;
use crate::stats::Day;

/// A telemetria vészkapcsolója: semmi nem megy el.
pub(super) const KILL_ENV: &str = "CALLGRAPH_TELEMETRY";
/// A napi ping saját kapcsolója (`1` a `DO_NOT_TRACK`-et is felülírja, csak a pingre).
const COUNT_ENV: &str = "CALLGRAPH_COUNT";
/// A `0` eddig is „semmi hálózat” volt.
const UPDATE_CHECK_ENV: &str = "CALLGRAPH_UPDATE_CHECK";
const DNT_ENV: &str = "DO_NOT_TRACK";
const CI_ENV: &str = "CI";

/// Melyik kapcsoló (vagy őr) tiltja a küldést.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OffReason {
    Kill,
    CountOff,
    UpdateCheckOff,
    DoNotTrack,
    Consent,
    Ci,
    DebugBuild,
    CheckBuild,
    NoStateDir,
    StatsOff,
}

impl OffReason {
    /// A kapcsoló neve a `telemetry status` / `preview` sorához.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Kill => "CALLGRAPH_TELEMETRY=0",
            Self::CountOff => "CALLGRAPH_COUNT=0",
            Self::UpdateCheckOff => "CALLGRAPH_UPDATE_CHECK=0",
            Self::DoNotTrack => "DO_NOT_TRACK",
            Self::Consent => "telemetry off",
            Self::Ci => "CI",
            Self::DebugBuild => crate::t!("debug build", "debug build"),
            Self::CheckBuild => crate::t!("check build", "check build"),
            Self::NoStateDir => crate::t!("no data directory", "nincs adatmappa"),
            Self::StatsOff => "CALLGRAPH_STATS=0",
        }
    }

    /// Mint a `label`, de a tárolt „soha” döntés a saját nevén (`never`: `consent::said_never`).
    pub(super) fn shown(self, never: bool) -> &'static str {
        if never && self == Self::Consent {
            crate::t!("never", "soha")
        } else {
            self.label()
        }
    }
}

/// A napi ping döntése.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PingVerdict {
    Send,
    /// `CI` alatt: csak a `ci=1` alak (nem számít aktív telepítésnek).
    CiOnly,
    Off(OffReason),
}

/// A részletes (opt-in) csomag döntése a kapcsolók szerint; a bekapcsolást és a `CALLGRAPH_STATS`-ot az
/// `optin.rs` vizsgálja.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DetailedVerdict {
    Allowed,
    Off(OffReason),
}

/// A napi csomag döntése: melyik szint megy, vagy miért nem megy semmi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PacketVerdict {
    /// Az alap-csomag (3-as séma): mindenkinek, aki nem mondott nemet, a tájékoztatás utáni naptól.
    Basic,
    /// A részletes csomag (2-es séma): csak a kifejezett `telemetry on`.
    Detailed,
    Off(OffReason),
    /// Ember még nem látta a tájékoztatást.
    NoticePending,
    /// Ma látta: az első küldés holnap.
    NoticeToday,
}

/// A két döntés együtt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Policy {
    pub(super) ping: PingVerdict,
    pub(super) detailed: DetailedVerdict,
}

impl Policy {
    /// A csomag döntése. `stats_on`: van-e helyi mérés; `build_off`: a build-őr (csak az alap-szintnél: aki
    /// kifejezetten bekapcsolta, a sajátját küldi); `choice` / `notice`: a tárolt döntés és a tájékoztatás napja.
    /// A `CALLGRAPH_COUNT=0` és a `CALLGRAPH_UPDATE_CHECK=0` az alapból bekapcsolt szintet is leállítja.
    pub(super) fn packet(
        self,
        stats_on: bool,
        build_off: Option<OffReason>,
        choice: Option<Choice>,
        notice: Option<Day>,
        today: Day,
    ) -> PacketVerdict {
        use PacketVerdict as V;
        if let DetailedVerdict::Off(reason) = self.detailed {
            return V::Off(reason);
        }
        if !stats_on {
            return V::Off(OffReason::StatsOff);
        }
        if choice == Some(Choice::Yes) {
            return V::Detailed;
        }
        if let PingVerdict::Off(reason) = self.ping {
            return V::Off(reason);
        }
        if let Some(reason) = build_off {
            return V::Off(reason);
        }
        match notice {
            None => V::NoticePending,
            Some(day) if day >= today => V::NoticeToday,
            Some(_) => V::Basic,
        }
    }
}

/// A környezet kapcsolói egyszer kiolvasva (az MCP-szerver ne olvassa újra minden hívásnál).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Switches {
    kill: bool,
    count_off: bool,
    count_on: bool,
    update_check_off: bool,
    dnt: bool,
    ci: bool,
}

impl Switches {
    pub(super) fn read(get: impl Fn(&str) -> Option<String>) -> Self {
        let is = |key: &str, words: [&str; 4]| {
            get(key).is_some_and(|v| words.contains(&v.trim().to_ascii_lowercase().as_str()))
        };
        let off = ["0", "off", "false", "no"];
        Self {
            kill: is(KILL_ENV, off),
            count_off: is(COUNT_ENV, off),
            count_on: is(COUNT_ENV, ["1", "on", "true", "yes"]),
            update_check_off: is(UPDATE_CHECK_ENV, off),
            dnt: get(DNT_ENV).is_some_and(|v| !v.trim().is_empty() && v.trim() != "0"),
            ci: get(CI_ENV).is_some_and(|v| !v.trim().is_empty()),
        }
    }

    /// `consent_off`: a tárolt `telemetry off` / „soha” döntés.
    pub(super) fn evaluate(self, consent_off: bool, build: &BuildInfo) -> Policy {
        // a `CALLGRAPH_COUNT=1` kifejezett opt-in: csak a pingre írja felül a DO_NOT_TRACK-et
        let blocked = if self.kill {
            Some(OffReason::Kill)
        } else if self.count_off {
            Some(OffReason::CountOff)
        } else if self.update_check_off {
            Some(OffReason::UpdateCheckOff)
        } else if self.dnt && !self.count_on {
            Some(OffReason::DoNotTrack)
        } else if consent_off {
            Some(OffReason::Consent)
        } else {
            build.guard()
        };
        let ping = match blocked {
            Some(reason) => PingVerdict::Off(reason),
            None if self.ci => PingVerdict::CiOnly,
            None => PingVerdict::Send,
        };
        let detailed = if self.kill {
            DetailedVerdict::Off(OffReason::Kill)
        } else if self.update_check_off {
            // a súgó ígérete: a `CALLGRAPH_UPDATE_CHECK=0` minden hálózati hozzáférést leállít
            DetailedVerdict::Off(OffReason::UpdateCheckOff)
        } else if self.dnt {
            DetailedVerdict::Off(OffReason::DoNotTrack)
        } else if self.ci {
            DetailedVerdict::Off(OffReason::Ci)
        } else if consent_off {
            DetailedVerdict::Off(OffReason::Consent)
        } else {
            DetailedVerdict::Allowed
        };
        Policy { ping, detailed }
    }

    /// Lehet-e a saját (számoló) frissítő szerver az első a forrásláncban (változatlan szabály: a kapcsolók,
    /// a `DO_NOT_TRACK` és a `CI` mellett csak a GitHub).
    pub(super) fn counted_update(self) -> bool {
        let off = self.kill || self.count_off || self.update_check_off;
        !(off || (self.dnt && !self.count_on) || self.ci)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: BuildInfo = BuildInfo {
        debug: false,
        version: "1.0.0",
    };

    type Env = &'static [(&'static str, &'static str)];

    fn read(pairs: Env) -> Switches {
        Switches::read(|k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        })
    }

    #[test]
    fn switch_table() {
        use DetailedVerdict as D;
        use OffReason as R;
        use PingVerdict as P;
        let table: &[(Env, bool, P, D)] = &[
            (&[], false, P::Send, D::Allowed),
            (&[("CI", "true")], false, P::CiOnly, D::Off(R::Ci)),
            (&[("CI", "")], false, P::Send, D::Allowed),
            (
                &[("CALLGRAPH_TELEMETRY", "0")],
                false,
                P::Off(R::Kill),
                D::Off(R::Kill),
            ),
            (
                &[("CALLGRAPH_TELEMETRY", " OFF ")],
                false,
                P::Off(R::Kill),
                D::Off(R::Kill),
            ),
            (
                &[("CALLGRAPH_TELEMETRY", "false")],
                false,
                P::Off(R::Kill),
                D::Off(R::Kill),
            ),
            (
                &[("CALLGRAPH_TELEMETRY", "no"), ("CI", "1")],
                false,
                P::Off(R::Kill),
                D::Off(R::Kill),
            ),
            (&[("CALLGRAPH_TELEMETRY", "1")], false, P::Send, D::Allowed),
            (
                &[("DO_NOT_TRACK", "1")],
                false,
                P::Off(R::DoNotTrack),
                D::Off(R::DoNotTrack),
            ),
            (
                &[("DO_NOT_TRACK", "true")],
                false,
                P::Off(R::DoNotTrack),
                D::Off(R::DoNotTrack),
            ),
            (&[("DO_NOT_TRACK", "0")], false, P::Send, D::Allowed),
            (
                &[("DO_NOT_TRACK", "1"), ("CALLGRAPH_COUNT", "1")],
                false,
                P::Send,
                D::Off(R::DoNotTrack),
            ),
            (
                &[
                    ("DO_NOT_TRACK", "1"),
                    ("CALLGRAPH_COUNT", " YES "),
                    ("CI", "1"),
                ],
                false,
                P::CiOnly,
                D::Off(R::DoNotTrack),
            ),
            (
                &[("CALLGRAPH_COUNT", "0")],
                false,
                P::Off(R::CountOff),
                D::Allowed,
            ),
            (
                &[("CALLGRAPH_COUNT", "no"), ("CI", "1")],
                false,
                P::Off(R::CountOff),
                D::Off(R::Ci),
            ),
            (
                &[("CALLGRAPH_UPDATE_CHECK", "0")],
                false,
                P::Off(R::UpdateCheckOff),
                D::Off(R::UpdateCheckOff),
            ),
            (
                &[("CALLGRAPH_UPDATE_CHECK", "0"), ("CALLGRAPH_COUNT", "1")],
                false,
                P::Off(R::UpdateCheckOff),
                D::Off(R::UpdateCheckOff),
            ),
            (&[], true, P::Off(R::Consent), D::Off(R::Consent)),
            (
                &[("CALLGRAPH_COUNT", "1")],
                true,
                P::Off(R::Consent),
                D::Off(R::Consent),
            ),
            (&[("CI", "1")], true, P::Off(R::Consent), D::Off(R::Ci)),
        ];
        for (pairs, consent_off, ping, detailed) in table {
            let policy = read(pairs).evaluate(*consent_off, &RELEASE);
            assert_eq!(
                policy,
                Policy {
                    ping: *ping,
                    detailed: *detailed
                },
                "{pairs:?} consent_off={consent_off}"
            );
        }
    }

    #[test]
    fn packet_table() {
        use Choice as C;
        use OffReason as R;
        use PacketVerdict as V;
        let today = Day::parse("2026-11-10").unwrap();
        let yesterday = Some(today.minus(1));
        #[allow(clippy::type_complexity)]
        let table: &[(Env, Option<C>, Option<Day>, bool, V)] = &[
            (&[], None, None, true, V::NoticePending),
            (&[], None, Some(today), true, V::NoticeToday),
            (&[], None, yesterday, true, V::Basic),
            (&[], Some(C::Later), yesterday, true, V::Basic),
            (&[], Some(C::Yes), None, true, V::Detailed),
            (&[], Some(C::Off), yesterday, true, V::Off(R::Consent)),
            (&[], Some(C::Never), yesterday, true, V::Off(R::Consent)),
            (&[("CI", "1")], None, yesterday, true, V::Off(R::Ci)),
            (&[("CI", "1")], Some(C::Yes), yesterday, true, V::Off(R::Ci)),
            (&[], None, yesterday, false, V::Off(R::StatsOff)),
            (&[], Some(C::Yes), None, false, V::Off(R::StatsOff)),
            (
                &[("CALLGRAPH_TELEMETRY", "0")],
                None,
                yesterday,
                true,
                V::Off(R::Kill),
            ),
            (
                &[("DO_NOT_TRACK", "1"), ("CALLGRAPH_COUNT", "1")],
                None,
                yesterday,
                true,
                V::Off(R::DoNotTrack),
            ),
            (
                &[("CALLGRAPH_COUNT", "0")],
                None,
                yesterday,
                true,
                V::Off(R::CountOff),
            ),
            (
                &[("CALLGRAPH_UPDATE_CHECK", "0")],
                None,
                yesterday,
                true,
                V::Off(R::UpdateCheckOff),
            ),
            (
                &[("CALLGRAPH_COUNT", "0")],
                Some(C::Yes),
                None,
                true,
                V::Detailed,
            ),
        ];
        for (pairs, choice, notice, stats_on, verdict) in table {
            let refused = matches!(choice, Some(C::Off | C::Never));
            let policy = read(pairs).evaluate(refused, &RELEASE);
            assert_eq!(
                policy.packet(*stats_on, None, *choice, *notice, today),
                *verdict,
                "{pairs:?} {choice:?} {notice:?} {stats_on}"
            );
        }
        // fejlesztői build alapból nem küld, a kifejezett bekapcsolás igen
        let policy = read(&[]).evaluate(false, &RELEASE);
        let dev = Some(R::DebugBuild);
        assert_eq!(
            policy.packet(true, dev, None, yesterday, today),
            V::Off(R::DebugBuild)
        );
        assert_eq!(
            policy.packet(true, dev, Some(C::Yes), None, today),
            V::Detailed
        );
    }

    #[test]
    fn debug_and_check_builds_never_ping() {
        let debug = BuildInfo {
            debug: true,
            version: "1.0.0",
        };
        let check = BuildInfo {
            debug: false,
            version: "1.0.0-check.abc1234",
        };
        for (pairs, build, reason) in [
            (&[][..], &debug, OffReason::DebugBuild),
            (&[("CI", "1")][..], &debug, OffReason::DebugBuild),
            (&[][..], &check, OffReason::CheckBuild),
            (&[("CI", "1")][..], &check, OffReason::CheckBuild),
        ] {
            assert_eq!(
                read(pairs).evaluate(false, build).ping,
                PingVerdict::Off(reason)
            );
        }
        assert!(BuildInfo::current().guard().is_some(), "tests never ping");
    }

    #[test]
    fn the_counted_update_server_rule_is_unchanged() {
        assert!(read(&[]).counted_update());
        assert!(read(&[("CALLGRAPH_COUNT", "1"), ("DO_NOT_TRACK", "1")]).counted_update());
        assert!(read(&[("CALLGRAPH_UPDATE_CHECK", "1")]).counted_update());
        for off in [
            &[("CALLGRAPH_COUNT", "0")][..],
            &[("CALLGRAPH_UPDATE_CHECK", "0")],
            &[("CALLGRAPH_TELEMETRY", "off")],
            &[("DO_NOT_TRACK", "1")],
            &[("CI", "true")],
            &[("CALLGRAPH_COUNT", "1"), ("CI", "true")],
        ] {
            assert!(!read(off).counted_update(), "{off:?}");
        }
    }
}
