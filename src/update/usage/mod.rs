//! A frissítés / letöltés saját címei (update.callgraph.eu) és a kis UTC-naptár segédfüggvények. A napi ping a
//! `telemetry` modulban van.
//!
//! **Frissítés**: a legutóbbi kiadás forrásláncának első eleme `update.callgraph.eu/v1/latest` (ugyanolyan
//! `Location`-t ad, mint a GitHub), a zip letöltése `update.callgraph.eu/v1/download/<tag>/<asset>`; hiba esetén
//! közvetlenül a GitHub. A `SHA256SUMS` mindig közvetlenül a GitHubról jön.

/// A frissítés-szolgáltatás alapcíme (`/latest`, `/download/<tag>/<asset>`).
pub(crate) const UPDATE_BASE: &str = "https://update.callgraph.eu/v1";
/// A kiadások közvetlen GitHub-címe (a tartalék letöltéshez).
const GITHUB_RELEASES: &str = "https://github.com/GeRiY/callgraph/releases";
/// UTC-nap sorszáma 1970-01-01 óta.
pub(crate) fn day_number(unix_secs: u64) -> i64 {
    (unix_secs / 86_400) as i64
}

/// A nap sorszámából (év, hónap, nap) — Howard Hinnant `civil_from_days` algoritmusa.
pub(crate) fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// `YYYY-MM-DD` → a nap sorszáma (az állapotfájlhoz); érvénytelen szövegre `None`.
pub(crate) fn parse_day(text: &str) -> Option<i64> {
    let mut parts = text.trim().splitn(3, '-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // days_from_civil (Howard Hinnant); a visszaalakítás kiszűri a nem létező napot (pl. 02-30)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (civil(days) == (year, month, day)).then_some(days)
}

/// A nap sorszáma `YYYY-MM-DD` alakban.
pub(crate) fn format_day(days: i64) -> String {
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}
/// A frissítés-ellenőrzés saját címe (a forráslánc első eleme).
pub(crate) fn latest_url(version: &str, platform: &str) -> String {
    format!("{UPDATE_BASE}/latest?v={version}&p={platform}")
}

/// A frissítés letöltésének saját címe.
pub(crate) fn download_url(tag: &str, asset: &str, version: &str) -> String {
    format!("{UPDATE_BASE}/download/{tag}/{asset}?k=update&v={version}")
}

/// A saját letöltési cím közvetlen GitHub-megfelelője (tartalék, ha a saját cím hibázik); más címre `None`.
pub(crate) fn direct_download_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix(UPDATE_BASE)?.strip_prefix("/download/")?;
    let path = rest.split(['?', '#']).next()?;
    let (tag, asset) = path.split_once('/')?;
    if tag.is_empty() || asset.is_empty() || asset.contains('/') {
        return None;
    }
    Some(if tag == "latest" {
        format!("{GITHUB_RELEASES}/latest/download/{asset}")
    } else {
        format!("{GITHUB_RELEASES}/download/{tag}/{asset}")
    })
}

#[cfg(test)]
mod tests;
