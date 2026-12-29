//! `trace <cél> --effects`: milyen mellékhatásokat válthat ki egy metódus. A hívásgráfon (`CallGraph`) előre-irányú
//! szélességi bejárás a kezdő metódus(ok)ból, legfeljebb `depth` hívásnyira; a `Leaf` célokat (és a keretrendszer
//! bekötés-éleit: event → figyelő, job, értesítés) a `rules` tábla fajtákba sorolja (db write / read, event, queue,
//! mail, http, cache, files, exec, log, JS: emit / navigate / storage). A bizonytalanság terjed: a név szerinti
//! találgatás (`Guess`) élen vagy `?::név` célon át elért hatás `?`-es. Teszt-metódusba nem lép be.
//!
//! Ha a hatás nem a kezdő metódusban és nem is annak közvetlen hívottjában van (a hordozó metódus mélysége ≥ 2), a
//! sor első ilyen célja megkapja a belépő hívás helyét is (`← OrderService.php:32`): a hívás, amelyiken át a bejárás
//! a hordozó metódusba ért (a keretrendszer-bekötésen át elért figyelőnél / jobnál nincs: az a hely az event / queue
//! sorban áll). A `trace --to` ebből a modulból veszi a cél közvetlen hatásait ([`direct_line`]) és a
//! hatás-fajta célpontjait ([`holders`], [`parse_kind`]).
//!
//! Amit a bejárás nem lát, azt a kimenet kimondja: a dinamikus hívás (`app($class)->{$method}()`) helye a láblécbe
//! kerül, és ha a bejárt fájlok nyelvére nincs szabály-tábla, a „nincs mellékhatás” helyett ez áll. Ha a gráf a
//! dinamikus hívást találgatott élekkel követi (konfig-térkép, metódusnév-előtag), a mögötte lévő hatások `?`-esek,
//! a lábléc pedig „követve” írja a helyet.
//!
//! N+1: az adatbázis-hatás (`db read` / `db write` — más fajta nem), amelynek hívása ciklus törzsében áll
//! (`Edge::in_loop`), `×loop` jelet kap. Ha a hatás egy ciklusból hívott segédmetódusban (vagy annak hívottjában)
//! van, a jel `×loop?`, mögötte a ciklusbeli hívás helye (`← RegionReport.php:14`); a ciklusból hívott, lekérdezés
//! nélküli segéd nem ad sort. A reláció-metódus ciklusbeli hívása (`$customer->orders()`) és a ciklusváltozó előre
//! be nem töltött relációjának olvasása (`$order->customer->name`: találgatott él, `?`) `db read` — ezeket csak
//! ciklusban veszi fel. Kivétel: a reláció-metódus hívása, amelyet ugyanazon a soron lezáró / összesítő hívás követ
//! (`$m->items()->count()`), mindig `db read` (a ciklus-jel csak ciklusban).
//!
//! Egy cél minden hívási helye látszik: címkénként legfeljebb `MAX_SITES` hely (`Order::save  app/X.php:12 · :30`),
//! a többi `+N (--full)`; a `full` kiírás mindet felsorolja. A projekten kívüli (vendor) osztály be nem sorolt
//! hívása (`app(Client::class)->table(..)`) a láblécbe kerül: mögé a bejárás nem lát be.

mod rules;

use std::collections::{HashMap, HashSet, VecDeque};

use super::graph::{CallGraph, Certainty, Edge, FIRST_WIRE, FLAG_TEST, NodeId, category_name};
use crate::i18n::Lang;
use crate::index::UNKNOWN_RECEIVER;
use crate::model::DYNAMIC_CALL;
pub(crate) use rules::Effect;
use rules::{
    RULED, classify, db_chain_write, display, family_of, is_db_table, label_of, orm_base_write,
    orm_write_name, relation_terminal, short, unfollowed_method, unruled_extension, vendor_class,
};

/// Az alapértelmezett és a legnagyobb hívásmélység.
pub(crate) const DEFAULT_DEPTH: usize = 5;
pub(crate) const MAX_DEPTH: usize = 8;
/// A bejárt metódusok felső határa (a végtelen szétágazás ellen).
const NODE_CAP: usize = 2000;
/// Egy hatás-sorban legfeljebb ennyi cél, a többi `… +N`.
const MAX_TARGETS: usize = 4;
/// Egy célnál legfeljebb ennyi hívási hely, a többi `+N (--full)`.
const MAX_SITES: usize = 4;
/// A láblécben legfeljebb ennyi dinamikus hívási hely, a többi `… +N`.
const MAX_DYNAMIC_SITES: usize = 3;
/// A láblécben legfeljebb ennyi nem követett vendor-hívás, a többi `… +N`.
const MAX_VENDOR_CALLS: usize = 3;
/// A láblécben legfeljebb ennyi név szerinti (nem követett) hívás, a többi `… +N`.
const MAX_NAME_ONLY: usize = 3;
/// A bekötés-kategóriák száma (event, observer, job, notification, route).
const WIRE_KINDS: u8 = 5;
/// A kezdő metódusok felső határa (egy URI sok route-ra is illeszkedhet).
pub(crate) const MAX_STARTS: usize = 6;
/// A belépő hívás helye csak akkor kerül a sorba, ha a hatást hordozó metódus legalább ilyen mélyen van.
const HOP_FROM_DEPTH: usize = 2;
/// A `trace --to` záró sorában (a cél közvetlen hatásai) legfeljebb ennyi cél, a többi `… +N`.
const MAX_DIRECT: usize = 6;

/// Az adatbázis-hatás ciklus-jele.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopMark {
    /// A hívás maga áll ciklus törzsében (`×loop`).
    Direct,
    /// A hívás csak bizonytalan ciklusban áll (soronként futó callback, pl. `->column(fn ($row) => …)`): `×loop?`.
    Maybe,
    /// A hordozó metódust ciklusból hívják: a ciklusbeli hívás helye (`×loop? ← fájl:sor`).
    Via((u32, u32)),
}

/// Honnan jön a találat; a megjelenített címkét ez dönti el, ha egy hívási helyen több is van.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// Keretrendszer-bekötés (event → figyelő, job, értesítés): a címke a hívott metódus.
    Wire,
    /// Hívás (`Mail::to`, `DB::table`, `$m->save()`).
    Call,
    /// Osztály-példányosítás a névtere szerint (`new OrderConfirmation`).
    Class,
}

#[derive(Debug, Clone)]
struct Hit {
    effect: Effect,
    source: Source,
    label: String,
    /// A hívási hely: (fájl sorszáma, sor).
    site: (u32, u32),
    /// Bizonytalan: Guess élen vagy `?::` célon át ért el.
    guess: bool,
    /// A metódus, amelyikben a hívási hely van (a hatás hordozója).
    holder: NodeId,
    /// A hívás helye, amelyiken át a bejárás a hordozóba ért; csak `HOP_FROM_DEPTH` mélységtől.
    hop: Option<(u32, u32)>,
    /// A hívás ciklus törzsében áll (az él jelölése).
    in_loop: bool,
    /// A ciklus-jel (csak adatbázis-hatáson; a bejárás végén dől el).
    looped: Option<LoopMark>,
}

