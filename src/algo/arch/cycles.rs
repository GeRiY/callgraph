//! A körök: erősen összefüggő komponensek a hívásgráfon (metódus- és osztályszinten) és a konstruktor-
//! injektálás gráfján. Biztos és közvetett (`Certain`, `Via`) él számít; a teszt, az önhívás, a találgatás és az
//! Eloquent-kapcsolat (`orm_relation`) nem. Komponensenként egy tanú-kör, a hívási helyekkel; a majdnem-kör (egy
//! út, amely nem záródik) nem komponens, így nem jelenik meg.

use std::collections::{HashMap, HashSet};

use super::scc::{self, Adjacency};
use super::{Ctx, MAX_CYCLES, ctor, real};
use crate::algo::effects::def_label;
use crate::algo::graph::{Certainty, NodeId, category_name};
use crate::index::{TypeHierarchy, normalize_type, same_type};

/// A tanú-körből ennyi csomópontot írunk ki (a többi `…`).
const SHOWN_NODES: usize = 7;

/// A kör fajtája (az osztály- és a ctor-kör összevonásához).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Method,
    Class,
    Ctor,
}

/// Egy kiírandó kör: rendezési kulcs (az érintett osztályok, a komponens mérete) és a sor adatai.
struct Entry {
    classes: usize,
    size: usize,
    kind: Kind,
    /// A tanú-kör osztályai rendezve: (fájl, osztály) — ebből látszik, hogy egy osztály- és egy ctor-kör ugyanaz-e
    /// (metódus-körnél üres).
    members: Vec<(String, String)>,
    names: Vec<String>,
    sites: Vec<String>,
    /// A komponens összes tagjának neve rendezve, ha a komponens nagyobb a tanú-körnél (különben üres).
    group: Vec<String>,
    /// Metódus-kör: a tanú-kör osztály-gyűrűje sorrendben — (a fájl útja, ahogy a gráf ismeri; osztály), az
    /// egymást követő azonos osztályok összevonva. Más körnél (és konténer nélküli függvényt érintő körnél) üres.
    ring: Vec<(String, String)>,
    /// A metódus-kör osztály-gyűrűje egyben konstruktor-injektálási kör is: az injektálás helyei (különben üres).
    injected: Vec<String>,
}

/// A csoport tagjaiból ennyi név íródik ki (a többi `+N`).
const MAX_GROUP_NAMES: usize = 8;

impl Entry {
    /// A kör sora: `method cycle A → B → A  (calls: mappa/{hely, hely}; group of N: tagok)`; hosszú körnél a közepe
    /// `…`. A helyek fajtája címkézett: `calls:` a hívás sorai, `ctor:` az injektálás (konstruktor-paraméter)
    /// sorai; ha a metódus-kör osztályai egymást injektálják is, mindkettő áll (`ctor + method cycle`). A csoport
    /// (méret és tagok) csak akkor áll ott, ha a komponens nagyobb, mint a tanú-kör; a `note` záró megjegyzés a
    /// zárójelben (`; no method loop`).
    fn line(&self, lang: crate::i18n::Lang, note: &str) -> String {
        let both = !self.injected.is_empty();
        let label = match self.kind {
            Kind::Method if both => {
                crate::tfl!(lang, "ctor + method cycle", "ctor- + metódus-kör")
            }
            Kind::Method => crate::tfl!(lang, "method cycle", "metódus-kör"),
            Kind::Class => crate::tfl!(lang, "class cycle", "osztály-kör"),
            Kind::Ctor => crate::tfl!(lang, "ctor cycle", "ctor-kör"),
        };
        let names = &self.names;
        let cut = names.len() > SHOWN_NODES + 1;
        let shown = if cut { SHOWN_NODES } else { names.len() };
        let mut text = names[..shown].join(" → ");
        if cut {
            text.push_str(" → …");
        }
        text.push_str(" → ");
        text.push_str(&names[0]);
        let site_kind = if self.kind == Kind::Ctor {
            "ctor".to_owned()
        } else {
            crate::tfl!(lang, "calls", "hívások")
        };
        let mut places = format!(
            "{site_kind}: {}",
            factored(&self.sites[..shown.min(self.sites.len())], cut)
        );
        if both {
            places.push_str("; ctor: ");
            places.push_str(&factored(&self.injected, false));
        }
        if !self.group.is_empty() {
            let group = self.size;
            let mut members = self
                .group
                .iter()
                .take(MAX_GROUP_NAMES)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            if self.group.len() > MAX_GROUP_NAMES {
                members.push_str(&format!(", +{}", self.group.len() - MAX_GROUP_NAMES));
            }
            places.push_str(&crate::tfl!(
                lang,
                "; group of {group}: {members}",
                "; {group} tagú csoport: {members}"
            ));
        }
        places.push_str(note);
        format!("{label} {text}  ({places})")
    }
}

