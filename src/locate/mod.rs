//! `locate`: kiindulópont-kereső. Az agent a feladatából kiszedett neveket és fogalmakat (függvény-, osztály-,
//! fájlnevek, domain-szavak) egy hívásban adja át; a válasz a kész projekt-térképből (forrásfájl olvasása és
//! újraelemzés nélkül) egy rövid, rangsorolt fájl-lista, fájlonként az indoklással.
//!
//! Felépítés (Facade: `Locator`): `source` (a projekt fájljainak szűkített gráfja) → `callers` (név szerinti
//! hívószám) → `matcher` (fájlonkénti egyezések) → `rank` (összesítés, rangsor) → `reasons` + `format` (kimenet).
//! A kifejezések bontása és az egyes / többes szám tűrés: `terms`. Több kifejezésnél a rangsor után a hívásgráf
//! közelsége (`near`: személyre szabott PageRank a legjobb fájlok egyező definícióiból) emel korlátosan és bont
//! holtversenyt. A név-index kérésenként a memóriában készül
//! (a kifejezések előkészítve, a tények egy menetben); perzisztálni ráér, ha a mérés szerint kell.

mod callers;
mod format;
mod matcher;
mod near;
pub(crate) mod rank;
mod reasons;
mod source;
mod terms;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::analysis::Analyzer;
use crate::error::{CallgraphError, Result};
use crate::packages::Inertia;
use crate::packages::frameworks::laravel::Laravel;

use callers::CallerCounts;
use format::Report;
use matcher::{Matcher, RouteDef};
use rank::{FileMatch, rank};
use terms::{Term, TermKind, drop_stopwords, is_verb_uri};

// a projekt fájljainak forrása: a `uses` csomag-használat is ezen át járja be a projekt-gráfot

/// A `.gitignore` miatt kihagyott, névre egyező fájlok: a kiírtak és az összes (a maradék `+N`) felső korlátja.
const IGNORED_SHOWN: usize = 5;
const IGNORED_FOUND: usize = 50;
pub(crate) use source::ProjectSource;

/// A kiindulópont-kereső egy projekt-gyökérre.
pub struct Locator {
    root: PathBuf,
    analyzer: Analyzer,
}

