//! A háttér-ellenőrzés döntései tiszta függvényekként (állapot, idő, saját verzió, környezet, csatorna) — I/O
//! nélkül, így teljesen unit-tesztelhetők: be van-e kapcsolva, kell-e indítani a háttér-ellenőrzést, szóljunk-e.

use super::state::{CheckState, Notified};
use crate::update::Version;

/// Ennyi időnként nézzük meg újra a kiadásokat (6 óra): egy napközben megjelent kiadás még aznap kiderüljön.
/// Az MCP `--auto-update` kísérletei is legfeljebb ennyi időnként jönnek.
pub(crate) const CHECK_INTERVAL_SECS: u64 = 6 * 60 * 60;

/// Ugyanarról a verzióról csatornánként (CLI-kimenet, MCP-válasz, hook) legfeljebb ennyi időnként szólunk (4 óra);
/// egy még újabb verzióról azonnal.
pub(crate) const NOTICE_REPEAT_SECS: u64 = 4 * 60 * 60;

/// Hol jelenik meg az értesítés; csatornánként külön ritkítjuk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channel {
    /// A `callgraph.sh` (`wrap`) kimenete — az agent eszköz-kimenete.
    Cli,
    /// Egy MCP-eszköz válasza.
    Mcp,
    /// Claude Code-hook (`SessionStart`, a `PreToolUse` tipp): a felhasználó is látja (`systemMessage`).
    Hook,
}

impl Channel {
    /// A kulcs az állapotfájl `notices` mezőjében.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Mcp => "mcp",
            Self::Hook => "hook",
        }
    }
}

/// Miről szólunk: egy újabb stabil kiadásról, vagy (dev-buildről) egy újabb dev-buildről (`update --dev`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) version: Version,
    pub(crate) dev: bool,
}

/// A bekapcsolást befolyásoló környezet.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CheckEnv {
    /// A `CALLGRAPH_UPDATE_CHECK` értéke (`0` / `off` / `false` / `no` kikapcsol).
    pub(crate) setting: Option<String>,
    /// Be van-e állítva a `CI` (CI-ben nincs ellenőrzés).
    pub(crate) ci: bool,
    /// Skill-telepítésben fut-e a bináris (`InstallTarget`); fejlesztői buildnél nincs ellenőrzés.
    pub(crate) in_skill: bool,
}

/// Kikapcsoló érték-e (`0` / `off` / `false` / `no`, kis-nagybetűtől és szóköztől függetlenül).
pub(crate) fn is_off(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "0" | "off" | "false" | "no"
    )
}

impl CheckEnv {
    /// Be van-e kapcsolva az automatikus ellenőrzés.
    pub(crate) fn enabled(&self) -> bool {
        let opted_out = self.setting.as_deref().is_some_and(is_off);
        !opted_out && !self.ci && self.in_skill
    }
}

/// A futás utáni döntés: az új állapot (mentendő, ha változott), indítsunk-e háttér-ellenőrzést, és miről szóljunk.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Decision {
    pub(crate) state: CheckState,
    pub(crate) spawn: bool,
    pub(crate) notice: Option<Notice>,
}

/// Régebbi-e `then` legalább `interval` másodperccel `now`-nál (a visszaállított óra is lejártnak számít).
fn expired(then: u64, now: u64, interval: u64) -> bool {
    then.abs_diff(now) >= interval
}

/// Esedékes-e a háttér-ellenőrzés (a gyorsítótár régebbi `CHECK_INTERVAL_SECS`-nél).
pub(crate) fn check_due(state: &CheckState, now: u64) -> bool {
    expired(state.checked_at, now, CHECK_INTERVAL_SECS)
}

/// Az állapot szerint elérhető frissítés: előbb egy újabb stabil kiadás (`Version::supersedes`), dev-buildről
/// különben a gördülő dev-kiadás, ha más (újabb) commit (`Version::dev_supersedes`).
pub(crate) fn available(state: &CheckState, current: &Version) -> Option<Notice> {
    let parse = |v: &Option<String>| v.as_deref().and_then(Version::parse);
    if let Some(version) = parse(&state.latest).filter(|v| v.supersedes(current)) {
        return Some(Notice {
            version,
            dev: false,
        });
    }
    parse(&state.dev_latest)
        .filter(|v| v.dev_supersedes(current))
        .map(|version| Notice { version, dev: true })
}

