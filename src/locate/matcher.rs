//! Egy fájl egyezései a kifejezésekre, a szűkített tényekből (definíciók, fájlnév, név-részletek, string-literálok,
//! hívások) — forrásfájl olvasása nélkül. A kifejezések kevesen vannak, ezért fájlonként egyetlen menet a tényeken.
//! A több szavas kifejezés (`Phrase`) csak string-literálra illeszt, egészében; a `route::név` (`Route`) a névvel
//! egyenlő string-literálra (a `routes/*.php` fájlban definíció: `->name('név')`) és a `route::név` hívásra.

use std::path::Path;

use super::callers::{CallerCounts, Callers};
use super::terms::{
    Term, TermKind, glob_matches, lower_into, same_word, short_name, split_member, words,
};
use crate::model::FileGraph;
use crate::packages::{Inertia, Packages};

/// Az egyezés fajtája, a legerősebbtől a leggyengébbig (a sorrend a rangsor és a kiírás sorrendje is).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Kind {
    /// Legalább két, egymást követő kifejezés sorban összefűzve pontosan egy tároló (osztály, komponens, modul)
    /// vagy a fájlnév szavait adja (`work` + `order` ~ `WorkOrder`, `work_orders.php`; `cancel` + `event` +
    /// `registration` ~ `CancelEventRegistration`): a fájl maga a keresett dolog. Metódusnál / konstansnál ugyanez
    /// `Definition`.
    Whole,
    /// A konténer (osztály, struct, komponens, modul), metódus / függvény, konstans vagy property / mező neve maga a
    /// kifejezés; a `route::név` kifejezésnél az útvonal definíciója (`routes/*.php`: `->name('név')`).
    Definition,
    /// A fájl neve a kifejezés (kiterjesztéssel vagy anélkül), vagy az út vége (`pages/checkout.vue`).
    FileName,
    /// A fájl vagy a tároló neve a kifejezés + egy szerep-utótag (`refund` ~ `RefundService`, `RefundController`,
    /// `refund_repository.py`): a fogalom saját modulja — a puszta név-részletnél (`RefundApprovedMail`) erősebb jel.
    RoleName,
    /// Az út egy mappájának neve a kifejezés (`opensearch` ~ `apis/recommend/opensearch/article_analyze.py`): a
    /// fájlnévnél gyengébb jel, a fájl témáját adja.
    PathPart,
    /// A kifejezés szavai egy név szavai között (`refund` ~ `RefundJob`, `refunds_table`).
    NamePart,
    /// Egy string-literál tartalmazza a kifejezést (útvonal, fordítási kulcs, oszlopnév).
    StringLit,
    /// Egy hívás célja illik a kifejezésre (pontos név vagy név-részlet) — a hívó fájlt hozza.
    Call,
    /// Gráf-közelség: a fájl egy definíciója a hívásgráfban közel áll a kifejezés egyező definícióihoz (`near`); a
    /// matcher nem adja, csak a szöveges rangsor utáni lépés.
    Graph,
    /// Egy string-literál egy szavának csak az eleje a kifejezés (`unread` ~ `'unreadable image'`): a leggyengébb jel,
    /// a teljes szavas (vagy ragozott: `orders`, `cancelled`) string-egyezés `StringLit`.
    StringPart,
}

/// Amire az egyezés mutat a fájlban.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Symbol {
    File,
    /// Az út egy mappája (`name`: ahogy az útban áll).
    Dir {
        name: String,
    },
    Container {
        kind: String,
        name: String,
        line: u32,
        end: u32,
    },
    Method {
        container: Option<String>,
        name: String,
        line: u32,
        end: u32,
        /// Hívható-e (a `name()` jelölés): a stíluslap-szabály, a címsor, a JSON-kulcs nem az.
        callable: bool,
        callers: Callers,
        /// A tároló és a név közti elválasztó a fájl nyelvén: `::` (PHP, Rust) vagy `.`.
        sep: &'static str,
    },
    Constant {
        name: String,
        line: u32,
    },
    /// Property / mező (PHP-ban `$`-jellel: `$fillable`).
    Property {
        container: Option<String>,
        name: String,
        line: u32,
    },
    /// JSON-kulcs (a teljes kulcs-út: `devDependencies.laravel-vite-plugin`).
    Key {
        name: String,
        line: u32,
    },
    Str {
        value: String,
        line: u32,
        /// A stringet tartalmazó függvény / metódus; modul- vagy osztályszinten `None`.
        caller: Option<String>,
    },
    Call {
        caller: Option<String>,
        target: String,
        line: u32,
    },
    /// A fájl hívásai egy csomagot használnak (`name`: a teljes név, `label`: a rövid címke).
    Package {
        name: String,
        label: String,
        line: u32,
    },
    /// Inertia-oldal render-helye (`page`: a page-név, `site`: a hívó, `BoardController::show`).
    Page {
        page: String,
        site: String,
        line: u32,
    },
    /// A kifejezés definícióihoz a gráfban közel álló definíció (`Kind::Graph`): `name` a címkéje
    /// (`StockService::release`), `via` a szomszédos egyező definíció, ha van; `calls`: a `name` hívja a `via`-t
    /// (különben a `via` hívja őt).
    Near {
        name: String,
        line: u32,
        end: u32,
        via: Option<String>,
        calls: bool,
    },
    /// Közös-változás társ (`Kind::Graph`): a git-története szerint a `seed` magfájllal együtt módosul (`cochange`).
    Together {
        seed: String,
    },
}