/// A komponens tagjainak nevei rendezve, ha a komponens nagyobb a tanú-körnél (különben üres).
fn group_names(size: usize, witness: usize, names: impl Iterator<Item = String>) -> Vec<String> {
    if size <= witness {
        return Vec::new();
    }
    let mut names: Vec<String> = names.collect();
    names.sort();
    names.dedup();
    names
}

/// A helyek (`út:sor`) a közös mappájuk kiemelésével: `app/Flow/{A.php:20, B.php:14}`; közös mappa nélkül (vagy
/// egyetlen helynél) vesszővel felsorolva. `cut`: a lista rövidített (`, …` a végén).
fn factored(sites: &[String], cut: bool) -> String {
    let tail = if cut { ", …" } else { "" };
    let dirs: Vec<Vec<&str>> = sites
        .iter()
        .map(|site| {
            let mut parts: Vec<&str> = site.split('/').collect();
            parts.pop();
            parts
        })
        .collect();
    let shortest = dirs.iter().map(Vec::len).min().unwrap_or(0);
    let common = (0..shortest)
        .take_while(|&i| dirs.iter().all(|dir| dir[i] == dirs[0][i]))
        .count();
    if sites.len() < 2 || common == 0 {
        return format!("{}{tail}", sites.join(", "));
    }
    let prefix = dirs[0][..common].join("/");
    let rest: Vec<&str> = sites.iter().map(|site| &site[prefix.len() + 1..]).collect();
    format!("{prefix}/{{{}{tail}}}", rest.join(", "))
}

/// A két osztály ugyanabban a típus-családban van-e (ős / leszármazott / trait / interfész): az ilyen hívás
/// öröklés, nem függőségi kör.
pub(super) fn related(
    hierarchy: &TypeHierarchy,
    cache: &mut HashMap<String, Vec<String>>,
    a: &str,
    b: &str,
) -> bool {
    let (a, b) = (normalize_type(a), normalize_type(b));
    let family = cache
        .entry(a.clone())
        .or_insert_with(|| hierarchy.family(&a));
    family.iter().any(|member| same_type(member, &b))
}

/// Az osztály teljes (névtér + név) neve.
pub(super) fn full_name(namespace: Option<&str>, name: &str) -> String {
    match namespace {
        Some(ns) if !ns.is_empty() => format!("{ns}\\{name}"),
        _ => name.to_owned(),
    }
}

/// A metódus tulajdonosa: (fájl, osztály) — a konténer nélküli függvény a fájlé.
type Owner<'a> = (u32, &'a str);

/// Az osztály, ha van (konténer nélküli függvénynek nincs).
fn class_of<'a>(ctx: &'a Ctx<'_>, node: NodeId) -> Option<Owner<'a>> {
    let info = ctx.graph().node(node);
    info.container.as_deref().map(|name| (info.file, name))
}

