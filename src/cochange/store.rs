//! A `.callgraph/cochange.bin` oldalfájl: a `graph/persist.rs` mintájára (saját fejléc, MessagePack + LZ4), de
//! a `facts.bin` formátumától (`FORMAT_VERSION`) független. Fejléc: `CGC1`, verzió, a futó build verziója; a
//! tartalom a utolsóként bányászott `HEAD`, a (rövid) commit-lista és a belőle számolt párok. Szerzői adat nincs benne.
//! Bármi eltérés (más build / verzió, csonka, sérült fájl) → `None`, a hívó csendben újrabányászik.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use super::mine::{MAX_COMMITS, WINDOW_SECS};
use super::pairs::Partner;

/// Az oldalfájl eleje.
const MAGIC: &[u8; 4] = b"CGC1";
/// Az oldalfájl saját formátum-verziója.
const VERSION: u32 = 1;
/// A fájl neve a `.callgraph/` mappában.
const FILE: &str = "cochange.bin";
/// Ennél nagyobb (tömörített) fájl nem íródik ki.
const MAX_BYTES: usize = 32 << 20;

/// Egy commit: az ideje (unix-másodperc) és a módosított fájlok (rendezve, a gyökérhez viszonyítva).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Commit {
    pub ts: i64,
    pub files: Vec<String>,
}

/// A tárolt állapot.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Sidecar {
    /// A legutóbb bányászott `HEAD`.
    pub head: String,
    /// A commitok az újtól a régi felé.
    pub commits: Vec<Commit>,
    /// Fájlonként a társai (fájl szerint rendezve).
    pub partners: Vec<(String, Vec<Partner>)>,
}

/// Az oldalfájl útja.
pub(super) fn path(root: &Path) -> PathBuf {
    root.join(crate::project::STORE_DIR).join(FILE)
}

/// Az új commitok és a tárolt (régebbiek) egyesítése: az átnevezések a régebbi commitok útjaira is érvényesek, az
/// ablakon (`MAX_COMMITS`, `WINDOW_SECS` a legújabbtól) kívüli rész eldobva.
pub(super) fn merge(
    old: Vec<Commit>,
    fresh: Vec<Commit>,
    aliases: &HashMap<String, String>,
) -> Vec<Commit> {
    let mut all = fresh;
    all.extend(old.into_iter().map(|mut commit| {
        if !aliases.is_empty() {
            for file in &mut commit.files {
                if let Some(now) = aliases.get(file) {
                    file.clone_from(now);
                }
            }
            commit.files.sort();
            commit.files.dedup();
        }
        commit
    }));
    let newest = all.iter().map(|commit| commit.ts).max().unwrap_or(0);
    all.retain(|commit| newest - commit.ts <= WINDOW_SECS);
    all.truncate(MAX_COMMITS);
    all
}

/// A tárolt állapot; `None`, ha nincs, más build írta, vagy sérült.
pub(super) fn read(path: &Path) -> Option<Sidecar> {
    let bytes = std::fs::read(path).ok()?;
    let rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let (version, rest) = rest.split_first_chunk::<4>()?;
    if u32::from_le_bytes(*version) != VERSION {
        return None;
    }
    let (tool_len, rest) = rest.split_first_chunk::<4>()?;
    let (tool, payload) = rest.split_at_checked(u32::from_le_bytes(*tool_len) as usize)?;
    if tool != crate::io::tool_version().as_bytes() {
        return None;
    }
    let (size, _) = payload.split_first_chunk::<4>()?;
    // az LZ4 legfeljebb ~255-szörös tömörítést ad: ennél nagyobb állított méret sérült fejet jelent
    if u32::from_le_bytes(*size) as usize > payload.len().saturating_mul(255).saturating_add(64) {
        return None;
    }
    let raw = lz4_flex::block::decompress_size_prepended(payload).ok()?;
    rmp_serde::from_slice(&raw).ok()
}

/// Kiírás (atomikusan). A hiba csendes: a következő használat újrabányászik.
pub(super) fn write(root: &Path, path: &Path, side: &Sidecar) {
    let Some(raw) = rmp_serde::to_vec(side).ok() else {
        return;
    };
    let payload = lz4_flex::block::compress_prepend_size(&raw);
    let tool = crate::io::tool_version();
    let Ok(tool_len) = u32::try_from(tool.len()) else {
        return;
    };
    let mut out = Vec::with_capacity(payload.len() + tool.len() + 16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&tool_len.to_le_bytes());
    out.extend_from_slice(tool.as_bytes());
    out.extend_from_slice(&payload);
    if out.len() > MAX_BYTES {
        let _ = std::fs::remove_file(path);
        return;
    }
    let _ = crate::project::ProjectStore::at_root(root).ensure();
    let _ = write_atomic(path, &out);
}

/// Ideiglenes fájl (folyamat + számláló), majd átnevezés.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp{}-{n}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let written = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}