/// Egy egyezés: melyik kifejezés (index a kifejezés-listában), milyen fajta, mire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub term: usize,
    pub kind: Kind,
    pub symbol: Symbol,
}

/// A szerep-utótagok (`RoleName`): a név utolsó szava, ha előtte pontosan a kifejezés szavai állnak.
const ROLE_SUFFIXES: &[&str] = &[
    "service",
    "controller",
    "repository",
    "repo",
    "manager",
    "handler",
    "provider",
    "gateway",
    "client",
    "api",
    "store",
    "model",
    "processor",
    "resolver",
    "facade",
    "engine",
    "module",
    "router",
    "helper",
    "helpers",
    "util",
    "utils",
    "dao",
    "action",
    "page",
    "view",
];

/// A hívás hiánya ezeknél a metódusneveknél nem jelent holt kódot: a keretrendszer, a nyelv vagy egy trait hívja.
const HOOK_NAMES: &[&str] = &[
    "handle",
    "boot",
    "booted",
    "register",
    "render",
    "mount",
    "main",
    "run",
    "setup",
    "teardown",
    "up",
    "down",
    "rules",
    "authorize",
    "toarray",
    "definition",
    "build",
    "fmt",
    "from",
    "into",
    "try_from",
    "default",
    "drop",
    "clone",
    "eq",
    "hash",
    "next",
    "deref",
    "new",
];

/// Az ilyen végű osztály metódusait jellemzően a keretrendszer hívja (útvonal, esemény, sor, parancs).
const ENTRY_CLASS_SUFFIXES: &[&str] = &[
    "controller",
    "listener",
    "subscriber",
    "job",
    "command",
    "middleware",
    "observer",
    "policy",
    "provider",
    "request",
    "resource",
    "mail",
    "notification",
    "rule",
    "seeder",
    "factory",
    "handler",
    "event",
    "exception",
    "migration",
    "component",
    "cast",
    "scope",
    "test",
    "tests",
];

/// A név (a szavai: `ident_words`) a kifejezés + egy szerep-utótag-e: `refund` ~ `RefundService`, `work order` ~
/// `WorkOrdersController` (egyes / többes szám tűréssel); a hosszabb név (`RefundEventServiceProvider`) nem az.
fn role_name(term: &Term, ident_words: &[String]) -> bool {
    let Some((last, head)) = ident_words.split_last() else {
        return false;
    };
    !term.words.is_empty()
        && head.len() == term.words.len()
        && ROLE_SUFFIXES.contains(&last.as_str())
        && head.iter().zip(&term.words).all(|(x, w)| same_word(x, w))
}

/// Egy útvonal a route-táblából egy `route::` kifejezésre: a route-fájl (a gyökérhez relatív, `/`-rel), a sora és a
/// címkéje (a route neve, vagy `GET /uri`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteDef {
    pub term: usize,
    pub file: String,
    pub line: u32,
    pub label: String,
}

/// A kifejezések illesztése egy fájl tényeire.
pub(crate) struct Matcher<'a> {
    terms: &'a [Term],
    callers: &'a CallerCounts,
    /// A projekt csomagjai (a „használja a csomagot” egyezéshez); manifest nélkül `None`.
    packages: Option<&'a Packages>,
    /// A `route::` kifejezések definíciói a Laravel route-táblából (resource / csoport-előtagos név is).
    routes: &'a [RouteDef],
    /// A kifejezések kisbetűs alakja `/` elválasztóval (a fájlnév- és út-egyezéshez), kifejezésenként egyszer.
    slashed: Vec<String>,
    /// Van-e `Típus::név` alakú kifejezés: enélkül a definíciók tulajdonosát nem kell kisbetűsíteni.
    has_member: bool,
    /// Van-e legalább két egymást követő, összefűzhető (név / fogalom) kifejezés: enélkül nincs `joined_run`.
    joinable: bool,
}

impl<'a> Matcher<'a> {
    pub(crate) fn new(terms: &'a [Term], callers: &'a CallerCounts) -> Self {
        Self {
            terms,
            callers,
            packages: None,
            routes: &[],
            slashed: terms
                .iter()
                .map(|term| term.lower.replace('\\', "/"))
                .collect(),
            has_member: terms.iter().any(|term| term.member.is_some()),
            joinable: terms.windows(2).any(|pair| pair.iter().all(Self::joins)),
        }
    }

    /// Összefűzhető-e a kifejezés a szomszédjával: sima név / fogalom, `Típus::név` alak nélkül.
    fn joins(term: &Term) -> bool {
        term.is_plain() && term.member.is_none() && !term.words.is_empty()
    }

    /// Az egymást követő kifejezések (legalább kettő) sávja, amelynek szavai sorban, hiánytalanul kiadják az
    /// azonosító szavait (`ident`; egyes / többes szám tűréssel): `work` + `order` ~ [`work`, `orders`]. Az
    /// azonosító minden szavát le kell fedni — a `WorkOrderController` a `work` + `order` párra nem ilyen.
    fn joined_run(&self, ident: &[String]) -> Option<std::ops::Range<usize>> {
        if !self.joinable || ident.len() < 2 {
            return None;
        }
        for start in 0..self.terms.len() {
            let mut covered = 0;
            for (at, term) in self.terms.iter().enumerate().skip(start) {
                if !Self::joins(term) {
                    break;
                }
                let rest = &ident[covered..];
                if term.words.len() > rest.len()
                    || !term.words.iter().zip(rest).all(|(w, x)| same_word(x, w))
                {
                    break;
                }
                covered += term.words.len();
                if covered == ident.len() {
                    if at > start {
                        return Some(start..at + 1);
                    }
                    break;
                }
            }
        }
        None
    }