/// Egy reláció-metódus hívása (`$customer->orders()`, lusta `$order->customer`): ciklusban, vagy ha lezáró hívás
/// követi (`->count()`), találat lesz.
#[derive(Debug, Clone, Copy)]
struct RelationCall {
    holder: NodeId,
    to: NodeId,
    site: (u32, u32),
    unsure: bool,
    in_loop: bool,
    /// Ugyanazon a soron lezáró / összesítő hívás áll (`->count()`, `->exists()`): a lekérdezés biztosan lefut.
    terminal: bool,
}

/// A bejárás eredménye (a kiírás előtt).
#[derive(Debug, Default)]
pub(crate) struct Report {
    hits: Vec<Hit>,
    /// A bejárt (kibontott) metódusok száma.
    pub visited: usize,
    pub depth: usize,
    /// Név szerinti (`?::név`) hívások, amelyeknek nincs hatás-besorolása: nem követettek.
    pub name_only: usize,
    /// Ugyanezek a hívások név és hely szerint (`->settle`, hívási hely), a bejárás sorrendjében.
    pub name_only_calls: Vec<(String, (u32, u32))>,
    /// A mélység-határon álló metódusok, amelyeknek vannak további hívásai.
    pub beyond: usize,
    /// A bejárás a csomópont-határon megállt.
    pub capped: bool,
    /// A bejárt metódusok dinamikus hívásainak helyei (fájl sorszáma, sor): a cél futásidőben dől el, nem követett.
    pub dynamic: Vec<(u32, u32)>,
    /// A dinamikus hívási helyek, amelyeket a gráf találgatott élekkel követ (konfig-térkép, metódusnév-előtag).
    pub dynamic_followed: Vec<(u32, u32)>,
    /// A bejárt fájlok kiterjesztései (`.swift`), amelyek nyelvére nincs szabály-tábla; rendezve, egyszer.
    pub unruled: Vec<String>,
    /// A projekten kívüli (vendor) osztály be nem sorolt hívásai: (címke, hívási hely); nem követettek.
    pub vendor: Vec<(String, (u32, u32))>,
}

/// Egy cél egy hívási helye a saját jeleivel (ugyanaz a címke több helyen is állhat).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub site: (u32, u32),
    pub guess: bool,
    /// A belépő hívás helye, ha a hordozó elég mélyen van.
    pub hop: Option<(u32, u32)>,
    /// A ciklus-jel (`×loop`), ha a hatás iterációnként fut.
    pub looped: Option<LoopMark>,
}

impl Place {
    /// A hely jelei: a bizonytalanság (` ?`) és a ciklus (` ×loop`, ` ×loop?`).
    fn marks(&self) -> String {
        let guess = if self.guess { " ?" } else { "" };
        let looped = match self.looped {
            Some(LoopMark::Direct) => " ×loop",
            Some(LoopMark::Maybe | LoopMark::Via(_)) => " ×loop?",
            None => "",
        };
        format!("{guess}{looped}")
    }
}

/// Egy kimeneti cél: a címke, az első hívási hely (a jeleivel) és a címke további hívási helyei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub label: String,
    pub site: (u32, u32),
    pub guess: bool,
    /// A metódus, amelyikben az első hívási hely van.
    pub holder: NodeId,
    /// A belépő hívás helye (`← OrderService.php:32`), ha a hordozó elég mélyen van.
    pub hop: Option<(u32, u32)>,
    /// A ciklus-jel (`×loop`), ha a hatás iterációnként fut.
    pub looped: Option<LoopMark>,
    /// Ugyanennek a címkének a további hívási helyei, a bejárás sorrendjében.
    pub more: Vec<Place>,
}

impl Entry {
    /// A cél minden hívási helye, az elsővel kezdve.
    fn places(&self) -> impl Iterator<Item = Place> + '_ {
        let first = Place {
            site: self.site,
            guess: self.guess,
            hop: self.hop,
            looped: self.looped,
        };
        std::iter::once(first).chain(self.more.iter().copied())
    }

    /// A cél hívási helyeinek sorai a hordozó fájljában (`:17 · :25 ×loop`), a `trace --to` záró sorához; a
    /// `MAX_SITES` fölötti rész `+N`.
    fn lines_text(&self) -> String {
        let mut text = self
            .places()
            .take(MAX_SITES)
            .map(|place| format!(":{}{}", place.site.1, place.marks()))
            .collect::<Vec<_>>()
            .join(" · ");
        let hidden = (self.more.len() + 1).saturating_sub(MAX_SITES);
        if hidden > 0 {
            text.push_str(&format!(" +{hidden}"));
        }
        text
    }
}

impl Report {
    /// Egy hatás céljai: hívási helyenként összevonva (a bekötés a hívást és a példányosítást elnyomja, a hívás a
    /// példányosítást a címkéjébe fűzi), majd címkénként egyszer, a bejárás sorrendjében; a címke további hívási
    /// helyei a cél `more` listájába kerülnek.
    pub(crate) fn entries(&self, effect: Effect) -> Vec<Entry> {
        self.entries_in(effect, None)
    }

    /// Mint az [`Report::entries`], de csak a `holder` metódusban lévő hívási helyekre (ha meg van adva).
    fn entries_in(&self, effect: Effect, holder: Option<NodeId>) -> Vec<Entry> {
        let hits: Vec<&Hit> = self
            .hits
            .iter()
            .filter(|h| h.effect == effect && holder.is_none_or(|id| h.holder == id))
            .collect();
        let mut sites: Vec<(u32, u32)> = Vec::new();
        for hit in &hits {
            if !sites.contains(&hit.site) {
                sites.push(hit.site);
            }
        }
        let mut out: Vec<Entry> = Vec::new();
        // címkénként egy cél; a címke további hívási helye (a saját jeleivel) az első mögé kerül
        let mut push = |entry: Entry| match out.iter_mut().find(|seen| seen.label == entry.label) {
            Some(seen) => seen.more.push(Place {
                site: entry.site,
                guess: entry.guess,
                hop: entry.hop,
                looped: entry.looped,
            }),
            None => out.push(entry),
        };
        for site in sites {
            let here: Vec<&Hit> = hits.iter().copied().filter(|h| h.site == site).collect();
            let wired: Vec<&Hit> = here
                .iter()
                .copied()
                .filter(|h| h.source == Source::Wire)
                .collect();
            if !wired.is_empty() {
                for hit in wired {
                    push(Entry {
                        label: hit.label.clone(),
                        site,
                        guess: hit.guess,
                        holder: hit.holder,
                        hop: hit.hop,
                        looped: hit.looped,
                        more: Vec::new(),
                    });
                }
                continue;
            }
            // hívás-címkék, majd a példányosított osztályok: `Mail::to OrderConfirmation`
            let mut labels: Vec<&str> = Vec::new();
            for source in [Source::Call, Source::Class] {
                for hit in here.iter().filter(|h| h.source == source) {
                    if !labels.contains(&hit.label.as_str()) {
                        labels.push(&hit.label);
                    }
                }
            }
            push(Entry {
                label: labels.join(" "),
                site,
                guess: here.iter().all(|h| h.guess),
                holder: here[0].holder,
                hop: here.iter().find_map(|h| h.hop),
                looped: here.iter().find_map(|h| h.looped),
                more: Vec::new(),
            });
        }
        out
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }
}

