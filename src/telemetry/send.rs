//! Minta: Command (egy beküldés mint egy zárolt, egyszeri művelet). Zárfájl (`telemetry.lock`: egyszerre csak egy
//! folyamat küld), az állapot újraolvasása, a törzs, egy POST 5 s időkorláttal, és csak HTTP 2xx után a napok
//! beküldöttnek jelölése. Újrapróbálás nincs (a következő futás próbálja, legkorábban egy óra múlva).

use std::fs::{OpenOptions, TryLockError};

use super::optin::{OptIn, SendOutcome};
use super::tier;
use super::transport::Sender;
use crate::stats::Day;

const LOCK_FILE: &str = "telemetry.lock";

pub(super) fn send_now(telemetry: &OptIn, sender: &dyn Sender, now: u64) -> SendOutcome {
    if !telemetry.env.allowed() || std::fs::create_dir_all(&telemetry.dir).is_err() {
        return SendOutcome::Skipped;
    }
    let Ok(lock) = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(telemetry.dir.join(LOCK_FILE))
    else {
        return SendOutcome::Skipped;
    };
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return SendOutcome::Skipped,
        Err(TryLockError::Error(_)) => {}
    }
    let mut consent = telemetry.consent();
    if !telemetry.due(&consent, now) {
        return SendOutcome::Skipped;
    }
    let today = Day::from_secs(now);
    let Some(tier) = tier::of(telemetry.verdict(&consent, today)) else {
        return SendOutcome::Skipped;
    };
    let days = tier.pending(&telemetry.store(), &consent, today);
    let body = match tier.body(&telemetry.store(), &days, false) {
        Ok(body) => body,
        Err(e) => return SendOutcome::Failed(e.to_string()),
    };
    consent.last_attempt = Some(now);
    let _ = telemetry.save(&consent);
    match sender.post(&telemetry.env.url, &body) {
        Ok(status) if (200..300).contains(&status) => {
            consent.last_sent_day = days.last().map(ToString::to_string);
            consent.last_send = Some(now);
            let _ = telemetry.save(&consent);
            SendOutcome::Sent(days.len())
        }
        Ok(status) => SendOutcome::Failed(format!("HTTP {status}")),
        Err(e) => SendOutcome::Failed(e),
    }
}
