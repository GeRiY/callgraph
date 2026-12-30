//! Hány helyről hívnak egy definíciót — a rangsor enyhe előnyéhez és a `callers: N` jelzéshez. A szűkített tények
//! hívásaiból, név szerint épül (gyors, a teljes hívó-index nélkül): a hívás neve egyezik, és a fogadó típusa vagy
//! ismeretlen (változó, `$this`, `?`), vagy éppen a definíció típusa. Közelítő szám, nem a `find_callers` helyett.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::terms::{lower_into, short_name, split_member};
use crate::model::FileGraph;

/// Egy hívás helye: a fogadó rövid neve (kisbetűvel; `None` = sima függvényhívás) és a hívó (`Osztály::metódus`).
struct Site {
    owner: Option<String>,
    /// Az egy metódusból jövő, egymást követő hívások ugyanazt a nevet osztják meg (nincs hívásonkénti foglalás).
    caller: Arc<str>,
    /// A hívó fájl nyelvcsaládja (`family`): csak azonos családú definíciót hívhat. Fájlonként egyszer készül.
    family: Arc<str>,
    /// A hívó fájl (a gráf `file` mezője): a definíció saját fájljából jövő hívó kerül a minta elejére.
    file: Arc<str>,
    /// Tesztfájlból jön-e a hívás (a mintában a tesztek csak megszámolva szerepelnek).
    test: bool,
}

/// A fájl nyelvcsaládja a kiterjesztésből: a JS / TS / Vue / HTML együtt, a `kt` / `kts` együtt, a PHP külön, más a saját kiterjesztése.
fn family(file: &str) -> String {
    let ext = file
        .rsplit_once('.')
        .map_or("", |(_, ext)| ext)
        .to_lowercase();
    match ext.as_str() {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" | "html" | "htm" => {
            "js".to_owned()
        }
        "kt" | "kts" => "kt".to_owned(),
        ext if crate::lang::filetype::is_php_ext(ext) => "php".to_owned(),
        _ => ext,
    }
}

/// A `defined_in` kulcsa: nyelvcsalád + név, hogy egy Vue-komponens azonos nevű metódusa ne tegye
/// találgatássá a PHP-hívást.
fn defined_key(family: &str, name: &str) -> String {
    format!("{family}\u{1}{name}")
}

/// A projekt hívásai a hívott név (kisbetűvel) szerint.
pub(crate) struct CallerCounts {
    by_name: HashMap<String, Vec<Site>>,
    /// A projektben definiált típusok rövid neve kisbetűvel: ilyen fogadójú hívás csak a saját típusához számít.
    types: HashSet<String>,
    /// Nyelvcsalád + metódus- / függvénynév (kisbetűvel, `defined_key`) → a definiáló típusok rövid neve: ha egy
    /// névnek több gazdája van, az
    /// ismeretlen fogadójú hívás csak találgatás.
    defined_in: HashMap<String, HashSet<String>>,
}

/// A hívók mintájának hossza (a kiírás ebből vesz: az első fájlnál ötöt, a többinél kettőt).
pub(crate) const SAMPLE_MAX: usize = 5;

/// Egy definíció hívói: a biztos hívó metódusok száma (`count`, a tesztekkel együtt), a nem tesztből hívók közül
/// az első néhány neve (`sample`: elöl a definíció saját fájljának hívói — a modul nevű tároló nélkül —, utána a
/// többi fájléi), a tesztfájlból hívók száma (`tests`), valamint a csak névegyezés alapján sejtett hívók száma
/// (`guessed`: ismeretlen fogadó, és más típus is definiálja ugyanezt a nevet). Az `uncalled` azt jelzi, hogy az
/// index tudja: nincs hívó — a nyelvcsaládban ezen a néven egyetlen hívás sincs (az `of` állítja; az illesztő
/// törli, ahol a hívás hiánya nem jelent holt kódot: belépési pont, felüldefiniálás, szabad függvény).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Callers {
    pub count: usize,
    pub sample: Vec<String>,
    pub tests: usize,
    pub guessed: usize,
    pub uncalled: bool,
}

