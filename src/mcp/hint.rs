//! A beküldés-tipp az MCP-ben (mint az új-verzió értesítés): munkamenetenként legfeljebb egyszer, az első sikeres
//! eszköz-eredmény végén, ha a `stats::telemetry::Telemetry::agent_hint` szerint esedékes (ritka, a felhasználó
//! dönt). Mellette a beküldés időzítése: induláskor és óránként egy esedékességi vizsgálat (`maybe_spawn`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::runner::{Decorated, QueryRunner, push_line};
use crate::skill::SkillHome;
use crate::stats::telemetry::{Telemetry, now_secs};

/// A szerver végrehajtója a tippel; tiltott telemetriánál (CI, `CALLGRAPH_STATS=0`, `CALLGRAPH_TELEMETRY=0`)
/// változatlan. Elindítja az óránkénti beküldés-vizsgálatot is.
pub(crate) fn with_hint(runner: Arc<dyn QueryRunner>, home: &SkillHome) -> Arc<dyn QueryRunner> {
    if !Telemetry::from_env(home).env().allowed() {
        return runner;
    }
    let scheduled = home.clone();
    let _ = std::thread::Builder::new()
        .name("callgraph-telemetry".into())
        .spawn(move || {
            loop {
                Telemetry::from_env(&scheduled).maybe_spawn(now_secs());
                std::thread::sleep(Duration::from_secs(60 * 60));
            }
        });
    Arc::new(Decorated::new(runner, {
        let home = home.clone();
        let pending = AtomicBool::new(true);
        move |mut text: String| {
            if !pending.swap(false, Ordering::AcqRel) {
                return text;
            }
            if let Some(line) = Telemetry::from_env(&home).agent_hint(now_secs()) {
                push_line(&mut text, &line);
            }
            text
        }
    }))
}
