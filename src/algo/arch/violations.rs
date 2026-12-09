//! A rétegek közti hívások szabálysértései. Csak biztos (`Certain`) hívás számít, azonos ökoszisztémán belül:
//!
//! - `up`: a hívott réteg rangja legalább 3-mal kisebb (pl. `model → service`); 1–2 különbség csak megjegyzés
//!   (a végén egy számmal). Az eseményszerű szerepek (event, listener, job, mail…) hívása sosem sértés: a
//!   keretrendszer is így köt, és bárhonnan szabad eseményt küldeni / sorba állítani;
//! - `skip`: a felület-közeli réteg (controller, page…) közvetlenül a repository-t hívja, holott az ökoszisztémában
//!   legalább 3 service-fájl van (a service-réteg kihagyása).
//!
//! A konténer nélküli, réteg nélküli függvény (globális segéd) átlátszó: legfeljebb 2 ilyen függvényen át is
//! megkeressük a célt, és a sort az egész lánccal és a hívási helyekkel írjuk ki.

use std::collections::{HashMap, HashSet};

use super::{Ctx, FileLayer, MAX_VIOLATIONS, label, real};
use crate::algo::effects::def_label;
use crate::algo::graph::{Certainty, Edge, NodeId};
use crate::profile::{Layer, Mixed};

/// Legfeljebb ennyi segédfüggvényen át követjük a hívást.
const MAX_HELPERS: usize = 2;
/// Ekkora (vagy nagyobb) rang-különbség a felfelé hívásnál sértés.
const UP_LIMIT: u8 = 3;
/// A `skip` szabályhoz legalább ennyi service-fájl kell az ökoszisztémában.
const MIN_SERVICES: usize = 3;
/// A `skip` szabály hívó szerepei (a felület-közeli rétegek).
const FRONT: [&str; 5] = ["controller", "page", "handler", "view", "component"];
/// Hívott szerepek, amelyeket bárhonnan szabad hívni (eseményszerű / keretrendszer által kötött, vagy segéd:
/// URL-segédek, konfiguráció, util — ezek hívása nem rétegsértés).
const OPEN: [&str; 12] = [
    "route",
    "config",
    "util",
    "event",
    "listener",
    "observer",
    "job",
    "notification",
    "mail",
    "command",
    "handler",
    "policy",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Up,
    Skip,
}

/// Egy szabálysértés: a lánc a hívótól a célig (a közbülsők globális segédfüggvények), a hívási helyek élenként.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    pub kind: Kind,
    pub diff: u8,
    pub from: Layer,
    pub to: Layer,
    pub chain: Vec<NodeId>,
    pub sites: Vec<(u32, u32)>,
}

/// A keresés eredménye.
#[derive(Default)]
pub(crate) struct Found {
    pub items: Vec<Violation>,
    /// A megjegyzés-szintű (1–2 rang-különbségű) felfelé hívások száma.
    pub notes: usize,
    seen: HashSet<(Kind, NodeId, NodeId)>,
}

impl Ctx<'_> {
    /// A réteg nélküli, konténer nélküli függvény (globális segéd) átlátszó a lánc számára.
    fn is_helper(&self, node: NodeId) -> bool {
        real(self.graph(), node)
            && self.graph().node(node).container.is_none()
            && self.layer_of(node).is_none()
    }

    fn services_in(&self, like: Layer, files: &HashMap<Layer, usize>) -> usize {
        files
            .iter()
            .filter(|(layer, _)| layer.role.name() == "service" && layer.eco == like.eco)
            .map(|(_, count)| count)
            .sum()
    }
}

/// A szabálysértések a hatókörben.
pub(crate) fn find(ctx: &Ctx<'_>) -> Found {
    let graph = ctx.graph();
    let mut per_layer: HashMap<Layer, usize> = HashMap::new();
    for file in ctx.layers.iter().flatten() {
        *per_layer.entry(file.layer).or_default() += 1;
    }
    let mut found = Found::default();
    for caller in graph.ids() {
        if !real(graph, caller) || !ctx.in_scope(caller) {
            continue;
        }
        let Some(from) = ctx.layer_of(caller) else {
            continue;
        };
        for edge in graph.callees(caller) {
            if edge.certainty != Certainty::Certain {
                continue;
            }
            let mut walk = Walk {
                ctx,
                from,
                files: &per_layer,
                chain: vec![caller],
                sites: Vec::new(),
            };
            walk.follow(edge, &mut found);
        }
    }
    found.items.sort_by(|a, b| {
        b.diff.cmp(&a.diff).then_with(|| {
            let key = |v: &Violation| (v.chain[0], v.chain[v.chain.len() - 1]);
            key(a).cmp(&key(b))
        })
    });
    found
}

struct Walk<'a, 'c> {
    ctx: &'a Ctx<'c>,
    from: &'a FileLayer,
    files: &'a HashMap<Layer, usize>,
    chain: Vec<NodeId>,
    sites: Vec<(u32, u32)>,
}