    /// A route-tábla definícióival (`route_hits`).
    pub(crate) fn with_routes(mut self, routes: &'a [RouteDef]) -> Self {
        self.routes = routes;
        self
    }

    /// A `route::név` / `route:GET:/uri` kifejezés definíciója a route-táblából: a route sora a route-fájlban, ha a
    /// string-egyezés (`->name('név')`) még nem adta meg — a `Route::resource` és a csoport-előtagos
    /// (`Route::name('orders.')`) név is így található meg.
    fn route_hits(&self, rel: &str, hits: &mut Vec<Hit>) {
        if self.routes.is_empty() {
            return;
        }
        let rel = rel.replace('\\', "/");
        for def in self.routes.iter().filter(|def| def.file == rel) {
            let known = hits.iter().any(|hit| {
                hit.term == def.term
                    && hit.kind == Kind::Definition
                    && matches!(&hit.symbol, Symbol::Str { line, .. } if *line == def.line)
            });
            if !known {
                let symbol = Symbol::Str {
                    value: def.label.clone(),
                    line: def.line,
                    caller: None,
                };
                Self::push(hits, def.term, Kind::Definition, symbol);
            }
        }
    }

    /// A csomag-egyezéssel (`package_hits`).
    pub(crate) fn with_packages(mut self, packages: Option<&'a Packages>) -> Self {
        self.packages = packages;
        self
    }

    /// A csomag-egyezések a fájl (`path`: abszolút út) már meglévő egyezései (`hits`) mellé: a kifejezés egy
    /// csomag neve vagy rövid neve (`guzzle`, `stripe`, `inertia`), és a fájl hívásai közül valamelyik ehhez a
    /// csomaghoz tartozik. Súlya a név-részleté; csak az a kifejezés kapja, amelyre a fájlban nincs legalább
    /// név-részlet erősségű egyezés.
    pub(crate) fn package_hits(&self, path: &Path, graph: &FileGraph, hits: &mut Vec<Hit>) {
        let Some(packages) = self.packages else {
            return;
        };
        let open: Vec<usize> = self
            .terms
            .iter()
            .enumerate()
            .filter(|(i, term)| {
                term.kind == TermKind::Name
                    && !hits
                        .iter()
                        .any(|hit| hit.term == *i && hit.kind <= Kind::NamePart)
            })
            .map(|(i, _)| i)
            .collect();
        if open.is_empty() {
            return;
        }
        for call in &graph.calls {
            let Some(package) = packages.package_of_call(path, call) else {
                continue;
            };
            for &i in &open {
                if package.matches_term(&self.terms[i].lower) {
                    let symbol = Symbol::Package {
                        name: package.name.clone(),
                        label: package.label().to_owned(),
                        line: call.line,
                    };
                    Self::push(hits, i, Kind::NamePart, symbol);
                }
            }
        }
    }

    /// Inertia-oldalak (a fájl `rel` útja a gyökérhez relatív): ha egy kifejezés egy page neve (`Board`,
    /// `Users/Index`), a render-helye (a controller / route-fájl) a page-név string-egyezése helyett `page ←
    /// BoardController::show` indoklást kap (ha a string-egyezés nincs meg, string-súlyú új egyezésként), a page-fájl
    /// pedig a fájlnév-egyezést, ha még nincs (`Users/Index` → `Pages/Users/Index.vue`). A súlyok a régiek.
    pub(crate) fn page_hits(&self, rel: &str, inertia: &Inertia, hits: &mut Vec<Hit>) {
        let rel = rel.replace('\\', "/");
        let page_name = inertia.page_name(&rel).map(|name| name.to_lowercase());
        for (i, term) in self.terms.iter().enumerate() {
            if !term.is_plain() {
                continue;
            }
            for site in inertia
                .sites()
                .iter()
                .filter(|site| site.file == rel && site.page.to_lowercase() == term.lower)
            {
                let symbol = Symbol::Page {
                    page: site.page.clone(),
                    site: site.caller_label(),
                    line: site.line,
                };
                let same_string = hits.iter_mut().find(|hit| {
                    hit.term == i
                        && matches!(&hit.symbol, Symbol::Str { line, .. } if *line == site.line)
                });
                match same_string {
                    Some(hit) => hit.symbol = symbol,
                    None => Self::push(hits, i, Kind::StringLit, symbol),
                }
            }
            let own_page = page_name.as_deref() == Some(term.lower.as_str());
            if own_page
                && !hits
                    .iter()
                    .any(|hit| hit.term == i && hit.kind == Kind::FileName)
            {
                Self::push(hits, i, Kind::FileName, Symbol::File);
            }
        }
    }