fn methods_and_classes(ctx: &Ctx<'_>) -> Vec<Entry> {
    let graph = ctx.graph();
    let members: Vec<NodeId> = graph.ids().filter(|&id| real(graph, id)).collect();
    let at: HashMap<NodeId, usize> = members.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    // metódus-gráf: (honnan, hová) → az első hívási hely
    let mut adj: Adjacency = vec![Vec::new(); members.len()];
    let mut sites: HashMap<(usize, usize), (u32, u32)> = HashMap::new();
    for (from, &id) in members.iter().enumerate() {
        for edge in graph.callees(id) {
            if edge.certainty == Certainty::Guess || category_name(edge.category) == "orm_relation"
            {
                continue;
            }
            let Some(&to) = at.get(&edge.to) else {
                continue;
            };
            if to != from && !adj[from].contains(&to) {
                adj[from].push(to);
                sites.insert((from, to), edge.call_site);
            }
        }
    }
    let place = |from: usize, to: usize| ctx.project.place(sites[&(from, to)]);
    let owner_of = |m: usize| {
        let info = graph.node(members[m]);
        (info.file, info.container.as_deref().unwrap_or(""))
    };
    let in_scope = |list: &[usize]| list.iter().any(|&m| ctx.in_scope(members[m]));
    // osztályok sorszámai (konténer nélküli függvény nem osztály)
    let mut class_ids: HashMap<Owner<'_>, usize> = HashMap::new();
    let mut class_nodes: Vec<NodeId> = Vec::new();
    for &id in &members {
        if let Some(owner) = class_of(ctx, id) {
            class_ids.entry(owner).or_insert_with(|| {
                class_nodes.push(id);
                class_nodes.len() - 1
            });
        }
    }
    let mut entries: Vec<Entry> = Vec::new();
    let mut covered: Vec<(HashSet<usize>, usize)> = Vec::new();
    // metódus-szint: csak az olyan komponens, amely legalább két tulajdonoson (osztályon / fájlon) átível
    let mut method_cycles: Vec<(Vec<usize>, usize)> = scc::components(&adj)
        .into_iter()
        .filter_map(|members_of| {
            let owners: HashSet<Owner<'_>> = members_of.iter().map(|&m| owner_of(m)).collect();
            (owners.len() > 1 && in_scope(&members_of)).then_some((members_of, owners.len()))
        })
        .collect();
    method_cycles.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.len().cmp(&a.0.len())));
    method_cycles.truncate(MAX_CYCLES);
    for (list, spread) in method_cycles {
        let mut cycle = scc::witness(&adj, &list);
        if cycle.is_empty() {
            continue;
        }
        scc::rotate_to_min(&mut cycle, |m| def_label(graph, members[m]));
        let names: Vec<String> = cycle
            .iter()
            .map(|&m| def_label(graph, members[m]))
            .collect();
        let places: Vec<String> = cycle
            .iter()
            .enumerate()
            .map(|(i, &m)| place(m, cycle[(i + 1) % cycle.len()]))
            .collect();
        let classes: HashSet<usize> = list
            .iter()
            .filter_map(|&m| class_of(ctx, members[m]).and_then(|o| class_ids.get(&o).copied()))
            .collect();
        covered.push((classes, spread));
        // a tanú-kör osztály-gyűrűje (a ctor-körrel való összevetéshez); konténer nélküli függvénnyel nincs gyűrű
        let mut ring: Vec<(String, String)> = Vec::new();
        for &m in &cycle {
            let info = graph.node(members[m]);
            let Some(container) = info.container.as_deref() else {
                ring.clear();
                break;
            };
            let owner = (graph.file(info.file).to_owned(), container.to_owned());
            if ring.last() != Some(&owner) {
                ring.push(owner);
            }
        }
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        let group = group_names(
            list.len(),
            cycle.len(),
            list.iter().map(|&m| def_label(graph, members[m])),
        );
        entries.push(Entry {
            classes: spread,
            size: list.len(),
            kind: Kind::Method,
            members: Vec::new(),
            names,
            sites: places,
            group,
            ring,
            injected: Vec::new(),
        });
    }
    // osztály-szint: az osztály-hívások gráfja; csak az, amit a metódus-körök nem fednek le
    let hierarchy = TypeHierarchy::from_graphs(ctx.project.facts.iter().map(|(_, g)| *g));
    let namespaces: HashMap<&str, Option<&str>> = ctx
        .project
        .facts
        .iter()
        .map(|(path, g)| (*path, g.namespace.as_deref()))
        .collect();
    let class_names: Vec<String> = class_nodes
        .iter()
        .map(|&id| {
            let info = graph.node(id);
            let ns = namespaces.get(graph.file(info.file)).copied().flatten();
            full_name(ns, info.container.as_deref().unwrap_or(""))
        })
        .collect();
    let mut families: HashMap<String, Vec<String>> = HashMap::new();
    let mut cadj: Adjacency = vec![Vec::new(); class_nodes.len()];
    let mut csites: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    for (from, tos) in adj.iter().enumerate() {
        let Some(a) = class_of(ctx, members[from]).and_then(|o| class_ids.get(&o).copied()) else {
            continue;
        };
        for &to in tos {
            let Some(b) = class_of(ctx, members[to]).and_then(|o| class_ids.get(&o).copied())
            else {
                continue;
            };
            if a != b
                && !cadj[a].contains(&b)
                && !related(&hierarchy, &mut families, &class_names[a], &class_names[b])
            {
                cadj[a].push(b);
                csites.insert((a, b), (from, to));
            }
        }
    }
    let mut class_cycles: Vec<Vec<usize>> = scc::components(&cadj)
        .into_iter()
        .filter(|list| list.iter().any(|&c| ctx.in_scope(class_nodes[c])))
        .collect();
    class_cycles.truncate(MAX_CYCLES);
    for list in class_cycles {
        let mut cycle = scc::witness(&cadj, &list);
        if cycle.is_empty() {
            continue;
        }
        scc::rotate_to_min(&mut cycle, |c| {
            graph
                .node(class_nodes[c])
                .container
                .as_deref()
                .unwrap_or("")
                .to_owned()
        });
        // a tanú-kör osztályait már lefedi egy kiírt metódus-kör: nem ismételjük
        let witnessed: HashSet<usize> = cycle.iter().copied().collect();
        if covered
            .iter()
            .any(|(classes, _)| witnessed.is_subset(classes))
        {
            continue;
        }
        let names: Vec<String> = cycle
            .iter()
            .map(|&c| {
                graph
                    .node(class_nodes[c])
                    .container
                    .as_deref()
                    .unwrap_or("")
                    .to_owned()
            })
            .collect();
        let places: Vec<String> = cycle
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let (from, to) = csites[&(c, cycle[(i + 1) % cycle.len()])];
                place(from, to)
            })
            .collect();
        let mut members: Vec<(String, String)> = cycle
            .iter()
            .zip(&names)
            .map(|(&c, name)| {
                let file = graph.node(class_nodes[c]).file;
                (ctx.project.file_rel(file).to_owned(), name.clone())
            })
            .collect();
        members.sort();
        let group = group_names(
            list.len(),
            cycle.len(),
            list.iter().map(|&c| {
                let node = graph.node(class_nodes[c]);
                node.container.as_deref().unwrap_or("").to_owned()
            }),
        );
        entries.push(Entry {
            classes: list.len(),
            size: list.len(),
            kind: Kind::Class,
            members,
            names,
            sites: places,
            group,
            ring: Vec::new(),
            injected: Vec::new(),
        });
    }
    entries
}