impl Locator {
    /// A (kanonikus alakra hozott) gyökérre.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
            analyzer: Analyzer::with_defaults(),
        }
    }

    /// A kifejezésekre adott válasz szövege és a szintaktikai hibás fájlok száma (`--strict`); `all`: minden egyező
    /// fájl (alapból az első 5). Kifejezés nélkül használati hiba.
    pub fn run<S: AsRef<str>>(&self, inputs: &[S], all: bool) -> Result<(String, usize)> {
        let (terms, mut ignored) = drop_stopwords(Term::parse_all(inputs));
        if terms.is_empty() {
            return Err(CallgraphError::Usage(usage().into()));
        }
        // jegyzet-jelölők (`  📝 N`) a fájl-sorokon: egyszer betöltve; jegyzetfájl nélkül üres
        let marks = crate::notes::NoteMarks::load(&self.root);
        // a csomagtérkép (a „pkg” indokláshoz): egyszer, a `.callgraph/packages.bin`-ből; manifest nélkül nincs
        let packages = crate::packages::open(&self.root);
        let packages = packages.has_parts().then_some(&packages);
        // Inertia-oldalak (a „page ←” indokláshoz): csak Inertia-projektben, a render-helyek a bejárt tényekből
        let mut inertia = packages.and_then(|packages| {
            Inertia::detect(&self.root, packages, &crate::packages::DiskProjectFiles)
        });
        let mut notes: HashMap<String, usize> = HashMap::new();
        // a Laravel Wayfinder generált fájljai (`resources/js/actions`, `routes`, `wayfinder`) nem kiindulópontok: a
        // nevük a controller-akcióké, a tartalmuk gépi — kimaradnak a rangsorból
        let wayfinder = crate::packages::frameworks::laravel::wayfinder::active(&self.root);
        // `route::` kifejezésnél a Laravel route-tábla (a `trace` táblája): a resource / csoport-előtagos nevek
        // definíciója is megvan; más kifejezésnél nem épül
        let mut laravel = packages
            .filter(|_| terms.iter().any(|t| matches!(t.kind, TermKind::Route(_))))
            .and_then(|packages| Laravel::detect(&self.root, packages));
        // a hívásgráf csak a több kifejezéses (vagy szavaira bontható mondat-) kérdéshez kell
        let calls = terms.len() >= 2
            || terms
                .iter()
                .any(|t| t.kind == TermKind::Phrase && !t.quoted);
        let (terms, ranked, issues) = ProjectSource::new(&self.root, &self.analyzer)
            .with_files_and_calls(calls, |files, call_graph| {
                if let Some(inertia) = inertia.as_mut() {
                    let code = files
                        .iter()
                        .filter(|file| file.code)
                        .map(|file| (file.path, file.graph));
                    inertia.scan(code, &crate::packages::DiskProjectFiles);
                }
                let inertia = inertia.as_ref();
                if let Some(laravel) = laravel.as_mut() {
                    let code = files
                        .iter()
                        .filter(|file| file.code)
                        .map(|file| (file.path, file.graph));
                    laravel.scan(code, &crate::packages::DiskProjectFiles, false);
                }
                let laravel = laravel.as_ref();
                // a szintaktikai hibás fájlok a záró sorhoz (a rangsoruk hiányos térképből jön)
                let issues: Vec<(String, u32)> = files
                    .iter()
                    .filter_map(|file| {
                        crate::query::format::parse_issue(&self.root, file.path, file.graph)
                    })
                    .collect();
                // a hívók tesztfájl-jelzése a gyökérhez relatív úton dönt
                let callers = CallerCounts::build_in(
                    &self.root.to_string_lossy(),
                    files.iter().map(|file| file.graph),
                );
                let mut match_all = |terms: &[Term]| -> Vec<FileMatch> {
                    let routes = route_defs(laravel, terms);
                    let matcher = Matcher::new(terms, &callers)
                        .with_packages(packages)
                        .with_routes(&routes);
                    // fájlonként párhuzamosan: az eredmény a bejárás sorrendjében gyűlik össze (a rangsor bemenete
                    // ugyanaz, mint sorban), a jegyzet-számok utána, egy szálon kerülnek a térképbe
                    let scored: Vec<(FileMatch, Option<(String, usize)>)> = files
                        .par_iter()
                        .filter_map(|file| {
                            let rel = self.relative(file.path);
                            if wayfinder && rank::is_wayfinder_generated(&rel) {
                                return None;
                            }
                            let mut hits = matcher.file_hits(&rel, file.graph, file.code);
                            if file.code {
                                matcher.package_hits(file.path, file.graph, &mut hits);
                                if let Some(inertia) = inertia {
                                    matcher.page_hits(&rel, inertia, &mut hits);
                                }
                            }
                            let mut note = None;
                            if !hits.is_empty() && !marks.is_empty() {
                                // az árva (a fájlban már nem létező metódusra szóló) jegyzetek nem számítanak
                                let methods = file.graph.methods.iter();
                                let n = crate::notes::live_count(
                                    marks.of(&rel),
                                    methods.map(|m| (m.container.as_deref(), m.name.as_str())),
                                );
                                if n > 0 {
                                    note = Some((rel.clone(), n));
                                }
                            }
                            // a több kifejezést egyesítő azonosító (erős jel a rangsorban)
                            let multi = matcher.multi_terms(&hits);
                            let found = FileMatch::new(rel, hits)?.with_multi(multi);
                            Some((found, note))
                        })
                        .collect();
                    let mut matched: Vec<FileMatch> = Vec::with_capacity(scored.len());
                    for (found, note) in scored {
                        notes.extend(note);
                        matched.push(found);
                    }
                    // a teszt-felismerés a gyökérhez relatív úton (a gyökér útja maga ne számítson)
                    rank(matched, rank::is_test_path)
                };
                let mut terms = terms.clone();
                let mut ranked = match_all(&terms);
                // egy mondatként átadott (idézetlen) kifejezés, ami egészében sehol sem szerepel: szavaira bontva
                // újra keresünk (a felirat-keresés megmarad, ha van találata)
                let hit: Vec<usize> = ranked.iter().flat_map(FileMatch::terms).collect();
                let unmatched = |i: usize, t: &Term| {
                    t.kind == TermKind::Phrase && !t.quoted && !hit.contains(&i)
                };
                if terms.iter().enumerate().any(|(i, t)| unmatched(i, t)) {
                    let mut next: Vec<Term> = Vec::new();
                    for (i, term) in terms.iter().enumerate() {
                        if unmatched(i, term) {
                            let (words, dropped) = term.split_into_words();
                            ignored.extend(dropped);
                            next.extend(words);
                        } else {
                            next.push(term.clone());
                        }
                    }
                    let mut seen: Vec<String> = Vec::new();
                    next.retain(|t| {
                        let fresh = !seen.contains(&t.lower);
                        seen.push(t.lower.clone());
                        fresh
                    });
                    let (next, dropped) = drop_stopwords(next);
                    ignored.extend(dropped);
                    terms = next;
                    ranked = match_all(&terms);
                }
                if let Some(graph) = call_graph {
                    let rel = |path: &str| self.relative(Path::new(path));
                    // a git-története szerint együtt változó fájlok (holtverseny + indoklás); git nélkül / kikapcsolva nincs
                    let together = (terms.len() >= 2)
                        .then(|| crate::cochange::CoChange::load(&self.root))
                        .flatten();
                    ranked = near::lift_with(ranked, graph, &rel, terms.len(), together.as_ref());
                }
                (terms, ranked, issues)
            })?;
        // mindig a `root:` sorral és a gyökérhez relatív utakkal (egyetlen találatnál is), a többi lekérdezéssel
        // azonos alakban
        let root = self.root.to_string_lossy();
        let shown = crate::query::strip_verbatim(&root);
        let branch = crate::query::branch::root_suffix(&self.root);
        let mut text = crate::tf!("root: {shown}{branch}\n", "gyökér: {shown}{branch}\n");
        let hit: Vec<usize> = ranked.iter().flat_map(FileMatch::terms).collect();
        let skipped = self.ignored_by_name(&terms, &hit);
        // a nem kód fájlnév (`phpunit.xml`): nem indexelt, de létezik; a `.gitignore`-os külön sorban jön
        let non_code: Vec<(usize, String)> = self
            .non_code_files(&terms, &ranked)
            .into_iter()
            .filter(|(_, path)| {
                !skipped
                    .iter()
                    .any(|name| format!("./{}", name.replace('\\', "/")) == *path)
            })
            .collect();
        let report = Report {
            terms: &terms,
            ranked: &ranked,
            all,
            notes: &notes,
            root: &self.root,
            ignored: &ignored,
            non_code: &non_code,
        };
        text.push_str(&report.render());
        // a találat nélküli kifejezés fájlnévként a `.gitignore` által kizárt fájlokon: nem indexeltek (nem rangsorolt), de
        // az `outline <mappa>` listázza őket — egy sor jelzi, hol vannak
        if !skipped.is_empty() {
            let shown = skipped
                .iter()
                .take(IGNORED_SHOWN)
                .cloned()
                .collect::<Vec<_>>();
            let rest = skipped.len().saturating_sub(IGNORED_SHOWN);
            let list = shown.join(", ");
            text.push_str(&crate::tf!(
                "(not indexed, ignored by .gitignore: {list})\n",
                "(nem indexelt, a .gitignore kizárja: {list})\n"
            ));
            if rest > 0 {
                text.push_str(&crate::tf!("  … +{rest} more\n", "  … +{rest} további\n"));
            }
        }
        text.push_str(&crate::query::format::parse_trailer(
            &issues,
            crate::i18n::lang(),
        ));
        Ok((text, issues.len()))
    }

    /// A `.gitignore` miatt nem indexelt fájlok, amelyek nevében szerepel egy találat nélküli kifejezés (a bejárás
    /// csak ilyen kifejezésnél indul; a gyökérhez relatív utak, legfeljebb `IGNORED_FOUND`).
    fn ignored_by_name(&self, terms: &[Term], hit: &[usize]) -> Vec<String> {
        let missing: Vec<&str> = terms
            .iter()
            .enumerate()
            .filter(|(at, term)| term.kind == TermKind::Name && !hit.contains(at))
            .map(|(_, term)| term.lower.as_str())
            .filter(|lower| !lower.is_empty())
            .collect();
        if missing.is_empty() {
            return Vec::new();
        }
        let registry = self.analyzer.registry();
        let walk = |gitignore: bool| {
            crate::io::FileWalker::for_registry(registry)
                .with_gitignore(gitignore)
                .collect(std::slice::from_ref(&self.root), &mut |_| {})
        };
        let indexed: std::collections::HashSet<PathBuf> = walk(true).into_iter().collect();
        let mut found: Vec<String> = walk(false)
            .into_iter()
            .filter(|path| !indexed.contains(path))
            .filter(|path| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                missing.iter().any(|lower| name.contains(lower))
            })
            .map(|path| self.relative(&path))
            .collect();
        found.sort();
        found.truncate(IGNORED_FOUND);
        found
    }

    /// Az indexelés nélküli, nem kód fájlnév-kifejezések (`phpunit.xml`, `.env.example`): a gyökérben vagy két szinttel
    /// lejjebb létező pontos nevű fájl. (kifejezés sorszáma, `./út`)
    fn non_code_files(&self, terms: &[Term], ranked: &[FileMatch]) -> Vec<(usize, String)> {
        let mut found = Vec::new();
        for (at, term) in terms.iter().enumerate() {
            let raw = term.raw.trim_start_matches("./");
            let dotted = raw
                .rsplit_once('.')
                .is_some_and(|(_, ext)| !ext.is_empty() && ext.len() <= 8);
            if matches!(term.kind, TermKind::Route(_))
                || raw.is_empty()
                || raw.contains(['/', '\\', ' ', ':'])
                || !(raw.starts_with('.') || dotted)
            {
                continue;
            }
            let lower = raw.to_lowercase();
            if ranked
                .iter()
                .any(|file| file.path.to_lowercase().ends_with(&lower))
            {
                continue;
            }
            if let Some(path) = named_file(&self.root, &lower) {
                found.push((at, path));
            } else if let Some(path) = closest_file(&self.root, &lower) {
                found.push((at, format!("{path} (closest name)")));
            }
        }
        found
    }
    /// Az út a gyökérhez képest (a fájlnév- és út-egyezéshez).
    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }
}

