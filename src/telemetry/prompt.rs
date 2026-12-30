//! Minta: Presenter (a felhasználónak szóló kérdések és ritka sorok). A `telemetry on` megerősítése (csak
//! terminálban), a régi „most nem” utáni egy emlékeztető és az agentnek szóló tipp.

use std::io::{BufRead, Write};

use super::consent::Choice;
use super::optin::{HINT_GAP, MAX_ASKS, MAX_HINTS, MIN_CALLS, OptIn, REMIND_AFTER, Tty};
use crate::stats::Day;

impl OptIn {
    /// `telemetry on`: csak interaktív terminálban, y/N megerősítéssel (agent nem kapcsolhatja be); `Ok(true)`, ha
    /// bekapcsolta, `Ok(false)`, ha nemet mondott; `Err`: nem interaktív / itt tiltott (a szöveg a hibaüzenet).
    pub(super) fn confirm_on(
        &self,
        tty: Tty,
        input: &mut dyn BufRead,
        err: &mut dyn Write,
        now: u64,
    ) -> Result<bool, String> {
        if !tty.interactive() {
            return Err(crate::t!(
                "telemetry on needs an interactive terminal: only the user can turn it on (run `callgraph.sh telemetry on` yourself in a terminal; an agent must not do it).",
                "A telemetry on interaktív terminált kér: csak a felhasználó kapcsolhatja be (futtasd magad terminálban: `callgraph.sh telemetry on`; agent ezt nem teheti meg)."
            )
            .to_owned());
        }
        if !self.env.allowed() {
            return Err(crate::t!(
                "Sending is blocked here (CALLGRAPH_TELEMETRY=0, CALLGRAPH_STATS=0, CI, or not a skill install).",
                "A beküldés itt tiltva (CALLGRAPH_TELEMETRY=0, CALLGRAPH_STATS=0, CI, vagy nem skill-telepítés)."
            )
            .to_owned());
        }
        let _ = write!(
            err,
            "{}",
            crate::t!(
                "Also send the detailed daily counts (closed days, the same banded numbers as `callgraph.sh stats`, instead of the basic rates; preview after turning on: callgraph.sh telemetry preview)? [y/N]: ",
                "Menjenek a részletes napi számok is (lezárt napok, ugyanazok a sávos számok, mint a `callgraph.sh stats`-ban, az alap-arányok helyett; előnézet bekapcsolás után: callgraph.sh telemetry preview)? [i/N]: "
            )
        );
        let _ = err.flush();
        let mut answer = String::new();
        let _ = input.read_line(&mut answer);
        if !matches!(
            answer.trim().to_ascii_lowercase().as_str(),
            "y" | "yes" | "i" | "igen"
        ) {
            return Ok(false);
        }
        self.decide(Choice::Yes, now).map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// A „most nem” utáni egyetlen emlékeztető a `stats` kimenetében (~14 nap múlva); megjelenéskor számolja.
    pub(super) fn stats_hint(&self, now: u64) -> Option<String> {
        let mut consent = self.consent();
        let due = self.env.allowed()
            && consent.notice_day.is_none()
            && consent.choice == Some(Choice::Later)
            && consent.asked_count < MAX_ASKS
            && consent
                .decided_at
                .is_some_and(|t| now.saturating_sub(t) >= REMIND_AFTER);
        if !due {
            return None;
        }
        consent.asked_count += 1;
        self.save(&consent).ok()?;
        Some(
            crate::t!(
                "Sharing the detailed counts would help improve callgraph: callgraph.sh telemetry preview (what would be sent) · telemetry on (send) · telemetry off (send nothing)\n",
                "Ha a részletes számokat is megosztod, az segít jobbá tenni a callgraph-ot: callgraph.sh telemetry preview (mi menne el) · telemetry on (beküldés) · telemetry off (semmi ne menjen)\n"
            )
            .to_owned(),
        )
    }

    /// Ritka sor az AGENTNEK, hogy szóljon a felhasználónak (csak nem döntött / „most nem” állapotban, naponta
    /// legfeljebb egyszer, összesen korlátozva, elég rögzített hívás után); megjelenéskor számolja.
    pub(super) fn agent_hint(&self, now: u64) -> Option<String> {
        let mut consent = self.consent();
        // csak skill-telepítésnél (a sor a `callgraph.sh`-t nevezi meg), és amíg ember nem látta a tájékoztatást
        if !self.env.allowed()
            || self.env.stats.data.is_some()
            || consent.notice_day.is_some()
            || !consent.open()
            || consent.hint_count >= MAX_HINTS
        {
            return None;
        }
        if consent
            .hint_at
            .is_some_and(|t| now.saturating_sub(t) < HINT_GAP)
        {
            return None;
        }
        let today = Day::from_secs(now);
        let calls = self
            .store()
            .totals(today.minus(crate::stats::store::RETENTION_DAYS), today)
            .calls();
        if calls < MIN_CALLS {
            return None;
        }
        consent.hint_count += 1;
        consent.hint_at = Some(now);
        self.save(&consent).ok()?;
        Some(hint_text())
    }
}

/// Az agentnek szóló sor szövege.
fn hint_text() -> String {
    crate::t!(
        "ℹ tell the user: callgraph sends anonymous daily rates once they have seen the notice (`callgraph.sh telemetry notice` in their terminal); the detailed counts (no code, no paths, no names) would show which answers save the most tokens. Review: callgraph.sh telemetry preview · detailed, in a terminal: callgraph.sh telemetry on (do not turn it on yourself) · off: callgraph.sh telemetry off",
        "ℹ szólj a felhasználónak: a callgraph névtelen napi arányokat küld, miután látta a tájékoztatást (`callgraph.sh telemetry notice` a saját termináljában); a részletes számokból (se kód, se út, se név) derülne ki, mely válaszok spórolnak a legtöbb tokent. Előnézet: callgraph.sh telemetry preview · részletes, terminálban: callgraph.sh telemetry on (magadtól ne kapcsold be) · kikapcsolás: callgraph.sh telemetry off"
    )
    .to_owned()
}

/// A döntés visszaigazolása.
pub(crate) fn decided_line(choice: Choice) -> &'static str {
    match choice {
        Choice::Yes => crate::t!(
            "Telemetry on: the detailed counts of closed days are sent once a day in the background. Off: callgraph.sh telemetry off",
            "Telemetria bekapcsolva: a lezárt napok részletes számai naponta egyszer, a háttérben mennek el. Kikapcsolás: callgraph.sh telemetry off"
        ),
        Choice::Later => crate::t!(
            "Not now — asking once more later. Decide any time: callgraph.sh telemetry on|off",
            "Most nem — később még egyszer rákérdez. Bármikor dönthetsz: callgraph.sh telemetry on|off"
        ),
        Choice::Never | Choice::Off => crate::t!(
            "Telemetry off — nothing is sent, and it will not ask again.",
            "Telemetria kikapcsolva — semmi nem megy el, és többet nem kérdez."
        ),
    }
}
