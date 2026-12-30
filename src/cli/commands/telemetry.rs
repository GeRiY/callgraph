//! `callgraph telemetry on|off|status|preview|reset|notice` — a névtelen napi statisztika kapcsolói (`telemetry`).
//! Az `on` (részletes szint) csak interaktív terminálban, y/N megerősítéssel működik (agent nem kapcsolhatja be).
//! Belső alparancs: `send` (a leválasztott háttér-beküldés).

use std::io::Write;

use crate::cli::{Command, TelemetryAction};
use crate::error::{CallgraphError, Result};
use crate::skill::SkillHome;
use crate::telemetry::{Choice, SendOutcome, Telemetry, Tty, command_name, decided_line, now_secs};

/// A `telemetry` parancs.
pub struct TelemetryCommand {
    action: TelemetryAction,
    home: SkillHome,
}

impl TelemetryCommand {
    pub fn new(action: TelemetryAction, home: SkillHome) -> Self {
        Self { action, home }
    }
}

impl Command for TelemetryCommand {
    fn run(&self, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32> {
        let telemetry = Telemetry::from_env(&self.home);
        let now = now_secs();
        match self.action {
            TelemetryAction::Status => write!(out, "{}", telemetry.status(now))?,
            TelemetryAction::Preview => writeln!(out, "{}", telemetry.preview(now))?,
            TelemetryAction::Reset => {
                telemetry.reset(now)?;
                let cmd = command_name();
                writeln!(
                    out,
                    "{}",
                    crate::tf!(
                        "telemetry: reset — back to the default (basic statistics after the notice; detailed: {cmd} telemetry on)",
                        "telemetry: visszaállítva — újra az alapállapot (a tájékoztatás után alap statisztika; részletes: {cmd} telemetry on)"
                    )
                )?;
            }
            TelemetryAction::Off => {
                telemetry.decide(Choice::Off, now)?;
                writeln!(out, "{}", decided_line(Choice::Off))?;
            }
            TelemetryAction::On => {
                let stdin = std::io::stdin();
                let on = telemetry
                    .confirm_on(Tty::from_process(), &mut stdin.lock(), err, now)
                    .map_err(CallgraphError::Usage)?;
                let line = if on {
                    decided_line(Choice::Yes)
                } else {
                    let unchanged = crate::t!("Nothing changed.", "Nem változott semmi.");
                    unchanged.to_owned()
                };
                writeln!(out, "{line}")?;
            }
            // a leválasztott háttérfolyamatban fut (null stdout/stderr); kézzel futtatva látszik az eredmény
            TelemetryAction::Send => match telemetry.send_detailed(now) {
                SendOutcome::Sent(days) => writeln!(out, "telemetry: sent {days} day(s)")?,
                SendOutcome::Failed(reason) => writeln!(err, "telemetry: {reason}")?,
                SendOutcome::Skipped => {
                    let why = telemetry.skip_reason(now);
                    writeln!(
                        out,
                        "{}",
                        crate::tf!(
                            "telemetry: nothing sent — {why}",
                            "telemetry: semmi nem ment el — {why}"
                        )
                    )?;
                }
            },
            TelemetryAction::Notice => {
                // kifejezett kérésre a szöveg mindig látszik; látottnak csak a valódi terminálos kiírás számít
                let terminal = Tty::from_process().stderr;
                if !telemetry.notice(terminal, now, err) {
                    writeln!(out, "{}", Telemetry::notice_text())?;
                    if let Some(note) = telemetry.notice_note(terminal, now) {
                        writeln!(out, "{note}")?;
                    }
                }
            }
        }
        Ok(0)
    }
}