impl CallerCounts {
    /// A fájlok gráfjaiból (a bejárás sorrendjében — a minta-nevek is ebben a sorrendben jönnek); a tesztfájlt a
    /// gráf útja dönti el.
    #[cfg(test)]
    pub(crate) fn build<'a>(graphs: impl IntoIterator<Item = &'a FileGraph>) -> Self {
        Self::build_in("", graphs)
    }

    /// Mint a `build`, de a tesztfájl-felismerés a `root` gyökérhez relatív úton dönt (a gyökér útja maga — pl. egy
    /// `tests/` alatti munkamásolat — ne számítson).
    pub(crate) fn build_in<'a>(
        root: &str,
        graphs: impl IntoIterator<Item = &'a FileGraph>,
    ) -> Self {
        let mut by_name: HashMap<String, Vec<Site>> = HashMap::new();
        let mut types = HashSet::new();
        let mut defined_in: HashMap<String, HashSet<String>> = HashMap::new();
        // a kisbetűsítés közös puffere: metódusonként / hívásonként nincs új foglalás
        let mut lower = String::new();
        for graph in graphs {
            let lang: Arc<str> = Arc::from(family(&graph.file));
            let file: Arc<str> = Arc::from(graph.file.as_str());
            let relative = graph
                .file
                .strip_prefix(root)
                .unwrap_or(&graph.file)
                .trim_start_matches(['/', '\\']);
            let test = super::rank::is_test_path(relative);
            for method in &graph.methods {
                let Some(container) = &method.container else {
                    continue;
                };
                lower_into(&mut lower, &method.name);
                let (inner, bare) = split_member(&lower);
                let owner = inner.map_or_else(
                    || short_name(&container.to_lowercase()).to_owned(),
                    |o| short_name(o).to_owned(),
                );
                defined_in
                    .entry(defined_key(&lang, bare))
                    .or_default()
                    .insert(owner);
            }
            types.extend(
                graph
                    .containers
                    .iter()
                    .map(|c| short_name(&c.name.to_lowercase()).to_owned()),
            );
            // az előző hívás hívója (tároló, metódus) és a kész neve: az egymást követő hívások jellemzően ugyanabból
            // a metódusból jönnek
            let mut last: Option<(&Option<String>, &Option<String>, Arc<str>)> = None;
            for call in graph.calls.iter().filter(|call| !call.is_dynamic()) {
                let target = call.resolved.as_deref().unwrap_or(&call.target);
                lower_into(&mut lower, target);
                let (owner, name) = split_member(&lower);
                if name.is_empty() {
                    continue;
                }
                // `$this->x()` / `self::x()` / `static::x()`: a fogadó a hívás saját típusa (a `parent::` ismeretlen marad)
                let own_type = || {
                    let on = call.on.as_deref().map(str::to_lowercase);
                    let this = matches!(
                        on.as_deref().map(|o| o.trim_start_matches('$')),
                        Some("this" | "self" | "static")
                    );
                    call.container
                        .as_deref()
                        .filter(|_| this)
                        .map(|c| short_name(&c.to_lowercase()).to_owned())
                };
                let owner = match owner {
                    Some(o) if matches!(short_name(o), "this" | "self" | "static") => own_type(),
                    Some(o) => Some(short_name(o).to_owned()),
                    None => own_type(),
                };
                let same = last
                    .as_ref()
                    .filter(|(container, caller, _)| {
                        **container == call.container && **caller == call.caller
                    })
                    .map(|(_, _, shown)| Arc::clone(shown));
                let caller = match same {
                    Some(shown) => shown,
                    None => {
                        let shown: String = match (&call.container, &call.caller) {
                            (Some(container), Some(caller)) => format!("{container}::{caller}"),
                            (None, Some(caller)) => caller.clone(),
                            (Some(container), None) => container.clone(),
                            (None, None) => graph
                                .file
                                .rsplit(['/', '\\'])
                                .next()
                                .unwrap_or("")
                                .to_owned(),
                        };
                        let shown: Arc<str> = Arc::from(shown);
                        last = Some((&call.container, &call.caller, Arc::clone(&shown)));
                        shown
                    }
                };
                let site = Site {
                    owner,
                    caller,
                    family: Arc::clone(&lang),
                    file: Arc::clone(&file),
                    test,
                };
                match by_name.get_mut(name) {
                    Some(sites) => sites.push(site),
                    None => {
                        by_name.insert(name.to_owned(), vec![site]);
                    }
                }
            }
        }
        Self {
            by_name,
            types,
            defined_in,
        }
    }

    /// A `container` típus `name` metódusának (vagy a `name` függvénynek) hívói. A JS objektum-literál metódusa
    /// (`api.refund`) a pont előtti részt tekinti típusnak.
    /// Csak azonos nyelvcsaládú hívó számít: a Vue `setLocale()`-ját nem hívja a PHP `setLocale`-hívás.
    pub(crate) fn of(&self, container: Option<&str>, name: &str, file: &str) -> Callers {
        let own_family = family(file);
        let name = name.to_lowercase();
        let (inner_owner, bare) = split_member(&name);
        let owner = inner_owner
            .map(|o| short_name(o).to_owned())
            .or_else(|| container.map(|c| short_name(&c.to_lowercase()).to_owned()));
        // ezen a néven sehol nincs hívás: biztosan hívatlan
        let silent = || Callers {
            uncalled: true,
            ..Callers::default()
        };
        let Some(sites) = self.by_name.get(bare) else {
            return silent();
        };
        let others = self
            .defined_in
            .get(&defined_key(&own_family, bare))
            .is_some_and(|hosts| {
                hosts
                    .iter()
                    .any(|host| owner.as_ref().is_none_or(|own| host != own))
            });
        // a biztos hívók: (név, a definíció fájljából jön-e, tesztfájlból jön-e)
        let mut sure: Vec<(&str, bool, bool)> = Vec::new();
        let mut guessed: Vec<&str> = Vec::new();
        // a nyelvcsalád hívásai ezen a néven (a más típusra szólók is): ha egy sincs, a definíció hívatlan
        let mut named = 0usize;
        for site in sites.iter().filter(|site| *site.family == *own_family) {
            named += 1;
            let caller: &str = &site.caller;
            let is_sure = match (&site.owner, &owner) {
                (_, None) => true,
                (Some(called), Some(own)) if called == own => true,
                (Some(called), Some(_)) if self.types.contains(called) => continue,
                // ismeretlen fogadó: csak akkor biztos, ha más típus nem definiálja ugyanezt a nevet
                _ => !others,
            };
            if is_sure {
                if !sure.iter().any(|(known, _, _)| *known == caller) {
                    sure.push((caller, *site.file == *file, site.test));
                }
            } else if !guessed.contains(&caller) {
                guessed.push(caller);
            }
        }
        if named == 0 {
            return silent();
        }
        guessed.retain(|caller| !sure.iter().any(|(known, _, _)| known == caller));
        let tests = sure.iter().filter(|(_, _, test)| *test).count();
        // a minta: előbb a definíció fájljának (nem teszt) hívói, utána a többi fájléi; a saját fájl modul nevű
        // tárolója (`classification.py::fbeta_score`) nem kell a név elé
        let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let module = format!("{base}::");
        let mut sample: Vec<String> = Vec::new();
        for local in [true, false] {
            for &(caller, same, test) in &sure {
                if sample.len() >= SAMPLE_MAX {
                    break;
                }
                if test || same != local {
                    continue;
                }
                let shown = if same {
                    caller.strip_prefix(module.as_str()).unwrap_or(caller)
                } else {
                    caller
                };
                sample.push(shown.to_owned());
            }
        }
        Callers {
            count: sure.len(),
            sample,
            tests,
            guessed: guessed.len(),
            uncalled: false,
        }
    }
}