/// A sor-bejárás állapota: a csomópont legjobb (legkisebb mélységű, lehetőleg biztos) elérése.
struct Walk<'g> {
    graph: &'g CallGraph,
    report: Report,
    /// (csomópont) → (mélység, bizonytalan) az eddigi legjobb elérésre.
    best: HashMap<NodeId, (usize, bool)>,
    queue: VecDeque<(NodeId, usize, bool)>,
    /// A találatok indexe: (hatás, hely, címke) → a `hits` helye (a bizonytalanság később biztossá szelídülhet).
    seen: HashMap<(Effect, (u32, u32), String), usize>,
    /// A számolt név szerinti hívások (hívási hely, cél): egyszer.
    name_only: HashSet<((u32, u32), NodeId)>,
    /// (csomópont) → a hívás helye, amelyiken át a legjobb elérése történt; a bekötésen (event → figyelő, job) át
    /// elért csomópontnak nincs (a bekötés helye a saját hatás-sorában áll).
    via: HashMap<NodeId, (u32, u32)>,
    /// Az éppen kibontott metódus és a belépő hívásának helye (a találatokba kerül).
    holder: NodeId,
    hop: Option<(u32, u32)>,
    /// A bejárt reláció-metódus hívások (a bejárás végén, a ciklus-környezet ismeretében lesznek találatok).
    relations: Vec<RelationCall>,
    /// A projekt osztályainak (konténereinek) rövid nevei; az első vendor-jelöltnél készül el.
    containers: Option<HashSet<&'g str>>,
    /// A modell felülírt ORM-író metódusai (`Customer::save`), amelyek hívása már a hívási helyen db write lett: a
    /// törzsük `parent::save(..)` hívása nem számít még egyszer.
    overrides: HashSet<NodeId>,
}

/// A kezdő metódusokból `depth` hívásnyira elérhető mellékhatások. A `depth` 1 és `MAX_DEPTH` közé szorul.
pub(crate) fn analyze(graph: &CallGraph, starts: &[NodeId], depth: usize) -> Report {
    let depth = depth.clamp(1, MAX_DEPTH);
    let mut walk = Walk {
        graph,
        report: Report {
            depth,
            ..Report::default()
        },
        best: HashMap::new(),
        queue: VecDeque::new(),
        seen: HashMap::new(),
        name_only: HashSet::new(),
        via: HashMap::new(),
        holder: NodeId(0),
        hop: None,
        relations: Vec::new(),
        containers: None,
        overrides: HashSet::new(),
    };
    for &start in starts {
        walk.best.insert(start, (0, false));
        walk.queue.push_back((start, 0, false));
    }
    let mut expanded: HashSet<NodeId> = HashSet::new();
    let mut beyond: HashSet<NodeId> = HashSet::new();
    while let Some((node, at, guess)) = walk.queue.pop_front() {
        // egy később, biztosabban elért csomópont újra bejárható; a régebbi, gyengébb bejegyzés már elavult
        if guess && walk.best.get(&node).is_some_and(|&(_, unsure)| !unsure) {
            continue;
        }
        if at >= depth {
            let more = graph
                .callees(node)
                .iter()
                .any(|edge| !graph.node(edge.to).is_leaf())
                || has_effect_leaf(graph, node);
            if more && beyond.insert(node) {
                walk.report.beyond += 1;
            }
            continue;
        }
        if expanded.insert(node) && expanded.len() > NODE_CAP {
            walk.report.capped = true;
            break;
        }
        walk.expand(node, at, guess);
    }
    walk.mark_loops(&expanded);
    walk.report.visited = expanded.len();
    walk.report.name_only = walk.name_only.len();
    let unruled: std::collections::BTreeSet<String> = expanded
        .iter()
        .filter_map(|&node| unruled_extension(graph.node_file(node)))
        .collect();
    walk.report.unruled = unruled.into_iter().collect();
    walk.report
}

/// Keretrendszer-bekötés-e az él (event → figyelő, observer, job, értesítés, route): nem közvetlen hívás.
fn is_wire(edge: &Edge) -> bool {
    edge.category
        .checked_sub(FIRST_WIRE)
        .is_some_and(|wire| wire < WIRE_KINDS)
}

/// A modell felülírt ORM-író metódusát hívja-e az él (`$customer->save()` → a projekt `Customer::save`-je): a cél
/// neve ORM-író (`save`, `delete`, `update` …), és vagy a hívás modell-kategóriájú, vagy a felülírás törzse az
/// ORM-ős azonos nevű metódusát hívja (`parent::save(..)`).
fn is_orm_override(graph: &CallGraph, edge: &Edge) -> bool {
    let target = graph.node(edge.to);
    if target.is_leaf() || target.container.is_none() || !orm_write_name(&target.name) {
        return false;
    }
    if family_of(graph.node_file(edge.to)) != rules::Family::Php {
        return false;
    }
    category_name(edge.category) == "model_use"
        || graph.callees(edge.to).iter().any(|inner| {
            let leaf = graph.node(inner.to);
            leaf.is_leaf() && orm_base_write(&leaf.name, &target.name)
        })
}

/// Eloquent reláció-metódus-e a definíció: a törzse reláció-építőt hív (`$this->hasMany(..)`: `orm_relation`).
fn is_relation(graph: &CallGraph, node: NodeId) -> bool {
    graph
        .callees(node)
        .iter()
        .any(|edge| graph.node(edge.to).is_leaf() && category_name(edge.category) == "orm_relation")
}

/// A hívás adatbázis-hatás-e a szabály-tábla szerint, a gráf nélkül (a `flow` formátum ciklus-soraihoz): `path` a
/// hívó fájl; `Some(bizonytalan)`, ha igen.
pub(crate) fn db_effect_of(call: &crate::model::Call, path: &str) -> Option<bool> {
    let family = family_of(path);
    let target = call
        .resolved
        .as_deref()
        .unwrap_or(&call.target)
        .trim_start_matches('\\');
    // PHP: ismeretlen fogadón hívott metódus — a gráf `?::név` levele
    let name_only = family == rules::Family::Php
        && call.resolved.is_none()
        && call.on.as_deref().is_some_and(|on| on != "this")
        && matches!(call.kind.as_str(), "method_call" | "nullsafe_method_call");
    let text = if name_only {
        format!("{UNKNOWN_RECEIVER}{target}")
    } else {
        target.to_owned()
    };
    let verdict = classify(&text, &call.category, family)?;
    matches!(verdict.effect, Effect::DbRead | Effect::DbWrite).then_some(verdict.guess)
}

/// A hívás címkéje a `flow` ciklus-sorában: a szabály-tábla megjelenített neve (`Order::where`).
pub(crate) fn call_label(call: &crate::model::Call, path: &str) -> String {
    let target = call
        .resolved
        .as_deref()
        .unwrap_or(&call.target)
        .trim_start_matches('\\');
    label_of(target, family_of(path))
}

