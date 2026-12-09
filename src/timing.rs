//! Időmérő kampók (`CALLGRAPH_TIMING=1`): a projekt-szintű lekérdezések szakaszainak (bejárás, frissítés, elemzés,
//! tények betöltése, hívó-index, mentés, kirajzolás) ideje tömören az STDERR-re (az stdout sosem érintett).
//! A gráf-módok szakaszai: `call_graph` (az előre-irányú hívásgráf betöltése az oldalfájlból vagy építése; építéskor
//! a `call_graph_built <csomópontok>` sor is megjelenik), `pagerank` és `arch` (csak ha tényleg számolódik: a
//! megjegyzett eredménynél nincs sor), `graph_view` (a gráf-nézet egésze); a `--uses` / `field` szakaszai: `uses`,
//! `field`, `php_sites` (a PHP-fájlok mező-szkennere).
//! Kikapcsolva (alapból) nincs óraolvasás és nincs kimenet: a környezeti változót egyszer olvassuk.

use std::sync::OnceLock;
use std::time::Instant;

/// A környezeti változó neve.
pub(crate) const TIMING_ENV: &str = "CALLGRAPH_TIMING";

/// Be van-e kapcsolva a mérés (a folyamatban egyszer olvasva).
fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| is_on(std::env::var(TIMING_ENV).ok().as_deref()))
}

/// A változó értéke bekapcsolást jelent-e (`1` / `true` / `yes` / `on`).
fn is_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Egy mért szakasz: az eldobásakor írja ki a `timing <címke> <ms>ms` sort (kikapcsolva semmit).
pub(crate) struct Guard {
    label: &'static str,
    start: Option<Instant>,
}

impl Guard {
    /// A szakasz kezdete; `on == false` esetén semmit sem mér és nem ír.
    fn new(label: &'static str, on: bool) -> Self {
        Self {
            label,
            start: on.then(Instant::now),
        }
    }

    /// A kiírandó sor (`None`, ha a mérés ki van kapcsolva).
    fn line(&self) -> Option<String> {
        let start = self.start?;
        Some(format!(
            "timing {} {}ms",
            self.label,
            start.elapsed().as_millis()
        ))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(line) = self.line() {
            eprintln!("{line}");
        }
    }
}

/// Egy szakasz mérése a visszaadott őr eldobásáig (`let _t = timing::span("save");`).
pub(crate) fn span(label: &'static str) -> Guard {
    Guard::new(label, enabled())
}

/// Egy darabszám (pl. újraelemzett fájlok) kiírása `timing <címke> <n>` alakban, ha a mérés be van kapcsolva.
pub(crate) fn count(label: &'static str, n: usize) {
    if enabled() {
        eprintln!("timing {label} {n}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_is_silent_when_the_flag_is_off() {
        let off = Guard::new("walk", false);
        assert!(off.start.is_none());
        assert!(off.line().is_none());
    }

    #[test]
    fn the_guard_prints_a_compact_line_when_on() {
        let on = Guard::new("walk", true);
        let line = on.line().expect("a line when on");
        assert!(line.starts_with("timing walk "), "{line}");
        assert!(line.ends_with("ms"), "{line}");
    }

    #[test]
    fn only_truthy_values_turn_timing_on() {
        assert!(!is_on(None));
        assert!(!is_on(Some("0")));
        assert!(!is_on(Some("")));
        assert!(is_on(Some("1")));
        assert!(is_on(Some(" On ")));
    }
}