    /// A fájl összes egyezése. `rel`: a gyökérhez relatív út; `code`: kódfájl-e. A dokumentum / adat (md, html, json) a
    /// fájlnevével, a JSON még a kulcsával is illeszthető — de csak pontosan (a teljes kulcs-út vagy az utolsó
    /// tagja, `laravel-vite-plugin`, `scripts.build`): a címsorok és a név-részletek zajt adnának.
    pub(crate) fn file_hits(&self, rel: &str, graph: &FileGraph, code: bool) -> Vec<Hit> {
        let mut hits = Vec::new();
        self.file_name(rel, code, &mut hits);
        if code {
            self.definitions(rel, graph, &mut hits);
            self.properties(rel, graph, &mut hits);
            self.strings(rel, graph, &mut hits);
            self.calls(graph, &mut hits);
            self.route_hits(rel, &mut hits);
        } else {
            self.document_keys(graph, &mut hits);
        }
        hits
    }

    /// A legtöbb kifejezést egyesítő azonosító (definíció neve vagy fájlnév) független kifejezéseinek száma a fájl
    /// egyezéseiből: `toggleFavorite` a `toggle` + `favorite` kifejezésekre 2. A string-literál és a hívás nem
    /// számít (csak a fájlban definiált név és a fájl neve).
    pub(crate) fn multi_terms(&self, hits: &[Hit]) -> usize {
        let mut groups: Vec<(&Symbol, Vec<usize>)> = Vec::new();
        for hit in hits.iter().filter(|hit| identifier_hit(hit)) {
            match groups.iter().position(|(symbol, _)| *symbol == &hit.symbol) {
                Some(at) => {
                    let terms = &mut groups[at].1;
                    if !terms.contains(&hit.term) {
                        terms.push(hit.term);
                    }
                }
                None => groups.push((&hit.symbol, vec![hit.term])),
            }
        }
        groups
            .iter()
            .map(|(_, terms)| self.independent(terms))
            .max()
            .unwrap_or(0)
    }

    /// A független kifejezések száma: amelyiknek minden szavát egy másik kifejezés szavai lefedik (`refund` a
    /// `RefundController` mellett; az azonos szavú `favorite` / `favorites` párból a későbbi), nem számít külön.
    fn independent(&self, terms: &[usize]) -> usize {
        terms
            .iter()
            .filter(|&&a| {
                !terms
                    .iter()
                    .any(|&b| b != a && self.covers(b, a) && (b < a || !self.covers(a, b)))
            })
            .count()
    }

    /// Az `outer` kifejezés szavai között megvan-e az `inner` minden szava (egyes / többes szám tűréssel).
    fn covers(&self, outer: usize, inner: usize) -> bool {
        let (Some(outer), Some(inner)) = (self.terms.get(outer), self.terms.get(inner)) else {
            return false;
        };
        !inner.words.is_empty()
            && inner
                .words
                .iter()
                .all(|w| outer.words.iter().any(|x| same_word(x, w)))
    }

    /// A JSON-kulcsok (`kind: key`) pontos egyezése: a teljes kulcs-út vagy az utolsó tagja.
    fn document_keys(&self, graph: &FileGraph, hits: &mut Vec<Hit>) {
        for key in graph.constants.iter().filter(|k| k.kind == "key") {
            let path = key.name.to_lowercase();
            let last = path.rsplit('.').next().unwrap_or(&path);
            for (i, term) in self.terms.iter().enumerate() {
                if term.is_plain() && (term.lower == path || term.lower == last) {
                    let symbol = Symbol::Key {
                        name: key.name.clone(),
                        line: key.line,
                    };
                    Self::push(hits, i, Kind::Definition, symbol);
                }
            }
        }
    }

    fn push(hits: &mut Vec<Hit>, term: usize, kind: Kind, symbol: Symbol) {
        hits.push(Hit { term, kind, symbol });
    }

    fn file_name(&self, rel: &str, code: bool, hits: &mut Vec<Hit>) {
        let path = rel.replace('\\', "/").to_lowercase();
        let name = path.rsplit('/').next().unwrap_or(&path);
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        // a szavak az eredeti írásmódból (a kisbetűsítés a camelCase-határt eltüntetné)
        let original = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
        let stem_words = words(original.rsplit_once('.').map_or(original, |(stem, _)| stem));
        // a kifejezések sorban összefűzve a fájlnév törzse (`work` + `order` ~ `WorkOrder.php`)
        let joined = if code {
            self.joined_run(&stem_words)
        } else {
            None
        };
        for (i, term) in self.terms.iter().enumerate() {
            // `*Samples.js` / `src/**/*.vue`: fájlnév-minta a (kisbetűs) relatív útra
            if term.kind == TermKind::Glob {
                if glob_matches(&self.slashed[i], &path) {
                    Self::push(hits, i, Kind::FileName, Symbol::File);
                }
                continue;
            }
            if !term.is_plain() {
                continue;
            }
            // `Samples.js`: pontos fájlnév (a törzs mint közönséges kifejezés alább külön is illeszt)
            if let Some(file) = &term.file
                && (name == file.as_str()
                    || (file.contains('/')
                        && (path == *file || path.ends_with(&format!("/{file}")))))
            {
                Self::push(hits, i, Kind::FileName, Symbol::File);
                continue;
            }
            let t = self.slashed[i].as_str();
            // az út vége `/t` (a minta összefűzése nélkül)
            let tail = || path.strip_suffix(t).is_some_and(|rest| rest.ends_with('/'));
            let exact = name == t || stem == t || (t.contains('/') && (path == t || tail()));
            if exact {
                Self::push(hits, i, Kind::FileName, Symbol::File);
            } else if joined.as_ref().is_some_and(|run| run.contains(&i)) {
                Self::push(hits, i, Kind::Whole, Symbol::File);
            } else if code && term.matches_words(&stem_words) {
                if role_name(term, &stem_words) {
                    Self::push(hits, i, Kind::RoleName, Symbol::File);
                    // a fogalom saját mappájában álló szerep-fájl (`Refunds/RefundService.php`): a mappa külön
                    // egyezés, a rangsor a kettőt összeadja
                    if !t.contains('/')
                        && let Some(dir) = dir_match(rel, term)
                    {
                        Self::push(hits, i, Kind::PathPart, Symbol::Dir { name: dir });
                    }
                } else {
                    Self::push(hits, i, Kind::NamePart, Symbol::File);
                }
            } else if code
                && !t.contains('/')
                && let Some(dir) = dir_match(rel, term)
            {
                Self::push(hits, i, Kind::PathPart, Symbol::Dir { name: dir });
            }
        }
    }