fn constructor_cycles(ctx: &Ctx<'_>, ctor: &ctor::Ctor) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (component, cycle) in ctor.cycles().into_iter().take(MAX_CYCLES) {
        let size = component.len();
        let files: Vec<String> = cycle
            .iter()
            .map(|&c| ctx.project.rel(&ctor.classes[c].1))
            .collect();
        if !files.iter().any(|file| ctx.scope.contains(file)) {
            continue;
        }
        let names: Vec<String> = cycle.iter().map(|&c| ctor.classes[c].0.clone()).collect();
        let places: Vec<String> = cycle
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let (path, line) = &ctor.sites[&(c, cycle[(i + 1) % cycle.len()])];
                format!("{}:{line}", ctx.project.rel(path))
            })
            .collect();
        let mut members: Vec<(String, String)> =
            files.into_iter().zip(names.iter().cloned()).collect();
        members.sort();
        let group = group_names(
            size,
            cycle.len(),
            component.iter().map(|&c| ctor.classes[c].0.clone()),
        );
        entries.push(Entry {
            classes: size,
            size,
            kind: Kind::Ctor,
            members,
            names,
            sites: places,
            group,
            ring: Vec::new(),
            injected: Vec::new(),
        });
    }
    entries
}

/// A metódus-körök, amelyeknek az osztály-gyűrűje egyben konstruktor-injektálási kör is (`A` injektálja `B`-t,
/// `B` a `C`-t, `C` az `A`-t, és a hívások ugyanezen a gyűrűn zárulnak): a sor mindkettőt mondja
/// (`ctor + method cycle`, az injektálás helyeivel), és az ugyanezeken az osztályokon álló külön ctor-kör sora
/// elmarad.
fn merge_injected(ctx: &Ctx<'_>, ctor: &ctor::Ctor, entries: &mut Vec<Entry>) {
    let mut merged: Vec<Vec<(String, String)>> = Vec::new();
    for entry in entries.iter_mut().filter(|entry| entry.ring.len() > 1) {
        let ids: Option<Vec<usize>> = entry
            .ring
            .iter()
            .map(|(file, class)| {
                ctor.classes
                    .iter()
                    .position(|(name, path)| name == class && path == file)
            })
            .collect();
        let Some(ids) = ids else {
            continue;
        };
        let pairs: Vec<(usize, usize)> = ids
            .iter()
            .enumerate()
            .map(|(i, &from)| (from, ids[(i + 1) % ids.len()]))
            .collect();
        let sites: Option<Vec<String>> = pairs
            .iter()
            .map(|pair| {
                let (path, line) = ctor.sites.get(pair)?;
                Some(format!("{}:{line}", ctx.project.rel(path)))
            })
            .collect();
        let Some(sites) = sites else {
            continue;
        };
        entry.injected = sites;
        let mut members: Vec<(String, String)> = entry
            .ring
            .iter()
            .map(|(file, class)| (ctx.project.rel(file), class.clone()))
            .collect();
        members.sort();
        merged.push(members);
    }
    entries.retain(|entry| entry.kind != Kind::Ctor || !merged.contains(&entry.members));
}

