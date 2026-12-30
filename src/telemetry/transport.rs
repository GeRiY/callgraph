//! Minta: Adapter. A hálózat a program felé két kis trait mögött: a napi ping (`PingSender`: a CLI leválasztott
//! gyerekfolyamata, az MCP háttérszála, a teszt rögzítője) és a részletes csomag POST-ja (`Sender`). Két trait,
//! mert az egyik „tűzd ki és felejtsd el” GET, a másik a választ váró POST.

use std::time::Duration;

use crate::update::{BACKGROUND_TIMEOUT, Fetcher, HttpFetcher};

/// A napi ping címe.
pub(super) const CHECK_URL: &str = "https://check.callgraph.eu/v1/check";
/// A háttér-gyerek parancsa (a query-t a `--background` után kapja).
const BACKGROUND_COMMAND: &str = "usage-check";

/// A napi ping elküldése.
pub(super) trait PingSender: Send + Sync {
    fn send(&self, query: String);
}

/// CLI: leválasztott gyerekfolyamat (`callgraph usage-check --background <query>`), hogy a parancs ne várjon.
pub(super) struct DetachedSender;

impl PingSender for DetachedSender {
    fn send(&self, query: String) {
        crate::update::check::spawn_detached([BACKGROUND_COMMAND, "--background", query.as_str()]);
    }
}

/// MCP: háttérszál (a szerver hosszan fut), rövid időkorláttal.
pub(super) struct ThreadSender;

impl PingSender for ThreadSender {
    fn send(&self, query: String) {
        let _ = std::thread::Builder::new()
            .name("usage-check".into())
            .spawn(move || send_now(&HttpFetcher::new(BACKGROUND_TIMEOUT), &query));
    }
}

/// Kikapcsolt példányhoz.
pub(super) struct NoSender;

impl PingSender for NoSender {
    fn send(&self, _query: String) {}
}

/// Teszt: csak megjegyzi a query-ket.
#[cfg(test)]
#[derive(Clone, Default)]
pub(super) struct Recording(pub(super) std::sync::Arc<std::sync::Mutex<Vec<String>>>);

#[cfg(test)]
impl PingSender for Recording {
    fn send(&self, query: String) {
        self.0.lock().unwrap().push(query);
    }
}

/// A kérés tényleges elküldése; minden hibát elnyel (nincs újrapróbálás: a nap már elkönyvelve).
pub(super) fn send_now(fetcher: &dyn Fetcher, query: &str) {
    let _ = fetcher.get(&format!("{CHECK_URL}?{query}"), 1024);
}

/// A HTTP-küldő (DI: a tesztek helyi szervert vagy hamisítványt adnak).
pub(super) trait Sender {
    /// A válasz HTTP-státusza, vagy a hálózati hiba szövege.
    fn post(&self, url: &str, body: &str) -> Result<u16, String>;
}

/// Az éles küldő: ureq (rustls), 5 s időkorlát, átirányítás nélkül.
pub(super) struct HttpSender;

/// A teljes kérés időkorlátja.
const TIMEOUT: Duration = Duration::from_secs(5);

impl Sender for HttpSender {
    fn post(&self, url: &str, body: &str) -> Result<u16, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("callgraph-telemetry")
            .build()
            .into();
        agent
            .post(url)
            .header("Content-Type", "application/json")
            .send(body)
            .map(|response| response.status().as_u16())
            .map_err(|e| e.to_string())
    }
}