/// Van-e a csomópontnak hatás-célú (nem követett) levél-hívása.
fn has_effect_leaf(graph: &CallGraph, node: NodeId) -> bool {
    graph.callees(node).iter().any(|edge| {
        let target = graph.node(edge.to);
        target.is_leaf()
            && classify(
                &target.name,
                category_name(edge.category),
                family_of(graph.file(edge.call_site.0)),
            )
            .is_some()
    })
}

impl<'g> Walk<'g> {
    fn expand(&mut self, node: NodeId, at: usize, guess: bool) {
        let graph = self.graph;
        let edges = graph.callees(node);
        self.holder = node;
        self.hop = if at >= HOP_FROM_DEPTH {
            self.via.get(&node).copied()
        } else {
            None
        };
        // a reláció-metódus hívások helyei: az ugyanott álló lezáró hívás (`->count()`) a reláció találatába olvad
        let relation_sites: Vec<(u32, u32)> = edges
            .iter()
            .filter(|edge| {
                !graph.node(edge.to).is_leaf() && !is_wire(edge) && is_relation(graph, edge.to)
            })
            .map(|edge| edge.call_site)
            .collect();
        let terminal_at = |site: (u32, u32)| {
            edges.iter().any(|other| {
                let leaf = graph.node(other.to);
                other.call_site == site && leaf.is_leaf() && relation_terminal(&leaf.name)
            })
        };
        for edge in edges {
            let target = graph.node(edge.to);
            let unsure = guess || edge.certainty == Certainty::Guess;
            // a keretrendszer-bekötés: event → figyelő (a figyelő a következő ugrás), job, értesítés
            if let Some(wire) = edge
                .category
                .checked_sub(FIRST_WIRE)
                .filter(|&w| w < WIRE_KINDS)
            {
                match wire {
                    0 => {
                        let label = format!(
                            "{} → {}",
                            event_label(graph, node, edge),
                            def_label(graph, edge.to)
                        );
                        self.hit(
                            Effect::Event,
                            Source::Wire,
                            label,
                            edge.call_site,
                            unsure,
                            false,
                        );
                    }
                    2 => self.hit(
                        Effect::Queue,
                        Source::Wire,
                        def_label(graph, edge.to),
                        edge.call_site,
                        unsure,
                        false,
                    ),
                    3 => self.hit(
                        Effect::Mail,
                        Source::Wire,
                        def_label(graph, edge.to),
                        edge.call_site,
                        unsure,
                        false,
                    ),
                    // az útvonal-bekötés nem hívás (a route-fájlból az akcióra mutat)
                    4 => continue,
                    _ => {}
                }
                // a bekötés helye már ott van az event / queue / mail sorban: belépő helyként nem ismételjük
                self.step(edge.to, at, unsure, None);
                continue;
            }
            if target.is_leaf() {
                // a felülírás `parent::save(..)` hívása: a hívási helyen már db write (lásd lejjebb)
                if self.overrides.contains(&node)
                    && orm_base_write(&target.name, &graph.node(node).name)
                {
                    continue;
                }
                // dinamikus hívás: a cél futásidőben dől el; a helye a láblécbe kerül (soronként egyszer)
                if category_name(edge.category) == DYNAMIC_CALL {
                    if !self.report.dynamic.contains(&edge.call_site) {
                        self.report.dynamic.push(edge.call_site);
                    }
                    continue;
                }
                // `DB::table(..)->insert(..)` ugyanazon a soron: egy (biztos) db write, nem olvasás + találgatott írás
                let chain_write = |site: (u32, u32)| {
                    edges
                        .iter()
                        .filter(|other| other.call_site == site)
                        .find_map(|other| db_chain_write(&graph.node(other.to).name))
                };
                if is_db_table(&target.name) {
                    if let Some(verb) = chain_write(edge.call_site) {
                        let label = format!("{}→{verb}", display(&target.name));
                        self.hit(
                            Effect::DbWrite,
                            Source::Call,
                            label,
                            edge.call_site,
                            unsure,
                            edge.in_loop,
                        );
                        continue;
                    }
                } else if db_chain_write(&target.name).is_some()
                    && edges.iter().any(|other| {
                        other.call_site == edge.call_site && is_db_table(&graph.node(other.to).name)
                    })
                {
                    // a láncot a `DB::table` ága már felvette
                    continue;
                }
                let family = family_of(graph.file(edge.call_site.0));
                let category = category_name(edge.category);
                match classify(&target.name, category, family) {
                    Some(verdict) => {
                        let source = if verdict.class_only {
                            Source::Class
                        } else {
                            Source::Call
                        };
                        let mut label = label_of(&target.name, family);
                        let mut unsure = unsure || verdict.guess;
                        // kliens-oldali kérés egy saját route-ra: `GET /api/contacts → ContactsApiController@index`
                        if verdict.effect == Effect::Http
                            && family == rules::Family::Js
                            && let Some((text, sure)) =
                                http_route_label(graph, edges, edge.call_site)
                        {
                            label = text;
                            unsure |= !sure;
                        }
                        // `$account->users()->create()`: a reláció-osztály helyett a beírt modell
                        if verdict.effect == Effect::DbWrite
                            && let Some(model) = graph.write_model(node, edge)
                            && let Some((_, method)) = target.name.rsplit_once("::")
                        {
                            label = format!("{}::{method}", rules::short(model));
                        }
                        self.hit(
                            verdict.effect,
                            source,
                            label,
                            edge.call_site,
                            unsure,
                            edge.in_loop,
                        );
                    }
                    None => self.unclassified(edge, category, family, &relation_sites),
                }
                continue;
            }
            // a dinamikus hívás találgatott célja (konfig-térkép, metódusnév-előtag): követve, a helye a láblécben
            if category_name(edge.category) == DYNAMIC_CALL
                && !self.report.dynamic_followed.contains(&edge.call_site)
            {
                self.report.dynamic_followed.push(edge.call_site);
            }
            // a modell felülírt ORM-író metódusának hívása (`$customer->save()` → `Customer::save`): a felülírás
            // maga az ORM-metódus, ezért a hívás db write akkor is, ha a törzsében nincs felismerhető hívás
            if is_orm_override(graph, edge) {
                self.overrides.insert(edge.to);
                self.hit(
                    Effect::DbWrite,
                    Source::Call,
                    def_label(graph, edge.to),
                    edge.call_site,
                    unsure,
                    edge.in_loop,
                );
            }
            // reláció-metódus hívása: lekérdezés; ciklusban, vagy ha lezáró hívás követi, számít (a bejárás végén
            // dől el)
            if is_relation(graph, edge.to) {
                self.relations.push(RelationCall {
                    holder: node,
                    to: edge.to,
                    site: edge.call_site,
                    unsure,
                    in_loop: edge.in_loop,
                    terminal: terminal_at(edge.call_site),
                });
            }
            self.step(edge.to, at, unsure, Some(edge.call_site));
        }
    }