    /// A hívó-index „nincs hívó” jelzése megáll-e a metódusra (`callers: 0`, a rangsorban hátrébb): csak valódi
    /// osztály / struct hívható metódusára, ha a hívás hiánya tényleg holt kódra utal — nem tesztfájl, a tároló nem
    /// örököl és nem valósít meg semmit (a szülő / interfész felől hívhatják), a neve nem keretrendszer-belépési
    /// pont (`…Controller`, `…Job`), a metódus nem mágikus és nem ismert horog (`handle`, `boot`, `fmt`).
    fn provably_uncalled(rel: &str, graph: &FileGraph, m: &crate::model::Method) -> bool {
        let Some(owner) = m.container.as_deref() else {
            return false;
        };
        let Some(container) = graph.containers.iter().find(|c| c.name == owner) else {
            return false;
        };
        let inherits = [
            container.extends.as_ref(),
            container.implements.as_ref(),
            container.traits.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|names| !names.is_empty());
        if !matches!(container.kind.as_str(), "class" | "struct") || inherits {
            return false;
        }
        let name = split_member(&m.name).1.to_lowercase();
        if name.starts_with("__") || name.starts_with("test") || HOOK_NAMES.contains(&name.as_str())
        {
            return false;
        }
        let entry_class = words(short_name(owner))
            .last()
            .is_some_and(|last| ENTRY_CLASS_SUFFIXES.contains(&last.as_str()));
        !entry_class && !super::rank::is_test_path(rel)
    }

    fn definitions(&self, rel: &str, graph: &FileGraph, hits: &mut Vec<Hit>) {
        // a fájlról elnevezett modul-tároló (`module stride_tricks.py`) ugyanazt mondaná, mint a fájlnév-egyezés:
        // kimarad, hogy ne vigyen el egy indoklás-sort
        let base = graph.file.rsplit(['/', '\\']).next().unwrap_or("");
        let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
        for c in &graph.containers {
            if c.kind == "module"
                && (c.name.eq_ignore_ascii_case(base) || c.name.eq_ignore_ascii_case(stem))
            {
                continue;
            }
            let symbol = || Symbol::Container {
                kind: c.kind.clone(),
                name: c.name.clone(),
                line: c.line,
                end: c.end_line,
            };
            self.name_hits(&c.name, None, Kind::Whole, symbol, hits);
        }
        for m in &graph.methods {
            let symbol = || {
                let callable = !crate::query::format::parens(m).is_empty();
                let mut callers = self
                    .callers
                    .of(m.container.as_deref(), &m.name, &graph.file);
                callers.uncalled =
                    callers.uncalled && callable && Self::provably_uncalled(rel, graph, m);
                Symbol::Method {
                    container: m.container.clone(),
                    name: m.name.clone(),
                    line: m.line,
                    end: m.end_line.unwrap_or(m.line),
                    callable,
                    callers,
                    // only a real class / struct / trait container qualifies the row (a Python module-level
                    // function's container is the module itself): an empty separator means "print it bare"
                    sep: if graph.containers.iter().any(|c| {
                        c.kind != "module" && m.container.as_deref() == Some(c.name.as_str())
                    }) {
                        container_sep(&graph.file)
                    } else {
                        ""
                    },
                }
            };
            self.name_hits(
                &m.name,
                m.container.as_deref(),
                Kind::Definition,
                symbol,
                hits,
            );
        }
        for k in &graph.constants {
            let symbol = || Symbol::Constant {
                name: k.name.clone(),
                line: k.line,
            };
            self.name_hits(
                &k.name,
                k.container.as_deref(),
                Kind::Definition,
                symbol,
                hits,
            );
        }
    }

    /// Property-k / mezők (PHP property és promoted constructor property, TS/JS class field, Rust struct field,
    /// Swift / Python / Go property, Vue prop): a név pontosan (a `$` / `#` jel nélkül is: `fillable` = `$fillable`,
    /// vagy `Típus::$név`) definíció, a szavai között név-részlet.
    fn properties(&self, rel: &str, graph: &FileGraph, hits: &mut Vec<Hit>) {
        let php = crate::lang::filetype::is_php_path(rel);
        for p in &graph.properties {
            let bare = p.name.trim_start_matches(['$', '#']);
            if bare.is_empty() {
                continue;
            }
            let lower = bare.to_lowercase();
            // a tulajdonos csak a `Típus::név` alakú kifejezéshez kell
            let owner = p
                .container
                .as_deref()
                .filter(|_| self.has_member)
                .map(str::to_lowercase);
            let mut name_words: Option<Vec<String>> = None;
            for (i, term) in self.terms.iter().enumerate() {
                if !term.is_plain() {
                    continue;
                }
                let member = term.member.as_ref().is_some_and(|(want_owner, want_name)| {
                    want_name.trim_start_matches(['$', '#']) == lower
                        && owner
                            .as_deref()
                            .is_some_and(|o| short_name(o) == want_owner)
                });
                let kind = if term.lower.trim_start_matches(['$', '#']) == lower || member {
                    Kind::Definition
                } else if term.matches_words(name_words.get_or_insert_with(|| words(bare))) {
                    Kind::NamePart
                } else {
                    continue;
                };
                // a kiírt név: PHP-ban `$`-jellel, ahogy a forrásban áll
                let name = if php {
                    format!("${bare}")
                } else {
                    p.name.clone()
                };
                let symbol = Symbol::Property {
                    container: p.container.clone(),
                    name,
                    line: p.line,
                };
                Self::push(hits, i, kind, symbol);
            }
        }
    }

