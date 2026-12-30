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
            let cmd = crate::telemetry::command_name();
            return Err(crate::tf!(
                "telemetry on needs an interactive terminal: only the user can turn it on (run `{cmd} telemetry on` yourself in a terminal; an agent must not do it).",
                "A telemetry on interaktív terminált kér: csak a felhasználó kapcsolhatja be (futtasd magad terminálban: `{cmd} telemetry on`; agent ezt nem teheti meg)."
            ));
        }
        if !self.env.allowed() {
            return Err(crate::t!(
                "Sending is blocked here (CALLGRAPH_TELEMETRY=0, CALLGRAPH_STATS=0, CI, or not a skill install).",
                "A beküldés itt tiltva (CALLGRAPH_TELEMETRY=0, CALLGRAPH_STATS=0, CI, vagy nem skill-telepítés)."
            )
            .to_owned());
        }
        let cmd = crate::telemetry::command_name();
        let _ = write!(
            err,
            "{}",
            crate::tf!(
                "Also send the detailed daily counts (closed days, the same banded numbers as `{cmd} stats`, instead of the basic rates; preview after turning on: {cmd} telemetry preview)? [y/N]: ",
                "Menjenek a részletes napi számok is (lezárt napok, ugyanazok a sávos számok, mint a `{cmd} stats`-ban, az alap-arányok helyett; előnézet bekapcsolás után: {cmd} telemetry preview)? [i/N]: "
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
        let cmd = crate::telemetry::command_name();
        Some(crate::tf!(
            "Sharing the detailed counts would help improve callgraph: {cmd} telemetry preview (what would be sent) · telemetry on (send) · telemetry off (send nothing)\n",
            "Ha a részletes számokat is megosztod, az segít jobbá tenni a callgraph-ot: {cmd} telemetry preview (mi menne el) · telemetry on (beküldés) · telemetry off (semmi ne menjen)\n"
        ))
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
    let cmd = crate::telemetry::command_name();
    crate::tf!(
        "ℹ tell the user: callgraph sends anonymous daily rates once they have seen the notice (`{cmd} telemetry notice` in their terminal); the detailed counts (no code, no paths, no names) would show which answers save the most tokens. Review: {cmd} telemetry preview · detailed, in a terminal: {cmd} telemetry on (do not turn it on yourself) · off: {cmd} telemetry off",
        "ℹ szólj a felhasználónak: a callgraph névtelen napi arányokat küld, miután látta a tájékoztatást (`{cmd} telemetry notice` a saját termináljában); a részletes számokból (se kód, se út, se név) derülne ki, mely válaszok spórolnak a legtöbb tokent. Előnézet: {cmd} telemetry preview · részletes, terminálban: {cmd} telemetry on (magadtól ne kapcsold be) · kikapcsolás: {cmd} telemetry off"
    )
}

/// A döntés visszaigazolása.
pub(crate) fn decided_line(choice: Choice) -> String {
    let cmd = crate::telemetry::command_name();
    match choice {
        Choice::Yes => crate::tf!(
            "Telemetry on: the detailed counts of closed days are sent once a day in the background. Off: {cmd} telemetry off",
            "Telemetria bekapcsolva: a lezárt napok részletes számai naponta egyszer, a háttérben mennek el. Kikapcsolás: {cmd} telemetry off"
        ),
        Choice::Later => crate::tf!(
            "Not now — asking once more later. Decide any time: {cmd} telemetry on|off",
            "Most nem — később még egyszer rákérdez. Bármikor dönthetsz: {cmd} telemetry on|off"
        ),
        Choice::Never | Choice::Off => crate::tf!(
            "Telemetry off — no statistics packet, no daily count; update checks go straight to GitHub. Local counts stay on this machine (off: CALLGRAPH_STATS=0 · clear: {cmd} stats --clear). Back to the default: {cmd} telemetry reset",
            "Telemetria kikapcsolva — nincs statisztika-csomag, nincs napi számlálás; a frissítés-keresés közvetlenül a GitHubra megy. A helyi számlálók a gépen maradnak (kikapcsolás: CALLGRAPH_STATS=0 · törlés: {cmd} stats --clear). Vissza az alapállapotba: {cmd} telemetry reset"
        ),
    }
}