impl Walk<'_, '_> {
    fn follow(&mut self, edge: &Edge, found: &mut Found) {
        // a megosztott hivatkozás kimásolva: a rekurzió közben nem köti a `self`-et
        let ctx = self.ctx;
        let graph = ctx.graph();
        let target = edge.to;
        if !real(graph, target) {
            return;
        }
        self.chain.push(target);
        self.sites.push(edge.call_site);
        match ctx.layer_of(target) {
            Some(to) => self.judge(to.layer, found),
            None if ctx.is_helper(target) && self.chain.len() - 1 <= MAX_HELPERS => {
                for next in graph.callees(target) {
                    let fresh = !self.chain.contains(&next.to);
                    if next.certainty == Certainty::Certain
                        && fresh
                        && (self.chain.len() - 1 < MAX_HELPERS || ctx.layer_of(next.to).is_some())
                    {
                        self.follow(next, found);
                    }
                }
            }
            None => {}
        }
        self.chain.pop();
        self.sites.pop();
    }

    fn judge(&self, to: Layer, found: &mut Found) {
        let from = self.from.layer;
        if from.eco != to.eco || from.role == to.role {
            return;
        }
        let (rank_from, rank_to) = (from.role.rank(), to.role.rank());
        let (kind, diff) = if rank_from > rank_to {
            if OPEN.contains(&to.role.name()) {
                return;
            }
            let diff = rank_from - rank_to;
            if diff < UP_LIMIT {
                found.notes += 1;
                return;
            }
            (Kind::Up, diff)
        } else if to.role.name() == "repository"
            && FRONT.contains(&from.role.name())
            && self.ctx.services_in(from, self.files) >= MIN_SERVICES
        {
            (Kind::Skip, rank_to - rank_from)
        } else {
            return;
        };
        let (first, last) = (self.chain[0], self.chain[self.chain.len() - 1]);
        if !found.seen.insert((kind, first, last)) {
            return;
        }
        found.items.push(Violation {
            kind,
            diff,
            from,
            to,
            chain: self.chain.clone(),
            sites: self.sites.clone(),
        });
    }
}

/// A szakasz sorai.
pub(crate) fn section(ctx: &Ctx<'_>) -> Vec<String> {
    let lang = ctx.lang;
    let found = find(ctx);
    let graph = ctx.graph();
    let mixed = Mixed::of(
        found
            .items
            .iter()
            .flat_map(|v| [v.from, v.to])
            .chain(ctx.layers.iter().flatten().map(|f| f.layer)),
    );
    if found.items.is_empty() && found.notes == 0 {
        return vec![crate::tfl!(
            lang,
            "violations: none",
            "szabálysértések: nincs"
        )];
    }
    let mut lines = vec![crate::tfl!(
        lang,
        "violations ({}):",
        "szabálysértések ({}):",
        found.items.len()
    )];
    let shown = if ctx.full {
        found.items.len()
    } else {
        MAX_VIOLATIONS
    };
    for violation in found.items.iter().take(shown) {
        let last = violation.chain.len() - 1;
        let names: Vec<String> = violation
            .chain
            .iter()
            .enumerate()
            .map(|(at, &node)| {
                if at == 0 || at == last {
                    def_label(graph, node)
                } else {
                    // a segédfüggvény definíciójának helye is látszik
                    let info = graph.node(node);
                    format!(
                        "{}() ({}:{})",
                        def_label(graph, node),
                        ctx.project.file_rel(info.file),
                        info.line
                    )
                }
            })
            .collect();
        let sites: Vec<String> = violation
            .sites
            .iter()
            .map(|&site| ctx.project.place(site))
            .collect();
        let word = match violation.kind {
            Kind::Up => crate::tfl!(lang, "up  ", "fel  "),
            Kind::Skip => crate::tfl!(lang, "skip", "ugrik"),
        };
        lines.push(format!(
            "  {word} {}→{}  {}  ({})",
            label(violation.from, &mixed),
            label(violation.to, &mixed),
            names.join(" → "),
            sites.join(", ")
        ));
    }
    let more = found.items.len().saturating_sub(shown);
    if more > 0 {
        lines.push(crate::tfl!(
            lang,
            "  +{more} more (--full)",
            "  +{more} további (--full)"
        ));
    }
    let notes = found.notes;
    if notes > 0 {
        lines.push(if notes == 1 {
            crate::tfl!(
                lang,
                "  +{notes} minor upward call (rank difference 1-2)",
                "  +{notes} kisebb felfelé hívás (rangkülönbség 1-2)"
            )
        } else {
            crate::tfl!(
                lang,
                "  +{notes} minor upward calls (rank difference 1-2)",
                "  +{notes} kisebb felfelé hívás (rangkülönbség 1-2)"
            )
        });
    }
    lines
}