    /// Egy definíció neve: pontos egyezés (a név, a rövid neve, vagy `Típus::név`), különben név-részlet. Ha
    /// egymást követő kifejezések sorban összefűzve pontosan a (rövid) név szavait adják (`joined_run`), azok a
    /// kifejezések a `joined` fajtát kapják (tároló: `Whole`, metódus / konstans: `Definition`).
    fn name_hits(
        &self,
        name: &str,
        owner: Option<&str>,
        joined: Kind,
        symbol: impl Fn() -> Symbol,
        hits: &mut Vec<Hit>,
    ) {
        let lower = name.to_lowercase();
        // a tulajdonos csak a `Típus::név` alakú kifejezéshez kell
        let owner = owner.filter(|_| self.has_member).map(str::to_lowercase);
        // a JS objektum-literál metódusa (`api.refund`) a saját „típusát” a nevében hordja
        let (inner_owner, bare) = split_member(&lower);
        let mut name_words: Option<Vec<String>> = None;
        let run = if self.joinable {
            // a névtér és a tulajdonos nélkül (`App\Models\WorkOrder` → `WorkOrder`)
            let short = short_name(name);
            if short.len() == name.len() {
                self.joined_run(name_words.get_or_insert_with(|| words(name)))
            } else {
                self.joined_run(&words(short))
            }
        } else {
            None
        };
        for (i, term) in self.terms.iter().enumerate() {
            if !term.is_plain() {
                continue;
            }
            let exact = term.is_name(&lower)
                || term.is_member(owner.as_deref(), &lower)
                || term.is_member(inner_owner, bare);
            if exact {
                Self::push(hits, i, Kind::Definition, symbol());
            } else if run.as_ref().is_some_and(|run| run.contains(&i)) {
                Self::push(hits, i, joined, symbol());
            } else if term.matches_words(name_words.get_or_insert_with(|| words(name))) {
                // a tároló neve a kifejezés + szerep-utótag (`class RefundService`)
                let role = joined == Kind::Whole && role_name(term, &words(short_name(name)));
                let kind = if role { Kind::RoleName } else { Kind::NamePart };
                Self::push(hits, i, kind, symbol());
            }
        }
    }

    /// String-literálok: a név / fogalom szóhatáron kezdődő részstringként (legalább 3 betű; az `order` nem illik a
    /// `border`-re, de a `work_orders`-re, a `workOrder`-re igen), a CSS-osztálylistának látszó string kivételével
    /// (`w-full rounded-[4px] border`); a több szavas kifejezés egészében (a szóközök számától függetlenül), az
    /// útvonalnév pontosan — a `routes/` alatti PHP-fájlban definícióként.
    fn strings(&self, rel: &str, graph: &FileGraph, hits: &mut Vec<Hit>) {
        let route_kind = if is_route_file(rel) {
            Kind::Definition
        } else {
            Kind::StringLit
        };
        // a kisbetűsítés közös puffere: string-literálonként nincs új foglalás
        let mut value = String::new();
        for s in &graph.strings {
            lower_into(&mut value, &s.value);
            let mut flat: Option<String> = None;
            // CSS-osztálylista-e: csak akkor dől el, ha egy kifejezés egyáltalán illik a stringre
            let mut class_list: Option<bool> = None;
            for (i, term) in self.terms.iter().enumerate() {
                let kind = match &term.kind {
                    TermKind::Name => {
                        let found = if term.lower.chars().count() >= 3 {
                            word_match(&s.value, &value, &term.lower)
                        } else {
                            None
                        };
                        found
                            .filter(|_| !*class_list.get_or_insert_with(|| is_class_list(&s.value)))
                            .map(|whole| {
                                if whole {
                                    Kind::StringLit
                                } else {
                                    Kind::StringPart
                                }
                            })
                    }
                    TermKind::Phrase => {
                        let flat = flat.get_or_insert_with(|| collapse_spaces(&value));
                        flat.contains(&term.lower).then_some(Kind::StringLit)
                    }
                    TermKind::Route(name) => (value.trim() == name.as_str()).then_some(route_kind),
                    // a fájlnév-minta csak fájlnévre illik, stringre nem
                    TermKind::Glob => None,
                };
                if let Some(kind) = kind {
                    let symbol = Symbol::Str {
                        value: s.value.clone(),
                        line: s.line,
                        caller: enclosing(s.caller.as_deref()),
                    };
                    Self::push(hits, i, kind, symbol);
                }
            }
        }
    }

