//! A fájl-szintű, irányítatlan, súlyozott gráf a hívásgráfból: csomópont = a hatókör egy (nem teszt, nem vendor)
//! fájlja, él = a két fájl közti hívások összesített súlya.
//!
//! Súlyok (egész egységben, `UNIT` = 1.0): biztos és közvetett (`Via`) hívás, keretrendszer-bekötés (event, job,
//! observer, notification) és kliens-oldali HTTP-kérés 1.0, találgatás 0.3. A HTTP-kérés az útvonal-csomóponton át
//! (`routes/api.php`) a controllerhez köt: a route-fájl nem lesz közös szomszéd. Az útvonal-definíció (`wire_route`)
//! nem számít (a route-fájl minden controllert hívna), a `Leaf` (külső / keretrendszer) cél sem. Inertia-render
//! (`Inertia::render('Orders/Show')`) a page-komponenshez köt (1.0). A sok fájlhoz kötött „hub” (közös ős-controller,
//! segédfüggvény-fájl) élei a fokszám logaritmusával osztódnak (`adjacency`).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::super::graph::{Certainty, FLAG_SYNTHETIC, FLAG_TEST, Node, category_name};
use super::super::project::{Project, Scope};
use super::louvain::Adjacency;
use crate::locate::rank::is_test_path;

/// Egy biztos hívás súlya (1.0).
pub(super) const UNIT: u64 = 10;
/// A találgatás súlya (0.3).
const GUESS: u64 = 3;
/// A Louvain-súly szorzója a hub-osztás előtt (hogy az osztás után is maradjon felbontás).
const SCALE: u64 = 4;

/// Két fájl kapcsolata: a hívások összesített súlya és darabszáma.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Link {
    pub weight: u64,
    pub calls: u32,
}

/// A fájl-gráf: a fájlok az útjuk szerint rendezve (a sorszám a Louvain csomópont-sorrendje, így a kimenet a
/// platformtól és a beolvasás sorrendjétől független).
#[derive(Debug, Default)]
pub(super) struct FileNet {
    /// Lokális sorszám → projekthez viszonyított, `/`-es út.
    pub paths: Vec<String>,
    /// `(a, b)`, `a < b` → a kapcsolat.
    pub links: BTreeMap<(usize, usize), Link>,
}

/// Vendor / `node_modules` alatti fájl: nem a projekt saját funkciója.
fn foreign(rel: &str) -> bool {
    rel.starts_with("vendor/")
        || rel.contains("/vendor/")
        || rel.starts_with("node_modules/")
        || rel.contains("/node_modules/")
}

/// Route-definíciós fájl (`routes/api.php`, `routes/web.php`): a felső szintje nem köt funkciót.
fn route_file(rel: &str) -> bool {
    rel.starts_with("routes/") || rel.contains("/routes/")
}

/// Útvonal-csomópont (`POST /api/refunds`): szintetikus, de nem a fájl `__top__`-ja.
fn route_node(node: &Node) -> bool {
    node.has(FLAG_SYNTHETIC) && node.name.as_ref() != "__top__"
}

fn weight_of(certainty: Certainty) -> u64 {
    match certainty {
        Certainty::Certain | Certainty::Via => UNIT,
        Certainty::Guess => GUESS,
    }
}

/// A page-név kulcsa egy page-fájlból: a `Pages/` / `pages/` utáni rész kiterjesztés nélkül
/// (`resources/js/Pages/Orders/Show.vue` → `Orders/Show`).
pub(super) fn page_key(rel: &str) -> Option<&str> {
    let after = ["/Pages/", "/pages/"]
        .iter()
        .find_map(|dir| rel.rfind(dir).map(|at| &rel[at + dir.len()..]))
        .or_else(|| {
            rel.strip_prefix("Pages/")
                .or_else(|| rel.strip_prefix("pages/"))
        })?;
    let stem = after.rsplit_once('.').map_or(after, |(stem, _)| stem);
    (!stem.is_empty()).then_some(stem)
}

impl FileNet {
    /// A hatókör fájl-gráfja a projekt hívásgráfjából.
    pub(super) fn build(project: &Project<'_>, scope: &Scope) -> Self {
        let graph = project.graph;
        let mut chosen: Vec<(&str, u32)> = (0..graph.file_count() as u32)
            .map(|at| (project.file_rel(at), at))
            // a tesztfájl nem funkció: a felső szintje (Pest `get('/x')`, JS `describe`) sem köt be
            .filter(|(rel, _)| {
                !rel.is_empty() && scope.contains(rel) && !foreign(rel) && !is_test_path(rel)
            })
            .collect();
        chosen.sort();
        chosen.dedup_by(|b, a| a.0 == b.0);
        let mut local: Vec<Option<usize>> = vec![None; graph.file_count()];
        for (at, (_, file)) in chosen.iter().enumerate() {
            local[*file as usize] = Some(at);
        }
        let mut net = Self {
            paths: chosen.iter().map(|(rel, _)| (*rel).to_owned()).collect(),
            links: BTreeMap::new(),
        };
        let local_of = |node: &Node| -> Option<usize> {
            if node.is_leaf() || node.has(FLAG_TEST) {
                return None;
            }
            local.get(node.file as usize).copied().flatten()
        };
        for id in graph.ids() {
            let info = graph.node(id);
            if route_node(info) {
                continue;
            }
            let Some(from) = local_of(info) else {
                continue;
            };
            // a route-fájl felső szintje (`Route::post(…, [X::class, 'store'])`) a route-tábla, nem funkció
            if info.has(FLAG_SYNTHETIC) && route_file(&net.paths[from]) {
                continue;
            }
            for edge in graph.callees(id) {
                let category = category_name(edge.category);
                if category == "wire_route" {
                    continue;
                }
                let target = graph.node(edge.to);
                if category == "wire_http" && route_node(target) {
                    // a kérés → útvonal → controller-akció: közvetlenül a controllerhez
                    for leg in graph.callees(edge.to) {
                        if let Some(to) = local_of(graph.node(leg.to)) {
                            net.add(from, to, weight_of(edge.certainty.max(leg.certainty)));
                        }
                    }
                    continue;
                }
                if let Some(to) = local_of(target) {
                    net.add(from, to, weight_of(edge.certainty));
                }
            }
        }
        net.add_inertia(project, &local);
        net.add_cochange(project.root());
        net
    }

