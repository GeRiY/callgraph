//! Git-története alapján együtt változó fájlok (co-change): „ez a fájl a múltban szinte mindig a másikkal együtt
//! módosult”. Egyetlen `git log` olvasás (`mine.rs`), pontozás (`pairs.rs`: nagy commitok lecsökkentve, 180 napos
//! felezési idejű lecsengés), oldalfájl (`store.rs`: `.callgraph/cochange.bin`, a `facts.bin` formátumától független).
//! A felhasználók: az `impact` (a diffből hiányzó társak), a `locate` (holtverseny + indoklás) és a `clusters`.
//!
//! Csendben kikapcsol: nincs git, nem repo, nincs történet → `None`, hibasor nélkül. `CALLGRAPH_NO_COCHANGE=1`
//! (A/B mérés) szintén. Az első használatkor bányászik (legfeljebb `mine::BUDGET` ideig), utána az oldalfájlt
//! használja; új commitoknál csak az újakat olvassa, át nem írt (rebase) történetnél újra az egészet.

mod mine;
mod pairs;
mod store;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;

pub use pairs::Partner;
use store::{Commit, Sidecar};

/// A kikapcsoló környezeti változó.
pub const ENV_OFF: &str = "CALLGRAPH_NO_COCHANGE";

/// Be van-e kapcsolva (a `CALLGRAPH_NO_COCHANGE` nincs beállítva, üres vagy `0`).
pub fn enabled() -> bool {
    match std::env::var_os(ENV_OFF) {
        None => true,
        Some(value) => value.is_empty() || value == "0",
    }
}

/// A fájlonkénti társak (a legerősebb elöl).
#[derive(Debug, Default)]
pub struct CoChange {
    partners: HashMap<String, Vec<Partner>>,
}

impl CoChange {
    /// A projekt együtt-változási táblája; `None`, ha kikapcsolt vagy nincs git / történet. Az oldalfájl
    /// frissítése itt történik (lustán, az első használatkor).
    pub fn load(root: &Path) -> Option<Self> {
        if !enabled() {
            return None;
        }
        let head = mine::head(root)?;
        let path = store::path(root);
        let stored = store::read(&path);
        if let Some(side) = &stored
            && side.head == head
        {
            return Some(Self::from_pairs(&side.partners));
        }
        let mut commits: Vec<Commit> = Vec::new();
        let mut range = None;
        let mut aliases = HashMap::new();
        if let Some(side) = stored
            && mine::is_ancestor(root, &side.head)
        {
            range = Some(side.head.clone());
            commits = side.commits;
        }
        let fresh = mine::log(root, range.as_deref())?;
        if range.is_some() {
            aliases = fresh.aliases;
        }
        let commits = store::merge(commits, fresh.commits, &aliases);
        let tracked = mine::tracked(root)?;
        let partners = pairs::score(&commits, &|file: &str| tracked.contains(file));
        let side = Sidecar {
            head,
            commits,
            partners,
        };
        store::write(root, &path, &side);
        Some(Self::from_pairs(&side.partners))
    }

    pub(crate) fn from_pairs(pairs: &[(String, Vec<Partner>)]) -> Self {
        Self {
            partners: pairs.iter().cloned().collect(),
        }
    }

    /// Egy fájl társai (a projekthez viszonyított, `/`-es út); üres, ha nincs.
    pub fn partners(&self, path: &str) -> &[Partner] {
        self.partners.get(path).map_or(&[], Vec::as_slice)
    }

    /// Nincs egyetlen pár sem.
    pub fn is_empty(&self) -> bool {
        self.partners.is_empty()
    }

    /// Fájlonként az (egymásra is érvényes) párok az `a < b` sorrendben, a súlyuk a két irány nagyobbik
    /// bizalma: a `clusters` fájl-hálójához.
    pub fn links(&self) -> Vec<(&str, &str, f32)> {
        let mut out = Vec::new();
        for (file, partners) in &self.partners {
            for partner in partners {
                if file.as_str() < partner.path.as_str() {
                    out.push((file.as_str(), partner.path.as_str(), partner.conf));
                } else {
                    out.push((partner.path.as_str(), file.as_str(), partner.conf));
                }
            }
        }
        out.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(b.1)).then(b.2.total_cmp(&a.2)));
        out.dedup_by(|b, a| a.0 == b.0 && a.1 == b.1);
        out
    }
}
