//! Minta: Builder. A napi ping query-je a döntésből (Policy), az állapotból és a sávokból — tiszta függvények, a
//! pontos szövegek aranytesztben (`daily_tests.rs`). Azonosító, név, út, szöveg nincs benne.

use super::bands::{AgeBand, CallsBand, Days30Band};
use super::install::InstallMode;
use super::policy::PingVerdict;
use super::state::State;
use crate::update::usage::civil;

/// Honnan jön a használat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Via {
    Cli,
    Mcp,
}

impl Via {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Mcp => "mcp",
        }
    }
}

/// Új telepítés, első a héten, első a hónapban.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Flags {
    new: bool,
    week: bool,
    month: bool,
}

/// Az ISO-hét sorszáma (hétfőtől vasárnapig; 1970-01-01 csütörtök volt).
fn week_index(days: i64) -> i64 {
    (days + 3).div_euclid(7)
}

/// A hónap sorszáma (év·12 + hónap).
fn month_index(days: i64) -> i64 {
    let (y, m, _) = civil(days);
    y * 12 + i64::from(m)
}

/// Kell-e ma küldeni, és milyen jelzőkkel: csak ha az utolsó ping nem ma volt (a visszaállított óra is új napnak
/// számít, a jelzők ilyenkor is a naptár szerint jönnek).
fn decide(last: Option<i64>, today: i64) -> Option<Flags> {
    if last == Some(today) {
        return None;
    }
    Some(Flags {
        new: last.is_none(),
        week: last.is_none_or(|l| week_index(l) != week_index(today)),
        month: last.is_none_or(|l| month_index(l) != month_index(today)),
    })
}

/// Egy küldendő ping és a vele elkönyvelendő állapot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Plan {
    pub(super) query: String,
    pub(super) next: State,
}

/// A ping a telepítésre állandó részei.
#[derive(Debug, Clone, Copy)]
pub(super) struct Query<'a> {
    pub(super) version: &'a str,
    pub(super) platform: &'a str,
    pub(super) inst: InstallMode,
}

impl Query<'_> {
    /// A mai első használat pingje; `None`, ha tiltott, vagy ma már elment. `calls(nap)`: a helyi statisztika
    /// hívás-száma — csak akkor kérdezi, ha küld.
    pub(super) fn plan(
        &self,
        verdict: PingVerdict,
        state: &State,
        today: i64,
        via: Via,
        calls: &dyn Fn(i64) -> u64,
    ) -> Option<Plan> {
        let mut next = state.clone();
        let query = match verdict {
            PingVerdict::Off(_) => return None,
            PingVerdict::CiOnly => {
                if state.ci == Some(today) {
                    return None;
                }
                next.ci = Some(today);
                format!("{}&ci=1", self.base())
            }
            PingVerdict::Send => {
                let flags = decide(state.last, today)?;
                next.record(today);
                self.normal(via, flags, state, today, calls)
            }
        };
        Some(Plan { query, next })
    }

    fn base(&self) -> String {
        format!("v={}&p={}", encode(self.version), self.platform)
    }

    fn normal(
        &self,
        via: Via,
        flags: Flags,
        state: &State,
        today: i64,
        calls: &dyn Fn(i64) -> u64,
    ) -> String {
        let age = match (state.first, state.last) {
            (Some(first), _) => AgeBand::from(Some(today - first)),
            (None, None) => AgeBand::Zero,
            (None, Some(_)) => AgeBand::Old,
        };
        let active = |span: i64| {
            state
                .days
                .iter()
                .filter(|d| (today - span..today).contains(*d))
                .count()
        };
        let used = state.last.filter(|last| *last < today).map_or(0, calls);
        format!(
            "{}&via={}&n={}&w={}&m={}&inst={}&age={}&d7={}&d30={}&c={}",
            self.base(),
            via.as_str(),
            u8::from(flags.new),
            u8::from(flags.week),
            u8::from(flags.month),
            self.inst.label(),
            encode(age.label()),
            active(7),
            Days30Band::from(active(30)).label(),
            encode(CallsBand::from(used).label()),
        )
    }
}

/// A `+` a query-ben szóközt jelentene.
fn encode(value: &str) -> String {
    value.replace('+', "%2B")
}

/// Csak a ping saját query-je mehet ki: ismert kulcsok, rövid, egyszerű értékek.
pub(super) fn is_ping_query(query: &str) -> bool {
    query.len() <= 200
        && query.split('&').all(|pair| {
            pair.split_once('=').is_some_and(|(k, v)| {
                matches!(
                    k,
                    "v" | "p"
                        | "via"
                        | "n"
                        | "w"
                        | "m"
                        | "inst"
                        | "age"
                        | "d7"
                        | "d30"
                        | "c"
                        | "ci"
                ) && !v.is_empty()
                    && v.replace("%2B", "")
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::usage::parse_day;

    fn day(text: &str) -> i64 {
        parse_day(text).unwrap()
    }

    #[test]
    fn first_check_ever_sets_every_flag() {
        let flags = decide(None, day("2026-11-12")).unwrap();
        assert_eq!(
            flags,
            Flags {
                new: true,
                week: true,
                month: true
            }
        );
    }

    #[test]
    fn same_day_sends_nothing() {
        assert_eq!(decide(Some(day("2026-11-12")), day("2026-11-12")), None);
    }

    #[test]
    fn next_day_same_week_and_month() {
        let flags = decide(Some(day("2026-11-10")), day("2026-11-12")).unwrap();
        assert_eq!(
            flags,
            Flags {
                new: false,
                week: false,
                month: false
            }
        );
    }

    #[test]
    fn week_boundary_is_monday() {
        // 2026-11-15 vasárnap, 2026-11-16 hétfő
        let sunday_to_monday = decide(Some(day("2026-11-15")), day("2026-11-16")).unwrap();
        assert!(sunday_to_monday.week && !sunday_to_monday.month);
        let monday_to_sunday = decide(Some(day("2026-11-16")), day("2026-11-22")).unwrap();
        assert!(!monday_to_sunday.week);
    }

    #[test]
    fn month_and_year_boundaries() {
        let new_month = decide(Some(day("2026-10-31")), day("2026-11-01")).unwrap();
        assert!(new_month.month && !new_month.new);
        // 2026-12-31 csütörtök és 2027-01-01 péntek ugyanazon az ISO-héten: új hónap, nem új hét
        let new_year = decide(Some(day("2026-12-31")), day("2027-01-01")).unwrap();
        assert!(new_year.month && !new_year.week);
    }

    #[test]
    fn clock_set_back_counts_as_a_new_day() {
        let flags = decide(Some(day("2026-11-20")), day("2026-11-12")).unwrap();
        assert!(!flags.new && flags.week);
    }

    #[test]
    fn only_the_ping_query_passes() {
        assert!(is_ping_query("v=0.9.4&p=linux-x86_64&via=cli&n=1&w=0&m=1"));
        assert!(is_ping_query(
            "v=0.9.4-dev.abc1234&p=darwin-arm64&via=mcp&n=0&w=0&m=0&inst=manual&age=90%2B&d7=7&d30=16-30&c=200%2B"
        ));
        assert!(is_ping_query("v=0.9.4&p=darwin-arm64&ci=1"));
        for bad in [
            "",
            "v=0.9.4&id=123",
            "v=0.9.4&p=/home/user",
            "v=a b",
            "v=%2F",
            "v=0.9.4&p=x&via=cli&n=1&w=0&m=1&x=1",
            "v=",
            &"v=1&".repeat(60),
        ] {
            assert!(!is_ping_query(bad), "{bad}");
        }
    }
}