    /// Inertia render-helyek (a fájlok tényeiből): a hívó fájl → a page-komponens. A route-fájl felső szintű
    /// `Route::inertia` hívása nem számít (az nem funkció, hanem a route-tábla).
    fn add_inertia(&mut self, project: &Project<'_>, local: &[Option<usize>]) {
        let pages: HashMap<&str, usize> = self
            .paths
            .iter()
            .enumerate()
            .filter_map(|(at, rel)| Some((page_key(rel)?, at)))
            .collect();
        if pages.is_empty() {
            return;
        }
        let by_rel: HashMap<&str, usize> = (0..project.graph.file_count() as u32)
            .filter_map(|at| Some((project.file_rel(at), local.get(at as usize).copied()??)))
            .collect();
        let mut found: Vec<(usize, usize)> = Vec::new();
        for (path, facts) in project.facts {
            let Some(sites) = facts.facts.as_ref().map(|facts| &facts.render_sites) else {
                continue;
            };
            let rel = project.rel(path);
            let Some(&from) = by_rel.get(rel.as_str()) else {
                continue;
            };
            for site in sites {
                if matches!(site.caller.as_deref(), None | Some("__top__")) {
                    continue;
                }
                if let Some(&to) = pages.get(site.page.as_str()) {
                    found.push((from, to));
                }
            }
        }
        for (from, to) in found {
            self.add(from, to, UNIT);
        }
    }

    /// A git-története szerint együtt változó fájlok (`cochange`; `CALLGRAPH_NO_COCHANGE=1` kikapcsolja): az `UNIT`
    /// felének és a bizalomnak a szorzata, hogy a mindig együtt módosuló fájlok egy csoportba kerüljenek. Csak a
    /// hatókör fájljai között; hívásként nem számít.
    fn add_cochange(&mut self, root: &Path) {
        let Some(table) = crate::cochange::CoChange::load(root) else {
            return;
        };
        let index: HashMap<&str, usize> = self
            .paths
            .iter()
            .enumerate()
            .map(|(at, path)| (path.as_str(), at))
            .collect();
        let found: Vec<(usize, usize, u64)> = table
            .links()
            .into_iter()
            .filter_map(|(a, b, conf)| {
                let (a, b) = (*index.get(a)?, *index.get(b)?);
                let weight = (f64::from(conf) * (UNIT / 2) as f64).round() as u64;
                (a != b && weight > 0).then_some((a.min(b), a.max(b), weight))
            })
            .collect();
        for (a, b, weight) in found {
            self.links.entry((a, b)).or_default().weight += weight;
        }
    }
    fn add(&mut self, a: usize, b: usize, weight: u64) {
        if a == b {
            return;
        }
        let link = self.links.entry((a.min(b), a.max(b))).or_default();
        link.weight += weight;
        link.calls += 1;
    }

    /// A különböző szomszéd-fájlok száma fájlonként.
    pub(super) fn degrees(&self) -> Vec<usize> {
        let mut degree = vec![0usize; self.paths.len()];
        for &(a, b) in self.links.keys() {
            degree[a] += 1;
            degree[b] += 1;
        }
        degree
    }

    /// A Louvain bemenete: a súly `SCALE`-szerese, a hub-fájlok (16+ szomszéd) éle a fokszám kettes alapú
    /// logaritmusával (−2) osztva — egész aritmetika, platformfüggetlen.
    pub(super) fn adjacency(&self) -> Adjacency {
        let degree = self.degrees();
        let hub = |at: usize| -> u64 {
            let log = degree[at].max(1).ilog2();
            u64::from(log.saturating_sub(2).max(1))
        };
        let mut adj: Adjacency = vec![Vec::new(); self.paths.len()];
        for (&(a, b), link) in &self.links {
            let weight = (link.weight * SCALE / (hub(a) * hub(b))).max(1);
            adj[a].push((b, weight));
            adj[b].push((a, weight));
        }
        for edges in &mut adj {
            edges.sort_unstable();
        }
        adj
    }
}
