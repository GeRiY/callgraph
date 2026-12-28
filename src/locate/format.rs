//! A locate szöveges kimenete: fejléc (`locate: N terms · M matches in K files · start here ↓`), a rangsor első
//! fájljai (alapból 5, `--all`-lal mind) a rangjuk szerinti sorkerettel (`reasons::Budget`: az első fájl 8 sor és
//! minden pontos definíciója, a ★★★ / ★★ 3, a ★ 1), végül a találat nélküli és a túl általános kifejezések, és hogy
//! van-e még fájl. A `--all` legfeljebb `ALL_CAP` fájlt ír; sok találatnál a legjobb pontszám tizede alattiakat elhagyja.

use std::collections::HashMap;

use super::matcher::Kind;
use super::rank::{FileMatch, is_translation_path, stars};
use super::reasons::{Budget, describe, group, pick_specific};
use super::terms::{Term, TermKind};

/// Alapból ennyi fájl jelenik meg.
pub(crate) const DEFAULT_FILES: usize = 5;
/// Ennyi fájlnál több találat: a kifejezés túl általános.
pub(crate) const TOO_GENERAL: usize = 30;
/// `--all`: legfeljebb ennyi fájl, és (`TOO_GENERAL` fölötti találatnál) a legjobb pontszám ezredrészeiben mért küszöb.
const ALL_CAP: usize = 40;
const MIN_SCORE_PERMILLE: u64 = 100;
/// A túl általános kifejezés mappánkénti sorában ennyi mappa.
const FOLDERS: usize = 4;

/// A kiírandó eredmény: a kifejezések és a rangsorolt fájlok.
pub(crate) struct Report<'a> {
    pub terms: &'a [Term],
    pub ranked: &'a [FileMatch],
    pub all: bool,
    /// Fájlonként a (nem árva) jegyzetek száma; a fájl-sor végén `  📝 N`.
    pub notes: &'a HashMap<String, usize>,
    /// A projekt gyökere (a `protect` minták ellenőrzéséhez; védett fájl során `  🔒`).
    pub root: &'a std::path::Path,
    /// A figyelmen kívül hagyott töltelékszavak (a fejlécben; üresen nem jelenik meg).
    pub ignored: &'a [String],
    /// A találat nélküli, de létező, nem indexelt (nem kód) fájlnév-kifejezések: (kifejezés sorszáma, `./út`).
    pub non_code: &'a [(usize, String)],
}