/// A döntés egy sikeres (`succeeded`) vagy sikertelen parancs után, egy csatornán. Az ellenőrzés indításakor a
/// `checked_at` azonnal `now` lesz (a párhuzamos futások ne indítsanak még egyet); értesítés csak sikeres parancs
/// után, ha van elérhető frissítés, és erről a verzióról ezen a csatornán `NOTICE_REPEAT_SECS` óta nem szóltunk.
pub(crate) fn decide(
    state: &CheckState,
    now: u64,
    current: &Version,
    succeeded: bool,
    channel: Channel,
) -> Decision {
    let mut next = state.clone();
    let spawn = check_due(state, now);
    if spawn {
        next.checked_at = now;
    }
    let notice = available(state, current)
        .filter(|_| succeeded)
        .filter(|notice| {
            state.notices.get(channel.key()).is_none_or(|last| {
                Version::parse(&last.version).as_ref() != Some(&notice.version)
                    || expired(last.at, now, NOTICE_REPEAT_SECS)
            })
        });
    if let Some(notice) = &notice {
        next.notices.insert(
            channel.key().to_owned(),
            Notified {
                at: now,
                version: notice.version.to_string(),
            },
        );
    }
    Decision {
        state: next,
        spawn,
        notice,
    }
}

/// Az MCP `--auto-update` indításkori döntése: `Some(új állapot)` = próbáljuk meg (az állapotot a hálózat előtt
/// menteni kell, hogy a párhuzamosan induló szerverek ne próbálkozzanak újra), `None` = most nem.
/// Legfeljebb `CHECK_INTERVAL_SECS`-enként egy kísérlet (`auto_update_at`); azon belül is csak akkor, ha a
/// gyorsítótár (`checked_at`, `latest`) lejárt, vagy már tudjuk, hogy van újabb stabil verzió.
pub(crate) fn decide_auto(state: &CheckState, now: u64, current: &Version) -> Option<CheckState> {
    if state
        .auto_update_at
        .is_some_and(|at| !expired(at, now, CHECK_INTERVAL_SECS))
    {
        return None;
    }
    let newer = state
        .latest
        .as_deref()
        .and_then(Version::parse)
        .is_some_and(|latest| latest.supersedes(current));
    if !newer && !check_due(state, now) {
        return None;
    }
    Some(CheckState {
        checked_at: now,
        auto_update_at: Some(now),
        ..state.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECK: u64 = CHECK_INTERVAL_SECS;
    const REPEAT: u64 = NOTICE_REPEAT_SECS;
    const NOW: u64 = 1_800_000_000;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn state(checked_at: u64, latest: Option<&str>) -> CheckState {
        CheckState {
            checked_at,
            latest: latest.map(str::to_owned),
            ..CheckState::default()
        }
    }

    fn stable(text: &str) -> Option<Notice> {
        Some(Notice {
            version: v(text),
            dev: false,
        })
    }

    #[test]
    fn enabled_only_in_a_skill_install_without_opt_out_or_ci() {
        let on = CheckEnv {
            setting: None,
            ci: false,
            in_skill: true,
        };
        assert!(on.enabled());
        for off in ["0", "off", "OFF", "false", "no", " False "] {
            let env = CheckEnv {
                setting: Some(off.into()),
                ..on.clone()
            };
            assert!(!env.enabled(), "{off}");
        }
        for still_on in ["1", "on", "", "yes"] {
            let env = CheckEnv {
                setting: Some(still_on.into()),
                ..on.clone()
            };
            assert!(env.enabled(), "{still_on}");
        }
        assert!(
            !CheckEnv {
                ci: true,
                ..on.clone()
            }
            .enabled()
        );
        assert!(
            !CheckEnv {
                in_skill: false,
                ..on
            }
            .enabled()
        );
    }

    #[test]
    fn rechecks_when_the_cache_is_older_than_six_hours() {
        let current = v("0.1.0");
        let d = decide(&CheckState::default(), NOW, &current, true, Channel::Cli);
        assert!(d.spawn);
        assert_eq!(d.state.checked_at, NOW);
        assert!(d.notice.is_none());

        // friss gyorsítótár (6 órán belül): nincs újabb ellenőrzés
        let fresh = state(NOW - CHECK + 1, None);
        let d = decide(&fresh, NOW, &current, true, Channel::Cli);
        assert!(!d.spawn);
        assert_eq!(d.state, fresh);
        assert!(!check_due(&fresh, NOW));

        // 6 óra után újra — ugyanazon a napon is (nem naptári naponként)
        assert_eq!(CHECK, 6 * 60 * 60);
        assert!(
            decide(
                &state(NOW - CHECK, None),
                NOW,
                &current,
                false,
                Channel::Cli
            )
            .spawn
        );
        assert!(check_due(&state(NOW - CHECK, None), NOW));
        // visszaállított óra: a jövőbeli időbélyeg is lejár
        assert!(decide(&state(NOW + CHECK, None), NOW, &current, true, Channel::Mcp).spawn);
    }

    #[test]
    fn notices_repeat_every_four_hours_per_channel() {
        let current = v("0.1.0");
        let s = state(NOW, Some("0.2.0"));
        let d = decide(&s, NOW, &current, true, Channel::Cli);
        assert_eq!(d.notice, stable("0.2.0"));
        let cli = d.state.notices.get("cli").unwrap();
        assert_eq!((cli.at, cli.version.as_str()), (NOW, "0.2.0"));

        // ugyanazon a csatornán 4 órán belül nem, utána újra
        let again = decide(&d.state, NOW + 60, &current, true, Channel::Cli);
        assert!(again.notice.is_none());
        assert_eq!(again.state, d.state);
        assert!(
            decide(&d.state, NOW + REPEAT - 1, &current, true, Channel::Cli)
                .notice
                .is_none()
        );
        assert!(
            decide(&d.state, NOW + REPEAT, &current, true, Channel::Cli)
                .notice
                .is_some()
        );

        // a többi csatorna független: az MCP és a hook is szól
        let mcp = decide(&d.state, NOW + 60, &current, true, Channel::Mcp);
        assert_eq!(mcp.notice, stable("0.2.0"));
        let hook = decide(&mcp.state, NOW + 61, &current, true, Channel::Hook);
        assert_eq!(hook.notice, stable("0.2.0"));
        assert!(
            decide(&hook.state, NOW + 62, &current, true, Channel::Mcp)
                .notice
                .is_none()
        );

        // egy még újabb verzióról azonnal
        let newer = CheckState {
            latest: Some("0.3.0".into()),
            ..d.state.clone()
        };
        assert_eq!(
            decide(&newer, NOW + 60, &current, true, Channel::Cli).notice,
            stable("0.3.0")
        );
    }

    #[test]
    fn no_notice_on_failure_or_when_not_newer() {
        let current = v("0.2.0");
        let s = state(NOW, Some("0.3.0"));
        let failed = decide(&s, NOW, &current, false, Channel::Cli);
        assert!(failed.notice.is_none());
        assert_eq!(failed.state, s);
        for latest in ["0.2.0", "0.1.9", "0.4.0-rc.1", "garbage"] {
            let d = decide(&state(NOW, Some(latest)), NOW, &current, true, Channel::Cli);
            assert!(d.notice.is_none(), "{latest}");
        }
    }

    #[test]
    fn dev_builds_hear_about_a_newer_dev_build() {
        let dev = v("1.5.2-dev.abc1234");
        let with_dev = |latest: Option<&str>, dev_latest: &str| CheckState {
            dev_latest: Some(dev_latest.into()),
            ..state(NOW, latest)
        };
        // új commit a gördülő dev-kiadáson (új alapverzióval is): dev-értesítés
        for newer in ["1.5.2-dev.def5678", "1.6.0-dev.def5678"] {
            let d = decide(
                &with_dev(Some("1.5.1"), newer),
                NOW,
                &dev,
                true,
                Channel::Mcp,
            );
            assert_eq!(
                d.notice,
                Some(Notice {
                    version: v(newer),
                    dev: true
                }),
                "{newer}"
            );
        }
        // ugyanaz a commit, régebbi alap, nem dev-verzió: nincs
        for same in ["1.5.2-dev.abc1234", "1.5.1-dev.0000000", "1.5.3"] {
            let d = decide(&with_dev(None, same), NOW, &dev, true, Channel::Cli);
            assert!(d.notice.is_none(), "{same}");
        }
        // egy újabb stabil alapverzió elsőbbséget kap
        let d = decide(
            &with_dev(Some("1.6.0"), "1.6.0-dev.def5678"),
            NOW,
            &dev,
            true,
            Channel::Cli,
        );
        assert_eq!(d.notice, stable("1.6.0"));
        // stabil telepítésnél a dev-kiadás nem számít
        let d = decide(
            &with_dev(Some("1.5.2"), "1.6.0-dev.def5678"),
            NOW,
            &v("1.5.2"),
            true,
            Channel::Cli,
        );
        assert!(d.notice.is_none());
        // a dev-értesítés is csatornánként 4 óránként ismétlődik
        let first = decide(
            &with_dev(None, "1.6.0-dev.def5678"),
            NOW,
            &dev,
            true,
            Channel::Cli,
        );
        assert!(first.notice.is_some());
        assert!(
            decide(&first.state, NOW + 60, &dev, true, Channel::Cli)
                .notice
                .is_none()
        );
    }

    #[test]
    fn auto_update_is_attempted_at_most_every_six_hours() {
        let current = v("0.1.0");
        // még soha: próbálkozás, a két időbélyeg azonnal beírva
        let next = decide_auto(&CheckState::default(), NOW, &current).unwrap();
        assert_eq!((next.checked_at, next.auto_update_at), (NOW, Some(NOW)));
        // 6 órán belül nem újra — akkor sem, ha közben kiderült, hogy van újabb
        let tried = CheckState {
            latest: Some("0.2.0".into()),
            ..next
        };
        assert_eq!(decide_auto(&tried, NOW + CHECK - 1, &current), None);
        assert!(decide_auto(&tried, NOW + CHECK, &current).is_some());
        // visszaállított óra: lejártnak számít
        assert!(decide_auto(&tried, NOW - CHECK, &current).is_some());
    }

    #[test]
    fn auto_update_reuses_a_fresh_cache() {
        let current = v("0.1.0");
        // nemrég ellenőrizte (pl. a wrap háttér-ellenőrzése), nincs újabb: nincs hálózat
        for latest in [None, Some("0.1.0"), Some("0.0.9"), Some("0.2.0-rc.1")] {
            assert_eq!(
                decide_auto(&state(NOW - 60, latest), NOW, &current),
                None,
                "{latest:?}"
            );
        }
        // nemrég ellenőrizte, és van újabb: most frissít (a friss gyorsítótár nem tartja vissza)
        let next = decide_auto(&state(NOW - 60, Some("0.2.0")), NOW, &current).unwrap();
        assert_eq!(next.auto_update_at, Some(NOW));
        assert_eq!(next.latest.as_deref(), Some("0.2.0"));
        // régi gyorsítótár: újra megnézzük
        assert!(decide_auto(&state(NOW - CHECK, None), NOW, &current).is_some());
    }

    #[test]
    fn dev_builds_are_not_pulled_back_to_the_same_stable_base() {
        let dev = v("0.5.1-dev.23ed277");
        // ugyanaz az alapverzió (vagy régebbi): nincs értesítés, és az auto-update sem tér vissza a stabilra
        for latest in ["0.5.1", "0.5.0"] {
            assert!(
                decide(&state(NOW, Some(latest)), NOW, &dev, true, Channel::Cli)
                    .notice
                    .is_none()
            );
            assert_eq!(decide_auto(&state(NOW - 60, Some(latest)), NOW, &dev), None);
        }
        // újabb alapverzió: szól, és az auto-update (stabil csatorna) frissít
        let d = decide(&state(NOW, Some("0.5.2")), NOW, &dev, true, Channel::Cli);
        assert_eq!(d.notice, stable("0.5.2"));
        assert!(decide_auto(&state(NOW - 60, Some("0.5.2")), NOW, &dev).is_some());
    }
}