    fn calls(&self, graph: &FileGraph, hits: &mut Vec<Hit>) {
        // a kisbetűsítés közös pufferei: hívásonként nincs új foglalás
        let mut lower = String::new();
        let mut short_buf = String::new();
        let mut bare_buf = String::new();
        for call in graph.calls.iter().filter(|call| !call.is_dynamic()) {
            let target = call.resolved.as_deref().unwrap_or(&call.target);
            // a névtér nélkül: `App\Services\RefundService::processRefund` → `RefundService::processRefund`
            let short = target.rsplit('\\').next().unwrap_or(target);
            let (owner, bare) = split_member(short);
            if bare.is_empty() {
                continue;
            }
            lower_into(&mut lower, target);
            // ASCII célnál a kisbetűs alak bájtra ugyanott tagolódik: a rövid név, a név és a tulajdonos a `lower`
            // szeletei (a `short` a cél vége, a `bare` a `short` vége, az `owner` a `short` eleje); különben
            // részenként kisbetűsítve, mint eddig
            let ascii = target.is_ascii();
            if !ascii {
                lower_into(&mut short_buf, short);
                lower_into(&mut bare_buf, bare);
            }
            let owner_buf = owner.filter(|_| !ascii).map(str::to_lowercase);
            let short_lower = if ascii {
                &lower[lower.len() - short.len()..]
            } else {
                short_buf.as_str()
            };
            let bare_lower = if ascii {
                &short_lower[short_lower.len() - bare.len()..]
            } else {
                bare_buf.as_str()
            };
            let owner_lower = if ascii {
                owner.map(|o| &short_lower[..o.len()])
            } else {
                owner_buf.as_deref()
            };
            // a szavak az eredeti írásmódból (`processRefund` → `process`, `refund`)
            let mut bare_words: Option<Vec<String>> = None;
            for (i, term) in self.terms.iter().enumerate() {
                match term.kind {
                    TermKind::Name => {}
                    TermKind::Phrase | TermKind::Glob => continue,
                    // a JS-ben a `route('név')` hívás célja `route::név` (Ziggy)
                    TermKind::Route(_) => {
                        if lower == term.lower {
                            let symbol = Symbol::Call {
                                caller: enclosing(call.caller.as_deref()),
                                target: short.to_owned(),
                                line: call.line,
                            };
                            Self::push(hits, i, Kind::Call, symbol);
                        }
                        continue;
                    }
                }
                let exact = bare_lower == term.lower
                    || short_lower == term.lower
                    || lower == term.lower
                    || term.is_member(owner_lower, bare_lower);
                if exact || term.matches_words(bare_words.get_or_insert_with(|| words(bare))) {
                    let symbol = Symbol::Call {
                        caller: enclosing(call.caller.as_deref()),
                        target: short.to_owned(),
                        line: call.line,
                    };
                    Self::push(hits, i, Kind::Call, symbol);
                }
            }
        }
    }
}

/// Azonosító-egyezés-e: egy definíció neve vagy a fájlnév illik a kifejezésre (pontosan vagy név-részletként). A
/// property / mező nem számít: a sok modellben ismétlődő mező (`user_id`) ne emelje a fájlt a pontos szintre.
fn identifier_hit(hit: &Hit) -> bool {
    let kind = matches!(
        hit.kind,
        Kind::Whole | Kind::Definition | Kind::FileName | Kind::RoleName | Kind::NamePart
    );
    let symbol = match hit.symbol {
        Symbol::File
        | Symbol::Container { .. }
        | Symbol::Method { .. }
        | Symbol::Constant { .. } => true,
        Symbol::Property { .. }
        | Symbol::Dir { .. }
        | Symbol::Key { .. }
        | Symbol::Str { .. }
        | Symbol::Call { .. }
        | Symbol::Package { .. }
        | Symbol::Page { .. }
        | Symbol::Near { .. }
        | Symbol::Together { .. } => false,
    };
    kind && symbol
}

/// A stringet / hívást tartalmazó függvény neve a kiíráshoz; a modul- / osztályszintű pszeudo-hívó (`__module__`,
/// `__top__`) és a Vue `setup` blokk nem függvény: `None`.
pub(crate) fn enclosing(caller: Option<&str>) -> Option<String> {
    caller
        .filter(|name| !name.is_empty() && !matches!(*name, "__module__" | "__top__" | "setup"))
        .map(str::to_owned)
}

/// Az út (`rel`) mappái közül a fájlhoz legközelebbi, amelyiknek a neve a kifejezés (kis- / nagybetűtől
/// függetlenül), vagy a szavai között a kifejezés minden szava megvan (`open_search` ~ `OpenSearch`); legalább 3
/// betűs kifejezésre. A találat a mappa neve, ahogy az útban áll.
fn dir_match(rel: &str, term: &Term) -> Option<String> {
    if term.lower.chars().count() < 3 {
        return None;
    }
    let mut segments = rel.rsplit(['/', '\\']);
    // az utolsó tag a fájl neve
    segments.next();
    segments
        .find(|dir| dir.to_lowercase() == term.lower || term.matches_words(&words(dir)))
        .map(str::to_owned)
}