impl Report<'_> {
    /// A teljes szöveg (az utak úgy, ahogy a `FileMatch`-ben állnak).
    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        let n = self.terms.len();
        let k = self.ranked.len();
        if k == 0 {
            out.push_str(&crate::tf!(
                "locate: {n} terms · no match in the project map\n",
                "locate: {n} kifejezés · nincs találat a projekt-térképen\n"
            ));
        } else {
            // a gráf-közelség (`Kind::Graph`) nem szöveges találat
            let m: usize = self
                .ranked
                .iter()
                .map(|file| {
                    file.hits
                        .iter()
                        .filter(|hit| hit.kind != Kind::Graph)
                        .count()
                })
                .sum();
            out.push_str(&crate::tf!(
                "locate: {n} terms · {m} matches in {k} files · start here ↓\n",
                "locate: {n} kifejezés · {m} találat {k} fájlban · innen indulj ↓\n"
            ));
        }
        if !self.ignored.is_empty() {
            let list = self.ignored.join(", ");
            out.pop();
            out.push_str(&crate::tf!(
                " (ignored: {list})\n",
                " (figyelmen kívül: {list})\n"
            ));
        }
        if self.no_code_match() {
            out.push_str(crate::t!(
                "⚠ no code match: every file below matches only UI text or translation strings\n",
                "⚠ nincs kódtalálat: az alábbi fájlok csak felületi szövegre vagy fordítási stringre illeszkednek\n"
            ));
        }
        if self.ui_text_only() {
            out.push_str(crate::t!(
                "tip: add the English code name (e.g. the function or class name) — words here only match UI text\n",
                "tipp: add meg az angol kódnevet is (pl. a függvény vagy osztály neve) — ezek a szavak csak felületi szövegre illeszkednek\n"
            ));
        }
        let top = self.ranked.first().map_or(0, |file| file.score);
        let shown = if self.all {
            self.all_shown(top)
        } else {
            k.min(DEFAULT_FILES)
        };
        let general = self.general_terms();
        for (rank, file) in self.ranked.iter().take(shown).enumerate() {
            let notes = self.notes.get(&file.path).copied().unwrap_or(0);
            let level = stars(file.score, top);
            out.push_str(&format!(
                "{}. {}  {}{}{}\n",
                rank + 1,
                file.path,
                level,
                crate::notes::mark(notes),
                if crate::io::is_protected(&self.root.join(&file.path)) {
                    crate::io::PROTECT_MARK
                } else {
                    ""
                }
            ));
            // `--all` túl sok fájllal: az első `DEFAULT_FILES` után fájlonként egy sor (különben a széles kifejezés
            // fájlonként több sora több száz sort adna)
            let budget = if self.all && k > TOO_GENERAL && rank >= DEFAULT_FILES {
                Budget::one_row()
            } else {
                Budget::of(rank == 0, level)
            };
            for reason in pick_specific(group(&file.hits), budget, &general) {
                out.push_str(&format!(
                    "   {}\n",
                    describe(&reason, self.terms, budget.caller_names())
                ));
            }
        }
        self.footer(&mut out, shown);
        out
    }

    /// Egyetlen találat sem kódtalálat (mind string-literál vagy fordítási fájl): a lista csak felületi szöveg.
    /// A lista ilyenkor is megmarad — UI-szöveg keresésénél pont ez kell —, de a fejléc jól láthatóan jelzi.
    fn no_code_match(&self) -> bool {
        !self.ranked.is_empty()
            && self.ranked.iter().all(|file| {
                is_translation_path(&file.path)
                    || file
                        .hits
                        .iter()
                        .all(|hit| matches!(hit.kind, Kind::StringLit | Kind::StringPart))
            })
    }

    /// A kifejezések többsége csak felületi szövegre (string-literál vagy fordítási fájl) illeszkedik, kódnévre
    /// nem: az agent valószínűleg a felirat szavait adta, nem a kódnevet.
    fn ui_text_only(&self) -> bool {
        let n = self.terms.len();
        let mut code = vec![false; n];
        let mut any = vec![false; n];
        for file in self.ranked {
            let translation = is_translation_path(&file.path);
            for hit in file.hits.iter().filter(|hit| hit.kind != Kind::Graph) {
                if let Some(seen) = any.get_mut(hit.term) {
                    *seen = true;
                }
                if !translation
                    && !matches!(hit.kind, Kind::StringLit | Kind::StringPart)
                    && let Some(found) = code.get_mut(hit.term)
                {
                    *found = true;
                }
            }
        }
        let ui_only = (0..n).filter(|&i| any[i] && !code[i]).count();
        ui_only * 2 > n
    }

    /// Kifejezésenként az egyező fájlok száma.
    fn files_per_term(&self) -> Vec<usize> {
        let mut files_per_term = vec![0usize; self.terms.len()];
        for file in self.ranked {
            for term in file.terms() {
                if let Some(count) = files_per_term.get_mut(term) {
                    *count += 1;
                }
            }
        }
        files_per_term
    }

    /// A túl általános (a záró sorban is jelzett) kifejezések indexei — üres, ha a találatot adó kifejezések
    /// mind általánosak (nincs pontosabb, amihez képest a soraik zajt jelentenének).
    fn general_terms(&self) -> Vec<usize> {
        let counts = self.files_per_term();
        if !counts.iter().any(|count| (1..=TOO_GENERAL).contains(count)) {
            return Vec::new();
        }
        counts
            .iter()
            .enumerate()
            .filter(|&(_, &count)| count > TOO_GENERAL)
            .map(|(term, _)| term)
            .collect()
    }

    /// A túl általános kifejezésnél a találatok mappánként (a legtöbb találatú `FOLDERS` mappa, darabszámmal): a
    /// szűkítéshez a mappa neve adható meg kifejezésként.
    fn by_folder(&self) -> String {
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for file in self.ranked {
            let dir = file
                .path
                .rfind(['/', '\\'])
                .map_or("", |at| &file.path[..=at]);
            match counts.iter_mut().find(|(seen, _)| *seen == dir) {
                Some((_, n)) => *n += 1,
                None => counts.push((dir, 1)),
            }
        }
        // a darabszám szerint csökkenő, azonosnál az első előfordulás (a rangsor) sorrendjében
        counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let mut list: Vec<String> = counts
            .iter()
            .take(FOLDERS)
            .map(|(dir, n)| format!("{} {n}", if dir.is_empty() { "./" } else { dir }))
            .collect();
        if counts.len() > FOLDERS {
            list.push(format!("+{}", counts.len() - FOLDERS));
        }
        let list = list.join(" · ");
        crate::tf!(
            "by folder: {list} — add a folder name as a term to narrow\n",
            "mappánként: {list} — szűkítéshez add meg a mappa nevét kifejezésként\n"
        )
    }

    /// `--all` fájlszáma: legfeljebb `ALL_CAP`; sok (`TOO_GENERAL` fölötti) találatnál csak a legerősebb pontszám
    /// `MIN_SCORE_PERMILLE`-jét elérők (de legalább `DEFAULT_FILES`).
    fn all_shown(&self, top: u64) -> usize {
        let total = self.ranked.len();
        let strong = if total > TOO_GENERAL {
            self.ranked
                .iter()
                .take_while(|file| {
                    file.score.saturating_mul(1000) >= top.saturating_mul(MIN_SCORE_PERMILLE)
                })
                .count()
        } else {
            total
        };
        strong.clamp(DEFAULT_FILES, ALL_CAP).min(total)
    }
    /// A záró sorok: találat nélküli és túl általános kifejezések, további fájlok.
    fn footer(&self, out: &mut String, shown: usize) {
        let files_per_term = self.files_per_term();
        let names = |keep: &dyn Fn(usize) -> bool| -> Vec<String> {
            self.terms
                .iter()
                .enumerate()
                .filter(|(i, _)| keep(files_per_term[*i]))
                .map(|(_, term)| term.raw.clone())
                .collect()
        };
        let mut missing = names(&|count| count == 0);
        // a nem kód fájl (`phpunit.xml`) nem „nincs találat”: egy sor mondja meg, hol van
        for (at, path) in self.non_code {
            missing.retain(|raw| *raw != self.terms[*at].raw);
            out.push_str(&crate::tf!(
                "not indexed (non-code file): {path}\n",
                "nem indexelt (nem kód fájl): {path}\n"
            ));
        }
        if !missing.is_empty() {
            let list = missing.join(", ");
            out.push_str(&crate::tf!("no match: {list}\n", "nincs találat: {list}\n"));
            out.push_str(crate::query::hint::locate_no_match(crate::i18n::lang()));
        }
        // a találat nélküli útvonalnévnél: mit kerestünk
        for (i, term) in self.terms.iter().enumerate() {
            let TermKind::Route(name) = &term.kind else {
                continue;
            };
            if files_per_term[i] == 0 && super::terms::is_verb_uri(name) {
                out.push_str(&crate::tf!(
                    "  {}: searched the Laravel route table (routes/*.php) for this verb and URI\n",
                    "  {}: keresve a Laravel route-táblában (routes/*.php) ezzel az igével és URI-val\n",
                    term.raw
                ));
            } else if files_per_term[i] == 0 {
                out.push_str(&crate::tf!(
                    "  {}: searched the route table (routes/*.php: ->name('{name}'), resources, group name prefixes) and the string '{name}' in PHP / JS / TS / Vue (route(), to_route(), redirect()->route() arguments)\n",
                    "  {}: keresve a route-táblában (routes/*.php: ->name('{name}'), resource, csoport-névelőtag) és a '{name}' string a PHP / JS / TS / Vue fájlokban (route(), to_route(), redirect()->route() argumentumai)\n",
                    term.raw
                ));
            }
        }
        let general = names(&|count| count > TOO_GENERAL);
        if !general.is_empty() {
            let list = general.join(", ");
            out.push_str(&crate::tf!(
                "too general (matched in more than {TOO_GENERAL} files): {list} — add a more specific term\n",
                "túl általános (több mint {TOO_GENERAL} fájlban): {list} — adj meg pontosabbat\n"
            ));
        }
        let total = self.ranked.len();
        if !general.is_empty() && shown < total {
            out.push_str(&self.by_folder());
        }
        if shown < total && self.all {
            // `--all` is capped: the hidden tail is counted, with the score where the list stops
            let below = self
                .ranked
                .get(shown.saturating_sub(1))
                .map_or(0, |file| file.score);
            let more = total - shown;
            out.push_str(&crate::tf!(
                "… {more} more below score {below} (narrow the query)\n",
                "… még {more} fájl a(z) {below} pontszám alatt (szűkítsd a kérdést)\n"
            ));
        } else if shown < total {
            out.push_str(&crate::tf!(
                "more: --all ({total} files)\n",
                "több: --all ({total} fájl)\n"
            ));
        }
    }
}
