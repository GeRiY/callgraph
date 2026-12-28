//! A `git log` olvasása: egyetlen folyamat, adatfolyam-szerűen (időkorláttal), a `-z` kimenet értelmezése, az
//! átnevezések összevonása (a mai útra), a nagy commitok kihagyása.
//!
//! Az útvonalak a projekt-gyökérhez viszonyítottak (`--relative`: a gyökér a git-gyökér almappája is lehet),
//! `/`-jelekkel. Szerzői adat nem kerül ki a gitből (a formátum csak az időbélyeget kéri).

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use super::store::Commit;
use crate::io::git;

/// Ennyinél több fájlt módosító commit (tömeges átformázás, import) nem számít.
pub(super) const MAX_FILES: usize = 30;
/// Legfeljebb ennyi commit (és `WINDOW_YEARS` év) fele.
pub(super) const MAX_COMMITS: usize = 5000;
/// A bányászott időablak (másodperc): 2 év.
pub(super) const WINDOW_SECS: i64 = 2 * 365 * 24 * 3600;
/// Ennyi ideig olvassuk a git kimenetét; utána a már olvasott commitokkal dolgozunk tovább.
const BUDGET: Duration = Duration::from_secs(2);

/// A commit-fejléc jelölője a kimenetben.
const MARK: char = '\u{1}';

/// Az értelmezett napló: a commitok az újtól a régi felé, és a `régi út → mai út` átnevezések.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Parsed {
    pub commits: Vec<Commit>,
    pub aliases: HashMap<String, String>,
}

/// A `HEAD` commit azonosítója; `None`, ha nincs git / repo / commit.
pub(super) fn head(root: &Path) -> Option<String> {
    let bytes = git::output(root, &["rev-parse", "--verify", "-q", "HEAD"]).ok()?;
    let sha = String::from_utf8_lossy(&bytes).trim().to_owned();
    (sha.len() >= 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sha)
}

/// A `sha` őse-e a `HEAD`-nek (a rebase / force-push / csonkolt történet után nem az).
pub(super) fn is_ancestor(root: &Path, sha: &str) -> bool {
    if sha.is_empty() || sha.starts_with('-') {
        return false;
    }
    git::command(root)
        .args(["merge-base", "--is-ancestor", sha, "HEAD"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A követett fájlok (a gyökérhez viszonyítva, `/`-es úttal): a `.gitignore`-ozott és a már törölt fájlok nem.
pub(super) fn tracked(root: &Path) -> Option<HashSet<String>> {
    let bytes = git::output(root, &["ls-files", "-z"]).ok()?;
    Some(
        String::from_utf8_lossy(&bytes)
            .split('\0')
            .filter(|path| !path.is_empty() && !foreign(path))
            .map(|path| path.replace('\\', "/"))
            .collect(),
    )
}

/// Vendor / `node_modules` alatti út: nem a projekt saját fájlja.
fn foreign(path: &str) -> bool {
    path.split('/')
        .any(|part| part == "vendor" || part == "node_modules")
}

/// A napló a `since..HEAD` tartományra (`None`: az egész, a korlátok szerint). `None`, ha a git nem fut.
pub(super) fn log(root: &Path, since: Option<&str>) -> Option<Parsed> {
    let count = MAX_COMMITS.to_string();
    let range = since.map_or_else(|| "HEAD".to_owned(), |sha| format!("{sha}..HEAD"));
    let mut child = git::command(root)
        .args([
            "log",
            "--no-merges",
            "--name-status",
            "-M",
            "-z",
            "--relative",
            "--since=2.years.ago",
            "--format=%x01%ct",
            "-n",
            count.as_str(),
            range.as_str(),
            "--",
            ".",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 1 << 16];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + BUDGET;
    let mut data: Vec<u8> = Vec::new();
    let mut cut = false;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(chunk) => data.extend_from_slice(&chunk),
            Err(RecvTimeoutError::Timeout) => {
                cut = true;
                break;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if cut {
        // az időkorlát: a már olvasott rész marad (az utolsó, félbemaradt commit nélkül)
        let _ = child.kill();
        let _ = child.wait();
        let mut parsed = parse(&data);
        parsed.commits.pop();
        return Some(parsed);
    }
    let status = child.wait().ok()?;
    status.success().then(|| parse(&data))
}

/// Egy állapot-token (`A`, `M`, `D`, `T`, `U`, `R087`, `C100`): a betű és a hozzá tartozó útvonalak száma.
fn status_paths(token: &str) -> Option<usize> {
    let mut chars = token.chars();
    let kind = chars.next()?;
    if !kind.is_ascii_uppercase() || !chars.all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(if matches!(kind, 'R' | 'C') { 2 } else { 1 })
}

/// A `git log --name-status -M -z --format=%x01%ct` kimenet értelmezése. A commitok az újtól a régi felé jönnek:
/// egy átnevezés (`R`) a régi úthoz a (mai) új utat rendeli, a régebbi commitokban a régi út helyére a mai kerül.
pub(super) fn parse(bytes: &[u8]) -> Parsed {
    let text = String::from_utf8_lossy(bytes);
    let mut tokens: Vec<&str> = Vec::new();
    for token in text.split('\0') {
        match token.rsplit_once(MARK) {
            // a fejléc `\x01<idő>`, utána (a -z ellenére) újsor is jöhet az első állapot-tokennel
            Some((_, header)) => match header.split_once('\n') {
                Some((time, rest)) => {
                    tokens.push("\u{1}");
                    tokens.push(time);
                    if !rest.is_empty() {
                        tokens.push(rest);
                    }
                }
                None => {
                    tokens.push("\u{1}");
                    tokens.push(header);
                }
            },
            None => tokens.push(token.trim_start_matches('\n')),
        }
    }
    let mut parsed = Parsed::default();
    let mut current: Option<(i64, Vec<String>)> = None;
    let mut at = 0;
    while at < tokens.len() {
        let token = tokens[at];
        at += 1;
        if token == "\u{1}" {
            finish(current.take(), &mut parsed);
            let time = tokens.get(at).and_then(|t| t.trim().parse::<i64>().ok());
            at += 1;
            current = time.map(|time| (time, Vec::new()));
            continue;
        }
        let Some(files) = current.as_mut().map(|(_, files)| files) else {
            continue;
        };
        let Some(paths) = status_paths(token) else {
            continue;
        };
        if paths == 2 {
            let (Some(old), Some(new)) = (tokens.get(at), tokens.get(at + 1)) else {
                break;
            };
            at += 2;
            let now = resolve(&parsed.aliases, new);
            if token.starts_with('R') {
                parsed.aliases.insert((*old).to_owned(), now.clone());
            }
            files.push(now);
        } else {
            let Some(path) = tokens.get(at) else { break };
            at += 1;
            files.push(resolve(&parsed.aliases, path));
        }
    }
    finish(current.take(), &mut parsed);
    parsed
}

/// A mai út: az átnevezések szerint, ha a régi út már átkerült.
fn resolve(aliases: &HashMap<String, String>, path: &str) -> String {
    aliases
        .get(path)
        .cloned()
        .unwrap_or_else(|| path.replace('\\', "/"))
}

/// Egy kész commit felvétele: a nagy (tömeges) és az üres nem kerül be.
fn finish(commit: Option<(i64, Vec<String>)>, parsed: &mut Parsed) {
    let Some((ts, mut files)) = commit else {
        return;
    };
    if files.is_empty() || files.len() > MAX_FILES {
        return;
    }
    files.sort();
    files.dedup();
    parsed.commits.push(Commit { ts, files });
}