    /// Be nem sorolt levél-hívás: vendor-osztály hívása (a láblécbe, a helyével), a vendor-hívás sorára láncolt név
    /// szerinti hívás (`app(Client::class)->table(..)->query()`: a lánc a vendor-osztályé), különben név szerinti
    /// (nem követett) hívás. A reláció-hívás sorának lezárója (`->count()`) a reláció találatába olvad.
    fn unclassified(
        &mut self,
        edge: &Edge,
        category: &str,
        family: rules::Family,
        relation_sites: &[(u32, u32)],
    ) {
        let graph = self.graph;
        let name: &'g str = &graph.node(edge.to).name;
        let site = edge.call_site;
        if let Some(bare) = name.strip_prefix(UNKNOWN_RECEIVER) {
            if relation_sites.contains(&site) && relation_terminal(name) {
                return;
            }
            // ugyanazon a soron vendor-osztály hívása áll: a lánc tagja, a vendor-osztály nevével
            let mut chained: Option<&'g str> = None;
            for other in graph.callees(self.holder) {
                let leaf = graph.node(other.to);
                if other.call_site == site && leaf.is_leaf() {
                    chained = self.vendor_short(&leaf.name, family);
                    if chained.is_some() {
                        break;
                    }
                }
            }
            match chained {
                Some(class) => self.vendor_call(format!("{class}::{bare}"), site),
                None => self.name_only_call(site, edge.to, family),
            }
            return;
        }
        if self.vendor_short(name, family).is_some() {
            self.vendor_call(label_of(name, family), site);
        } else if unfollowed_method(name, category, family) {
            self.name_only_call(site, edge.to, family);
        }
    }

    /// Egy név szerinti (nem követett) hívás: hívási hely és cél szerint egyszer, a láblécbe a nevével
    /// (`->settle`; nem PHP-ben a cél szövege, `builder.finish`).
    fn name_only_call(&mut self, site: (u32, u32), to: NodeId, family: rules::Family) {
        if !self.name_only.insert((site, to)) {
            return;
        }
        let graph = self.graph;
        let name: &str = &graph.node(to).name;
        let label = match name.strip_prefix(UNKNOWN_RECEIVER) {
            Some(bare) if family == rules::Family::Php => format!("->{bare}"),
            Some(bare) => format!(".{bare}"),
            None => name.to_owned(),
        };
        self.report.name_only_calls.push((label, site));
    }

