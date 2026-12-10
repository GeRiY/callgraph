//! A `locate` rangsor-találata egy MCP-munkamenetben: az utolsó `locate` rangsorolt fájl-listája CSAK a memóriában
//! él; ha a következő hívások egyike (`outline` / `method_body` / `find_callers`) a lista egyik fájlját célozza,
//! annak helye lesz a találat (1., 2–5., 6+.). Ha `WINDOW` híváson belül nem nyit meg listán lévő fájlt, vagy új
//! `locate` jön, a találat „nem volt a listán”. Kifelé csak a sáv megy (`RankBucket`), út soha.
//!
//! A nem az első 5-be eső lezárásnál a helyi riport kategóriát is kap (`LocateMiss`, `take_miss`): a 6–10. / 11+.
//! hely, vagy ha a lista egyik fájlját sem nyitotta meg, az első megnyitott listán kívüli fájl viszonya (tesztfájl,
//! az 1. találat mappája, máshol), illetve hogy fájlt sem nyitott meg.

use super::buckets::RankBucket;
use super::detail::LocateMiss;

/// Ennyi további hívás után a nyitott lista „nem volt a listán” eredménnyel zárul.
pub(crate) const WINDOW: usize = 5;

/// A még nyitott lista.
#[derive(Debug)]
struct Pending {
    project: Option<String>,
    files: Vec<String>,
    calls: usize,
    /// Az első megnyitott, listán kívüli fájl kategóriája (a „nem volt a listán” lezáráshoz).
    first_miss: Option<LocateMiss>,
}

/// Az utolsó `locate`-lista követése (munkamenetenként egy, memóriában).
#[derive(Debug, Default)]
pub(crate) struct LocateHits {
    pending: Option<Pending>,
    /// Az utolsó, nem az első 5-be eső lezárás kategóriája (a hívó egyszer kiveszi: `take_miss`).
    miss: Option<LocateMiss>,
}

impl LocateHits {
    /// Új `locate`-eredmény a rangsorolt fájlokkal; az előző, még nyitott lista „nem volt a listán” lesz.
    /// Üres listát nem követ (nincs mit rangsorolni).
    pub(crate) fn listed(
        &mut self,
        project: Option<&str>,
        files: Vec<String>,
    ) -> Option<RankBucket> {
        let previous = self.pending.take().map(|pending| {
            self.miss = Some(pending.unlisted());
            RankBucket::NotListed
        });
        if !files.is_empty() {
            self.pending = Some(Pending {
                project: project.map(str::to_owned),
                files: files.into_iter().map(|f| normalize(&f)).collect(),
                calls: 0,
                first_miss: None,
            });
        }
        previous
    }

    /// Egy későbbi (nem `locate`) hívás; `opened`: a megnyitott fájl, ha a hívás fájlt céloz. A lezárt lista
    /// találata, ha most zárult.
    pub(crate) fn followed(
        &mut self,
        project: Option<&str>,
        opened: Option<&str>,
    ) -> Option<RankBucket> {
        let pending = self.pending.as_mut()?;
        pending.calls += 1;
        let same_project = pending.project.as_deref() == project;
        let opened = opened.filter(|_| same_project).map(normalize);
        let rank = opened
            .as_deref()
            .and_then(|opened| pending.files.iter().position(|f| same_file(opened, f)));
        if let Some(index) = rank {
            self.pending = None;
            let rank = index + 1;
            self.miss = match rank {
                0..=5 => None,
                6..=10 => Some(LocateMiss::Rank6To10),
                _ => Some(LocateMiss::RankOver10),
            };
            return Some(RankBucket::from_rank(rank));
        }
        if let Some(opened) = opened.as_deref()
            && pending.first_miss.is_none()
        {
            pending.first_miss = Some(pending.category(opened));
        }
        if pending.calls >= WINDOW {
            self.miss = Some(pending.unlisted());
            self.pending = None;
            return Some(RankBucket::NotListed);
        }
        None
    }

    /// Az utolsó, nem az első 5-be eső lezárás kategóriája (egyszer adja vissza).
    pub(crate) fn take_miss(&mut self) -> Option<LocateMiss> {
        self.miss.take()
    }
}

impl Pending {
    /// A „nem volt a listán” lezárás kategóriája: az első listán kívüli megnyitott fájlé, vagy „nem nyitott meg”.
    fn unlisted(&self) -> LocateMiss {
        self.first_miss.unwrap_or(LocateMiss::NothingOpened)
    }

    /// Egy listán kívüli megnyitott fájl viszonya a listához: tesztfájl, az 1. találat mappájában, máshol.
    fn category(&self, opened: &str) -> LocateMiss {
        if crate::locate::rank::is_test_path(opened) {
            return LocateMiss::TestFile;
        }
        let dir = |path: &str| path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let first_dir = self.files.first().map(|f| dir(f.as_str()));
        let opened_dir = dir(opened);
        let same_dir = first_dir.is_some_and(|first| {
            opened_dir == first || (!first.is_empty() && opened_dir.ends_with(&format!("/{first}")))
        });
        if same_dir {
            LocateMiss::SameDirAsFirst
        } else {
            LocateMiss::Unmatched
        }
    }
}

/// A `locate` kimenetének rangsorolt fájljai (`1. src/Order.php  ★★★` sorok), sorrendben.
pub(crate) fn ranked_files(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let (number, rest) = line.split_once(". ")?;
            if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let path = rest.split_once("  ").map_or(rest, |(path, _)| path).trim();
            (!path.is_empty()).then(|| path.to_owned())
        })
        .collect()
}

/// Egységes alak: `/` elválasztó, `./` előtag és záró `/` nélkül.
fn normalize(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut path = path.as_str();
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    path.trim_end_matches('/').to_owned()
}

/// Ugyanaz a fájl: egyezik, vagy az egyik a másik (gyökér-relatív) útjára végződik (abszolút út a kérésben).
fn same_file(opened: &str, listed: &str) -> bool {
    opened == listed
        || opened.ends_with(&format!("/{listed}"))
        || listed.ends_with(&format!("/{opened}"))
}
