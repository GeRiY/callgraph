//! A részletes szint: a 2-es sémájú törzs (`payload.rs`), változatlanul — aki bekapcsolta, erre mondott igent.

use super::{Tier, to_json};
use crate::stats::{Day, StatsStore};
use crate::telemetry::payload;

pub(super) struct Detailed;

impl Tier for Detailed {
    fn body(&self, store: &StatsStore, days: &[Day], pretty: bool) -> serde_json::Result<String> {
        to_json(&payload::build(store, days), pretty)
    }
}