/// A `route::` kifejezések útvonalai a route-táblából (`Laravel::find_routes`, ahogy a `trace` keresi): név,
/// `GET:/uri` vagy controller-akció szerint. Laravel nélkül üres.
fn route_defs(laravel: Option<&Laravel>, terms: &[Term]) -> Vec<RouteDef> {
    let Some(laravel) = laravel else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (term, t) in terms.iter().enumerate() {
        let TermKind::Route(lower) = &t.kind else {
            continue;
        };
        let verb_uri = is_verb_uri(lower);
        for route in laravel.find_routes(&route_target(&t.raw)) {
            let label = match &route.name {
                Some(name) if !verb_uri => name.clone(),
                _ => format!("{} {}", route.verb, route.uri),
            };
            out.push(RouteDef {
                term,
                file: route.file.replace('\\', "/"),
                line: route.line,
                label,
            });
        }
    }
    out
}

/// A route-tábla keresési célja a kifejezés eredeti alakjából: az előtag (`route::` / `route:`) nélkül, az ige
/// nagybetűvel (`route:get:/orders` → `GET:/orders`); a név kis-/nagybetűje marad.
fn route_target(raw: &str) -> String {
    let rest = ["route::", "route:"]
        .iter()
        .find_map(|prefix| {
            raw.get(..prefix.len())
                .filter(|head| head.eq_ignore_ascii_case(prefix))
                .map(|_| &raw[prefix.len()..])
        })
        .unwrap_or(raw);
    match rest.split_once(':') {
        Some((verb, uri)) if is_verb_uri(&rest.to_ascii_lowercase()) => {
            format!("{}:{uri}", verb.to_ascii_uppercase())
        }
        _ => rest.to_owned(),
    }
}