/// A szakasz sorai. Ha egy metódus-kör osztályai egymást injektálják is, egy sor mondja mindkettőt
/// (`merge_injected`). Ha egy osztály-kör és egy ctor-kör ugyanazokon az osztályokon áll, egy sor lesz belőlük: a
/// ctor-kör az injektálás helyeivel és a `no method loop` megjegyzéssel (az osztályok hívják egymást, de egyetlen
/// metódus-lánc sem záródik).
pub(crate) fn section(ctx: &Ctx<'_>) -> Vec<String> {
    let lang = ctx.lang;
    let mut entries = methods_and_classes(ctx);
    let hierarchy = TypeHierarchy::from_graphs(ctx.project.facts.iter().map(|(_, g)| *g));
    let ctor = ctor::build(ctx.project.facts, &hierarchy);
    entries.extend(constructor_cycles(ctx, &ctor));
    merge_injected(ctx, &ctor, &mut entries);
    if entries.is_empty() {
        return vec![crate::tfl!(lang, "cycles: none", "körök: nincs")];
    }
    let injected: Vec<Vec<(String, String)>> = entries
        .iter()
        .filter(|entry| entry.kind == Kind::Ctor)
        .map(|entry| entry.members.clone())
        .collect();
    let class_level: Vec<Vec<(String, String)>> = entries
        .iter()
        .filter(|entry| entry.kind == Kind::Class && injected.contains(&entry.members))
        .map(|entry| entry.members.clone())
        .collect();
    entries.retain(|entry| entry.kind != Kind::Class || !class_level.contains(&entry.members));
    // elöl a metódus-körök (a `ctor + method` is: ott valódi hívás-lánc záródik), utánuk az osztály-körök, a végén
    // a csak-ctor körök (nincs metódus-kör); azon belül a több osztályt érintő, nagyobb komponens elöl
    let rank = |kind: Kind| match kind {
        Kind::Method => 0u8,
        Kind::Class => 1,
        Kind::Ctor => 2,
    };
    entries.sort_by(|a, b| {
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then(b.classes.cmp(&a.classes))
            .then(b.size.cmp(&a.size))
    });
    let total = entries.len();
    let shown = if ctx.full { total } else { MAX_CYCLES };
    let merged = crate::tfl!(
        lang,
        "; calls both ways, no method loop",
        "; a hívások oda-vissza mennek, metódus-kör nincs"
    );
    let mut lines = vec![crate::tfl!(lang, "cycles ({total}):", "körök ({total}):")];
    lines.extend(entries.iter().take(shown).map(|entry| {
        let note = if entry.kind == Kind::Ctor && class_level.contains(&entry.members) {
            merged.as_str()
        } else {
            ""
        };
        format!("  {}", entry.line(lang, note))
    }));
    if total > shown {
        let more = total - shown;
        lines.push(crate::tfl!(
            lang,
            "  +{more} more (--full)",
            "  +{more} további (--full)"
        ));
    }
    lines
}