    /// A levél osztályának rövid neve, ha projekten kívüli (vendor) osztály metódusa: névteres, nem a keretrendszer
    /// magja, és a projektben nincs ilyen nevű osztály.
    fn vendor_short(&mut self, text: &'g str, family: rules::Family) -> Option<&'g str> {
        let class = short(vendor_class(text, family)?);
        let graph = self.graph;
        let containers = self.containers.get_or_insert_with(|| {
            graph
                .ids()
                .filter_map(|id| {
                    let node = graph.node(id);
                    if node.is_leaf() {
                        None
                    } else {
                        node.container.as_deref()
                    }
                })
                .collect()
        });
        (!containers.contains(class)).then_some(class)
    }

    /// Egy nem követett vendor-hívás (címke és hely szerint egyszer).
    fn vendor_call(&mut self, label: String, site: (u32, u32)) {
        let seen = self
            .report
            .vendor
            .iter()
            .any(|(known, at)| *at == site && *known == label);
        if !seen {
            self.report.vendor.push((label, site));
        }
    }

    /// A ciklus-jelek a bejárás végén: a ciklus törzséből hívott metódusok (és azok hívottjai, bekötésen át nem)
    /// iterációnként futnak; a bennük lévő adatbázis-hatás a ciklusbeli hívás helyével jelölt, a ciklusban álló
    /// hívás maga közvetlenül. A reláció-metódus hívásaiból itt lesz `db read`: ciklus-környezetben, vagy ha
    /// lezáró hívás követi (`->count()`) — a ciklus-jel akkor is csak ciklusban.
    fn mark_loops(&mut self, expanded: &HashSet<NodeId>) {
        let graph = self.graph;
        let carries = |edge: &Edge| {
            !graph.node(edge.to).is_leaf() && !is_wire(edge) && expanded.contains(&edge.to)
        };
        // (csomópont) → a ciklusbeli hívás helye, amelyiken át iterációnként fut; a sorrend rögzített
        let mut looped: HashMap<NodeId, (u32, u32)> = HashMap::new();
        let mut queue: VecDeque<NodeId> = VecDeque::new();
        let mut order: Vec<NodeId> = expanded.iter().copied().collect();
        order.sort_unstable();
        for &node in &order {
            for edge in graph.callees(node) {
                if edge.in_loop
                    && carries(edge)
                    && let std::collections::hash_map::Entry::Vacant(slot) = looped.entry(edge.to)
                {
                    slot.insert(edge.call_site);
                    queue.push_back(edge.to);
                }
            }
        }
        while let Some(node) = queue.pop_front() {
            let Some(&site) = looped.get(&node) else {
                continue;
            };
            for edge in graph.callees(node) {
                if carries(edge)
                    && let std::collections::hash_map::Entry::Vacant(slot) = looped.entry(edge.to)
                {
                    slot.insert(site);
                    queue.push_back(edge.to);
                }
            }
        }
        for call in std::mem::take(&mut self.relations) {
            if !(call.terminal || call.in_loop || looped.contains_key(&call.holder)) {
                continue;
            }
            self.holder = call.holder;
            self.hop = None;
            self.hit(
                Effect::DbRead,
                Source::Call,
                def_label(graph, call.to),
                call.site,
                call.unsure,
                call.in_loop,
            );
        }
        for hit in &mut self.report.hits {
            if !matches!(hit.effect, Effect::DbRead | Effect::DbWrite) {
                continue;
            }
            hit.looped = if hit.in_loop {
                // csak bizonytalan ciklus-élek (callback-sor) ezen a helyen → `×loop?`
                let mut edges = graph
                    .callees(hit.holder)
                    .iter()
                    .filter(|edge| edge.call_site == hit.site && edge.in_loop)
                    .peekable();
                let guess = edges.peek().is_some() && edges.all(|edge| edge.loop_guess);
                Some(if guess {
                    LoopMark::Maybe
                } else {
                    LoopMark::Direct
                })
            } else {
                looped.get(&hit.holder).map(|&site| LoopMark::Via(site))
            };
        }
    }

    /// A következő metódus beütemezése (teszt-metódusba nem lépünk; a már látott csak biztosabb eléréssel).
    fn step(&mut self, to: NodeId, at: usize, unsure: bool, site: Option<(u32, u32)>) {
        if self.graph.node(to).has(FLAG_TEST) {
            return;
        }
        match self.best.get(&to) {
            Some(&(_, old_unsure)) if !(old_unsure && !unsure) => return,
            _ => {}
        }
        self.best.insert(to, (at + 1, unsure));
        match site {
            Some(site) => self.via.insert(to, site),
            None => self.via.remove(&to),
        };
        self.queue.push_back((to, at + 1, unsure));
    }

    /// Egy találat a hívási helyen; `in_loop`: a hívás ciklus törzsében áll.
    fn hit(
        &mut self,
        effect: Effect,
        source: Source,
        label: String,
        site: (u32, u32),
        guess: bool,
        in_loop: bool,
    ) {
        let key = (effect, site, label.clone());
        if let Some(&at) = self.seen.get(&key) {
            // ugyanaz a hatás biztosabb úton is megvan: biztos
            let old = &mut self.report.hits[at];
            old.guess = old.guess && guess;
            old.in_loop |= in_loop;
            return;
        }
        self.seen.insert(key, self.report.hits.len());
        self.report.hits.push(Hit {
            effect,
            source,
            label,
            site,
            guess,
            holder: self.holder,
            hop: self.hop,
            in_loop,
            looped: None,
        });
    }
}

/// Az event neve az event → figyelő bekötés-élen: string-nevű eseménynél a kiváltott név aposztrófok közt
/// (`'order.archived'`), különben az eseményt hordozó osztály rövid neve ([`event_name_at`]). A `trace --to` is ezt
/// használja a bekötés-ugrás kiírásához.
pub(crate) fn event_label(graph: &CallGraph, from: NodeId, edge: &super::graph::Edge) -> String {
    match graph.wire_note(from, edge).and_then(|n| n.event.as_deref()) {
        Some(name) => format!("'{name}'"),
        None => event_name_at(graph, graph.callees(from), edge.call_site),
    }
}

/// Az eseményt hordozó osztály rövid neve a hívási helyen (a `new E` / `E::dispatch` levele), ha van; különben
/// `event`.
fn event_name_at(graph: &CallGraph, edges: &[super::graph::Edge], site: (u32, u32)) -> String {
    for edge in edges.iter().filter(|e| e.call_site == site) {
        let target = graph.node(edge.to);
        if !target.is_leaf() {
            continue;
        }
        let text = target.name.as_ref();
        let class = text.rsplit_once("::").map_or(text, |(class, _)| class);
        let mut segments: Vec<&str> = class.split('\\').collect();
        let name = segments.pop().unwrap_or("");
        if segments.contains(&"Events") && !name.is_empty() {
            return name.to_owned();
        }
    }
    "event".to_owned()
}

/// A HTTP-bekötés (kliens-kérés → route → controller-akció) kategória-indexe.
const WIRE_HTTP: u8 = FIRST_WIRE + 5;

/// HTTP-bekötés-e az él (kliens-kérés → route).
pub(crate) fn is_http_wire(edge: &Edge) -> bool {
    edge.category == WIRE_HTTP
}

/// A hívási helyen álló kliens-oldali kérés (`fetch('/api/contacts')`) saját route-ra illő címkéje:
/// `GET /api/contacts → ContactsApiController@index`; a második érték: biztos-e az egyezés. Route nélkül `None`.
pub(crate) fn http_route_label(
    graph: &CallGraph,
    edges: &[Edge],
    site: (u32, u32),
) -> Option<(String, bool)> {
    let wire = edges
        .iter()
        .find(|edge| edge.call_site == site && edge.category == WIRE_HTTP)?;
    let route = graph.node(wire.to);
    let action = graph
        .callees(wire.to)
        .iter()
        .find(|edge| edge.category == WIRE_HTTP && !graph.node(edge.to).is_leaf())
        .map(|edge| graph.node(edge.to));
    let label = match action {
        Some(action) => match &action.container {
            Some(class) => format!("{} → {class}@{}", route.name, action.name),
            None => format!("{} → {}", route.name, action.name),
        },
        None => route.name.to_string(),
    };
    Some((label, wire.certainty != Certainty::Guess))
}

/// A definíció `Osztály::metódus` címkéje (konténer nélkül csak a név).
pub(crate) fn def_label(graph: &CallGraph, node: NodeId) -> String {
    let info = graph.node(node);
    match &info.container {
        Some(container) => format!("{container}::{}", info.name),
        None => info.name.to_string(),
    }
}

/// A kezdő metódus kiírt neve.
pub(crate) fn start_label(graph: &CallGraph, starts: &[NodeId]) -> String {
    let mut text = starts
        .iter()
        .take(2)
        .map(|&node| def_label(graph, node))
        .collect::<Vec<_>>()
        .join(", ");
    if starts.len() > 2 {
        text.push_str(&format!(", +{}", starts.len() - 2));
    }
    text
}

/// A hely kiírása: `út:sor`; ha az előző cél fájlja ugyanaz, csak `:sor`.
fn site_text(
    graph: &CallGraph,
    rel: &dyn Fn(&str) -> String,
    site: (u32, u32),
    previous: &mut Option<u32>,
) -> String {
    let same = *previous == Some(site.0);
    *previous = Some(site.0);
    if same {
        format!(":{}", site.1)
    } else {
        format!("{}:{}", rel(graph.file(site.0)), site.1)
    }
}

/// A belépő hívás helye röviden: a fájl neve (mappa nélkül) és a sor (`OrderService.php:32`).
fn hop_text(graph: &CallGraph, rel: &dyn Fn(&str) -> String, site: (u32, u32)) -> String {
    let path = rel(graph.file(site.0));
    // Windowson a gráf útjai `\`-esek
    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
    format!("{name}:{}", site.1)
}

/// A hatás-fajta a `trace --to <fajta>` céljából (`http`, `mail`, `"db write"`, `db-write`, `db_read`); a kis- és
/// nagybetű nem számít. Ami nem fajta-név, az `None` (akkor a cél metódus).
pub(crate) fn parse_kind(text: &str) -> Option<Effect> {
    let wanted = text.trim().to_ascii_lowercase().replace(['-', '_'], " ");
    let wanted = wanted.split_whitespace().collect::<Vec<_>>().join(" ");
    Effect::ALL
        .into_iter()
        .find(|effect| effect.label() == wanted)
}

/// A fajta hatásait hordozó metódusok a kezdőkből `depth` hívásnyira, a bejárás sorrendjében (a közelebbi előbb);
/// metódusonként a fajta céljai (címke, hívási hely). A `trace --to <fajta>` célpontjai.
pub(crate) fn holders(
    graph: &CallGraph,
    starts: &[NodeId],
    depth: usize,
    effect: Effect,
) -> Vec<(NodeId, Vec<Entry>)> {
    let report = analyze(graph, starts, depth);
    // a hordozók a találatok sorrendjében, egyszer; a célok metódusonként (a címke-összevonás is metóduson belüli)
    let mut ids: Vec<NodeId> = Vec::new();
    for hit in report.hits.iter().filter(|h| h.effect == effect) {
        if !ids.contains(&hit.holder) {
            ids.push(hit.holder);
        }
    }
    ids.into_iter()
        .map(|holder| (holder, report.entries_in(effect, Some(holder))))
        .collect()
}

/// Egy fajta céljai egy metóduson belül, a `trace --to <fajta>` záró sorához: `http Http::post :17 · Http::get :21`.
pub(crate) fn kind_text(effect: Effect, entries: &[Entry]) -> String {
    let shown: Vec<String> = entries
        .iter()
        .map(|entry| format!("{} {}", entry.label, entry.lines_text()))
        .collect();
    format!("{} {}", effect.label(), shown.join(" · "))
}

/// A metódus közvetlen (saját törzsében kiváltott) hatásai egy sorban, a `trace --to` záró sorához:
/// `mail Mail::to OrderConfirmationMail :13 · log Log::info :15`; a sorszám a metódus fájljában értendő. Ha nincs
/// közvetlen hatása, `None`.
pub(crate) fn direct_line(graph: &CallGraph, node: NodeId) -> Option<String> {
    direct_summary(graph, node).0
}

/// A [`direct_line`], és mellette az, hogy a metódus hív-e tovább olyan projekt-metódust, amelynek saját hívásai
/// vannak (a közvetlen hatások listája ilyenkor nem a teljes kép). A sima `trace` figyelő-soraihoz.
pub(crate) fn direct_summary(graph: &CallGraph, node: NodeId) -> (Option<String>, bool) {
    let report = analyze(graph, &[node], 1);
    let deeper = report.beyond > 0;
    let mut parts: Vec<String> = Vec::new();
    let mut total = 0;
    for effect in Effect::ALL {
        let entries = report.entries(effect);
        total += entries.len();
        let room = MAX_DIRECT.saturating_sub(parts.len());
        for (i, entry) in entries.iter().take(room).enumerate() {
            // a fajta neve csak a fajta első céljánál
            let kind = if i == 0 {
                format!("{} ", effect.label())
            } else {
                String::new()
            };
            parts.push(format!("{kind}{} {}", entry.label, entry.lines_text()));
        }
    }
    if parts.is_empty() {
        return (None, deeper);
    }
    let mut line = parts.join(" · ");
    if total > parts.len() {
        line.push_str(&format!(" … +{}", total - parts.len()));
    }
    (Some(line), deeper)
}

/// Egy metódusból keretrendszer-bekötésen át elért figyelő vagy job (a sima `trace` `→` soraihoz).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wired {
    /// Az event neve (`OrderPlaced`, `'order.archived'`); jobnál `None`.
    pub event: Option<String>,
    /// A figyelő / a job metódusa (`SendOrderConfirmation::handle`).
    pub to: NodeId,
    /// A figyelő kifejezett regisztrációjának helye (`$listen`, `Event::listen`), ha van.
    pub registered: Option<(u32, u32)>,
    /// Bizonytalan (találgatott) bekötés.
    pub guess: bool,
}