/// A `needle` (kisbetűs) szóhatáron kezdődik-e a stringben (`lower`: a string kisbetűsítve, `original`: ahogy a
/// forrásban áll): a string elején, nem betű / számjegy után (`work_orders`, `/work-orders`, `orders.status`), vagy
/// camelCase-határon (`workOrder`; csak ASCII stringnél, ahol a két alak bájtra együtt áll). A vége szabad
/// (`cancel` ~ `cancelled`). A nem betűvel / számjeggyel kezdődő kifejezés (`$fillable`, `--name`) részstringként.
#[cfg(test)]
pub(crate) fn starts_a_word(original: &str, lower: &str, needle: &str) -> bool {
    word_match(original, lower, needle).is_some()
}

/// Ragozó végződések: a szó a kifejezés + ilyen végződés (`orders`, `cancelled`, `loading`) — egész szavas egyezés.
const INFLECTIONS: &[&str] = &["s", "es", "d", "ed", "ing"];

/// Szóhatáron kezdődő egyezés a stringben (`starts_a_word`): `Some(true)`, ha legalább egy előfordulás egész szó
/// (utána szóhatár, camelCase-határ, vagy csak ragozó végződés: `orders`, `cancelled`), `Some(false)`, ha csak egy
/// hosszabb szó eleje (`unread` ~ `unreadable`), `None`, ha nem illik.
pub(crate) fn word_match(original: &str, lower: &str, needle: &str) -> Option<bool> {
    if !needle.chars().next().is_some_and(char::is_alphanumeric) {
        return lower.contains(needle).then_some(true);
    }
    let aligned = original.is_ascii() && original.len() == lower.len();
    let bytes = original.as_bytes();
    let mut found = None;
    for (at, _) in lower.match_indices(needle) {
        let starts = match lower[..at].chars().next_back() {
            None => true,
            Some(prev) if !prev.is_alphanumeric() => true,
            // camelCase-határ az eredeti írásmódban: nagybetű kisbetű / számjegy után, vagy egy nagybetűs rövidítés
            // vége (`HTTPServer` → `server`)
            Some(_) => {
                aligned
                    && bytes[at].is_ascii_uppercase()
                    && (!bytes[at - 1].is_ascii_uppercase()
                        || bytes.get(at + 1).is_some_and(u8::is_ascii_lowercase))
            }
        };
        if !starts {
            continue;
        }
        if ends_a_word(bytes, lower, at + needle.len(), needle, aligned) {
            return Some(true);
        }
        found = Some(false);
    }
    found
}

/// A `lower[end..]` a szó vége-e: nem betű, camelCase-határ (`unreadCount`), vagy csak ragozó végződés (a
/// kettőzött mássalhangzóval is: `cancel` → `cancelled`).
fn ends_a_word(bytes: &[u8], lower: &str, end: usize, needle: &str, aligned: bool) -> bool {
    let rest = &lower[end..];
    let Some(next) = rest.chars().next() else {
        return true;
    };
    if !next.is_alphabetic() || (aligned && bytes[end].is_ascii_uppercase()) {
        return true;
    }
    let tail_len = rest
        .char_indices()
        .find(|&(at, c)| !c.is_lowercase() || (aligned && bytes[end + at].is_ascii_uppercase()))
        .map_or(rest.len(), |(at, _)| at);
    let tail = &rest[..tail_len];
    if INFLECTIONS.contains(&tail) {
        return true;
    }
    // kettőzött utolsó mássalhangzó: `cancel` + `led`, `stop` + `ping`
    let last = needle.chars().next_back();
    let mut chars = tail.chars();
    chars.next() == last && INFLECTIONS.contains(&chars.as_str()) && chars.as_str().len() >= 2
}

/// CSS-osztálylistának látszik-e a string (Tailwind / utility osztályok: `w-full rounded-[4px] border`,
/// `order-2 md:order-1`): legalább két szóközzel tagolt darab, mind osztálynév-karakterekből (kisbetű, számjegy,
/// `- _ : / . [ ] # % ! & > * ( ) +`), és legalább kettő — a daraboknak legalább a fele — `-` vagy `:` jelet
/// tartalmaz. Egy mondat vagy felirat (nagybetű, írásjel, kevés kötőjel) nem ilyen.
pub(crate) fn is_class_list(value: &str) -> bool {
    let mut tokens = 0usize;
    let mut marked = 0usize;
    for token in value.split_whitespace() {
        let class_like = token.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_:/.[]#%!&>*()+".contains(&b)
        });
        // mondatvégi írásjel (`first-class.`) nem osztálynév vége
        if !class_like || token.ends_with(['.', ':', '!']) {
            return false;
        }
        tokens += 1;
        if token.contains(['-', ':']) {
            marked += 1;
        }
    }
    tokens >= 2 && marked >= 2 && marked * 2 >= tokens
}

/// Útvonal-definíciós fájl-e: PHP-fájl a `routes/` mappában (Laravel: `routes/web.php`, `routes/api.php`; a
/// projekt-gyökérhez vagy egy modulhoz relatívan).
fn is_route_file(rel: &str) -> bool {
    let path = rel.replace('\\', "/").to_ascii_lowercase();
    path.ends_with(".php") && (path.starts_with("routes/") || path.contains("/routes/"))
}

/// A szóközök (sortörés, tab, több szóköz) egy szóközre cserélve.
fn collapse_spaces(text: &str) -> String {
    crate::core::text::collapse_ws(text)
}

/// A `Tároló<sep>metódus` elválasztója a fájl kiterjesztése szerint: PHP és Rust `::`, a többi nyelv `.`.
pub(crate) fn container_sep(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext.to_ascii_lowercase().as_str() {
        "php" | "phtml" | "rs" => "::",
        _ => ".",
    }
}