/// A parancs használata (a CLI és a hibaüzenet közös szövege).
pub(crate) fn usage() -> &'static str {
    crate::t!(
        "callgraph locate <term>... [--all] [--project <alias|dir>]  (names and domain terms from the task: functions, classes, files, columns, routes; \"a quoted phrase\" = one term, matched as a whole against strings; route::<name> = a route name: its definition and route() calls, route:GET:/uri = the route line; --name = a CSS custom property)",
        "callgraph locate <kifejezés>... [--all] [--project <alias|mappa>]  (a feladat nevei és fogalmai: függvények, osztályok, fájlok, oszlopok, útvonalak; \"idézőjeles kifejezés\" = egyetlen kifejezés, egészében a stringekre illesztve; route::<név> = útvonalnév: a definíciója és a route() hívásai, route:GET:/uri = a route sora; --nev = CSS custom property)"
    )
}

/// A `lower` nevű (kis-nagybetűt nem számító) fájl a gyökérben vagy két szinttel lejjebb: `./út` `/` jelekkel.
/// A `.git`, `vendor` és `node_modules` kimarad.
fn named_file(root: &Path, lower: &str) -> Option<String> {
    find_file(root, &|name| name == lower)
}

/// A legközelebbi azonos törzsű nem kód fájl (`phpunit.xml` → `phpunit.xml.dist`, `.env` → `.env.example`): a keresett
/// név előtagja vagy utótagja a fájlnévnek; a gyökértől a legkisebb mélységben, azon belül a legrövidebb név.
fn closest_file(root: &Path, lower: &str) -> Option<String> {
    let prefix = format!("{lower}.");
    let suffix = format!(".{lower}");
    find_file(root, &|name| {
        name.starts_with(&prefix) || name.ends_with(&suffix)
    })
}

fn find_file(root: &Path, wanted: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut level = vec![(root.to_path_buf(), String::from("."))];
    for _ in 0..3 {
        let mut next = Vec::new();
        let mut best: Option<(usize, String)> = None;
        for (dir, shown) in &level {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_file() && wanted(&name.to_lowercase()) {
                    let better = best.as_ref().is_none_or(|(len, _)| name.len() < *len);
                    if better {
                        best = Some((name.len(), format!("{shown}/{name}")));
                    }
                }
                if kind.is_dir() && !matches!(name.as_str(), ".git" | "vendor" | "node_modules") {
                    next.push((entry.path(), format!("{shown}/{name}")));
                }
            }
        }
        if let Some((_, path)) = best {
            return Some(path);
        }
        level = next;
    }
    None
}