/// A metódus saját törzséből kiváltott eventek figyelői és az indított jobok, a hívások sorrendjében, (event, cél)
/// szerint egyszer. Ugyanazok a bekötés-élek, amelyeket a hatás-bejárás (`--effects`) követ.
pub(crate) fn wired_from(graph: &CallGraph, node: NodeId) -> Vec<Wired> {
    let mut out: Vec<Wired> = Vec::new();
    for edge in graph.callees(node) {
        let event = match edge.category.checked_sub(FIRST_WIRE) {
            Some(0) => Some(event_label(graph, node, edge)),
            Some(2) => None,
            _ => continue,
        };
        if out
            .iter()
            .any(|seen| seen.to == edge.to && seen.event == event)
        {
            continue;
        }
        out.push(Wired {
            event,
            to: edge.to,
            registered: graph.wire_note(node, edge).and_then(|note| note.registered),
            guess: edge.certainty == Certainty::Guess,
        });
    }
    out
}

/// A dinamikus hívások lábléc-sorai a helyekkel: a nem követettek (`? 1 dynamic call not followed
/// (app/Workflow/Dispatcher.php:13)`), és külön azok, amelyeket a gráf találgatott élekkel követ (konfig-térkép,
/// metódusnév-előtag: `? 1 dynamic call followed by config / name (…)`). Ha nincs ilyen hívás, üres.
fn dynamic_lines(
    graph: &CallGraph,
    report: &Report,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> Vec<String> {
    let listed = |sites: &[(u32, u32)]| {
        let mut previous: Option<u32> = None;
        let mut text = sites
            .iter()
            .take(MAX_DYNAMIC_SITES)
            .map(|&site| site_text(graph, rel, site, &mut previous))
            .collect::<Vec<_>>()
            .join(", ");
        if sites.len() > MAX_DYNAMIC_SITES {
            text.push_str(&format!(" … +{}", sites.len() - MAX_DYNAMIC_SITES));
        }
        text
    };
    let (followed, open): (Vec<_>, Vec<_>) = report
        .dynamic
        .iter()
        .copied()
        .partition(|site| report.dynamic_followed.contains(site));
    let mut lines = Vec::new();
    if !open.is_empty() {
        let n = open.len();
        let sites = listed(&open);
        lines.push(if n == 1 {
            crate::tfl!(
                lang,
                "? {n} dynamic call not followed ({sites})",
                "? {n} dinamikus hívás nincs követve ({sites})"
            )
        } else {
            crate::tfl!(
                lang,
                "? {n} dynamic calls not followed ({sites})",
                "? {n} dinamikus hívás nincs követve ({sites})"
            )
        });
    }
    if !followed.is_empty() {
        let n = followed.len();
        let sites = listed(&followed);
        lines.push(if n == 1 {
            crate::tfl!(
                lang,
                "? {n} dynamic call followed by config / name ({sites})",
                "? {n} dinamikus hívás konfig / név alapján követve ({sites})"
            )
        } else {
            crate::tfl!(
                lang,
                "? {n} dynamic calls followed by config / name ({sites})",
                "? {n} dinamikus hívás konfig / név alapján követve ({sites})"
            )
        });
    }
    lines
}

/// A nem követett vendor-hívások lábléc-sora a címkékkel és a helyekkel (`? 2 vendor calls not followed
/// (Client::table app/Services/Sync.php:14, Client::query :14)`); ha nincs ilyen hívás, `None`.
fn vendor_line(
    graph: &CallGraph,
    report: &Report,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> Option<String> {
    let n = report.vendor.len();
    if n == 0 {
        return None;
    }
    let mut previous: Option<u32> = None;
    let mut calls = report
        .vendor
        .iter()
        .take(MAX_VENDOR_CALLS)
        .map(|(label, site)| format!("{label} {}", site_text(graph, rel, *site, &mut previous)))
        .collect::<Vec<_>>()
        .join(", ");
    if n > MAX_VENDOR_CALLS {
        calls.push_str(&format!(" … +{}", n - MAX_VENDOR_CALLS));
    }
    Some(if n == 1 {
        crate::tfl!(
            lang,
            "? {n} vendor call not followed ({calls})",
            "? {n} vendor-hívás nincs követve ({calls})"
        )
    } else {
        crate::tfl!(
            lang,
            "? {n} vendor calls not followed ({calls})",
            "? {n} vendor-hívás nincs követve ({calls})"
        )
    })
}

/// A név szerinti (ismeretlen fogadójú, nem követett) hívások lábléc-sora a nevekkel és a helyekkel (`? 2 name-only
/// calls not followed (->settle app/Services/OrderService.php:44, ->foo :12)`); ha nincs ilyen hívás, `None`.
fn name_only_line(
    graph: &CallGraph,
    report: &Report,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> Option<String> {
    let n = report.name_only;
    if n == 0 {
        return None;
    }
    let mut previous: Option<u32> = None;
    let mut calls = report
        .name_only_calls
        .iter()
        .take(MAX_NAME_ONLY)
        .map(|(label, site)| format!("{label} {}", site_text(graph, rel, *site, &mut previous)))
        .collect::<Vec<_>>()
        .join(", ");
    if report.name_only_calls.len() > MAX_NAME_ONLY {
        calls.push_str(&format!(
            " … +{}",
            report.name_only_calls.len() - MAX_NAME_ONLY
        ));
    }
    // kézzel épített jelentésnél (csak darabszám) a zárójel elmarad
    let calls = if calls.is_empty() {
        String::new()
    } else {
        format!(" ({calls})")
    };
    Some(if n == 1 {
        crate::tfl!(
            lang,
            "? {n} name-only call not followed{calls}",
            "? {n} név szerinti hívás nincs követve{calls}"
        )
    } else {
        crate::tfl!(
            lang,
            "? {n} name-only calls not followed{calls}",
            "? {n} név szerinti hívás nincs követve{calls}"
        )
    })
}

/// A `trace --to <fajta>` „nincs elérhető hatás” sorának toldaléka: a kezdőkből `depth` hívásnyira hány
/// vendor-hívás mögé nem látott be a bejárás, az első címkéjével és helyével (`2 vendor calls not followed
/// (Client::table app/Services/Sync.php:14 …)`). Ha nincs ilyen, `None`.
pub(crate) fn unfollowed_note(
    graph: &CallGraph,
    starts: &[NodeId],
    depth: usize,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> Option<String> {
    let report = analyze(graph, starts, depth);
    let (label, site) = report.vendor.first()?;
    let n = report.vendor.len();
    let place = site_text(graph, rel, *site, &mut None);
    let more = if n > 1 { " …" } else { "" };
    Some(if n == 1 {
        crate::tfl!(
            lang,
            "{n} vendor call not followed ({label} {place}{more})",
            "{n} vendor-hívás nincs követve ({label} {place}{more})"
        )
    } else {
        crate::tfl!(
            lang,
            "{n} vendor calls not followed ({label} {place}{more})",
            "{n} vendor-hívás nincs követve ({label} {place}{more})"
        )
    })
}

/// A jelentés szövege a szokásos (tömör) alakban: lásd [`render_full`].
pub(crate) fn render(
    graph: &CallGraph,
    report: &Report,
    start: &str,
    rel: &dyn Fn(&str) -> String,
    lang: Lang,
) -> String {
    render_full(graph, report, start, rel, false, lang)
}

/// A jelentés szövege: fejléc, soronként egy hatás-fajta, lábléc (csak ha valami nem lett követve). A `rel` a
/// fájl útját a projekthez viszonyítja. Egy cél minden hívási helye áll a címkéje után (`Order::save  app/X.php:12
/// · :30`); a tömör alak soronként `MAX_TARGETS` célt és célonként `MAX_SITES` helyet ír ki (a többi `+N
/// (--full)`), a `full` mindet.
pub(crate) fn render_full(
    graph: &CallGraph,
    report: &Report,
    start: &str,
    rel: &dyn Fn(&str) -> String,
    full: bool,
    lang: Lang,
) -> String {
    let depth = report.depth;
    let methods = report.visited;
    let mut lines = vec![if methods == 1 {
        crate::tfl!(
            lang,
            "effects of {start}  (depth {depth}; {methods} method)",
            "hatások: {start}  (mélység {depth}; {methods} metódus)"
        )
    } else {
        crate::tfl!(
            lang,
            "effects of {start}  (depth {depth}; {methods} methods)",
            "hatások: {start}  (mélység {depth}; {methods} metódus)"
        )
    }];
    for effect in Effect::ALL {
        let entries = report.entries(effect);
        if entries.is_empty() {
            continue;
        }
        let (targets, sites) = if full {
            (entries.len(), usize::MAX)
        } else {
            (MAX_TARGETS, MAX_SITES)
        };
        let mut previous: Option<u32> = None;
        // a belépő hívás helye soronként egyszer: az első helynél, amelyiknek van
        let mut hop_shown = false;
        let shown: Vec<String> = entries
            .iter()
            .take(targets)
            .map(|entry| {
                let places: Vec<String> = entry
                    .places()
                    .take(sites)
                    .map(|place| {
                        let at = site_text(graph, rel, place.site, &mut previous);
                        let marks = place.marks();
                        // a ciklusból hívott segéd hatása mindig a ciklusbeli hívás helyével áll
                        let hop = match (place.looped, place.hop) {
                            (Some(LoopMark::Via(site)), _) => {
                                format!(" ← {}", hop_text(graph, rel, site))
                            }
                            (_, Some(site)) if !hop_shown => {
                                hop_shown = true;
                                format!(" ← {}", hop_text(graph, rel, site))
                            }
                            _ => String::new(),
                        };
                        format!("{at}{marks}{hop}")
                    })
                    .collect();
                let mut text = format!("{}  {}", entry.label, places.join(" · "));
                let hidden = (entry.more.len() + 1).saturating_sub(sites);
                if hidden > 0 {
                    text.push_str(&format!(" +{hidden} (--full)"));
                }
                text
            })
            .collect();
        let mut line = format!("{:<10} {}", effect.label(), shown.join(" · "));
        if entries.len() > targets {
            line.push_str(&format!(" … +{} (--full)", entries.len() - targets));
        }
        lines.push(line);
    }
    if report.is_empty() {
        lines.push(if report.unruled.is_empty() {
            crate::tfl!(lang, "no side effects found", "nincs mellékhatás")
        } else {
            // a bejárt fájlok nyelvére nincs szabály: a „nincs mellékhatás” hamis állítás volna
            let extensions = report.unruled.join(" / ");
            crate::tfl!(
                lang,
                "no effect rules for {extensions} here ({RULED} only)",
                "itt nincs hatás-szabály ({extensions}); csak: {RULED}"
            )
        });
    }
    lines.extend(name_only_line(graph, report, rel, lang));
    let mut parts: Vec<String> = Vec::new();
    if report.beyond > 0 {
        let n = report.beyond;
        parts.push(if n == 1 {
            crate::tfl!(
                lang,
                "{n} method beyond depth {depth}",
                "{n} metódus a {depth}. mélységen túl"
            )
        } else {
            crate::tfl!(
                lang,
                "{n} methods beyond depth {depth}",
                "{n} metódus a {depth}. mélységen túl"
            )
        });
    }
    if report.capped {
        parts.push(crate::tfl!(
            lang,
            "stopped at {NODE_CAP} methods",
            "{NODE_CAP} metódusnál megállt"
        ));
    }
    if !parts.is_empty() {
        let list = parts.join(", ");
        lines.push(crate::tfl!(
            lang,
            "? not followed: {list} (--depth / callers to check)",
            "? nem követve: {list} (--depth / callers az ellenőrzéshez)"
        ));
    }
    lines.extend(vendor_line(graph, report, rel, lang));
    lines.extend(dynamic_lines(graph, report, rel, lang));
    format!("{}\n", lines.join("\n"))
}

#[cfg(test)]
mod tests;
