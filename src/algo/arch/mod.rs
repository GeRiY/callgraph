//! `show <mappa> --format arch`: a projekt szerkezeti képe a hívásgráfból, legfeljebb ~25 sorban.
//!
//! 1. `layers`: a felismert rétegek (a `profile` osztályozójával: mappa / név alapján) mappával és metódus-számmal,
//!    és a rétegek közti biztos hívások száma; felismert réteg nélkül a könyvtárak közti hívásokból vezetett szintek
//!    (`depth.rs`, a fejsor megmondja);
//! 2. `violations`: a felfelé (hívott réteg rangja kisebb) vagy a rétegeket átugró hívások — globális segédfüggvényen
//!    át is (`Controller::m → helper() → Repo::x`);
//! 3. `cycles`: a körök (erősen összefüggő komponensek) metódus- és osztályszinten, és a konstruktor-injektálás körei,
//!    komponensenként egy tanú-körrel és a hívási helyekkel. A nem záródó (majdnem-)kör nem számít.
//!
//! A hatókör (a lekérdezett mappa) a hívót szűri; a gráf az egész projektre épül.

mod coupling;
mod ctor;
mod cycles;
mod depth;
mod scc;
#[cfg(test)]
mod tests;
mod violations;

use std::collections::HashMap;
use std::path::Path;

use super::graph::{
    CallGraph, Certainty, FIRST_WIRE, FLAG_SYNTHETIC, FLAG_TEST, NodeId, category_name,
};
use super::project::{Project, Scope};
use crate::i18n::Lang;
use crate::index::TypeHierarchy;
use crate::model::FileGraph;
use crate::profile::{Classifier, Layer, Mixed, settled_class};

/// Legfeljebb ennyi réteg-sor, hívás-pár és szabálysértés-sor.
const MAX_LAYERS: usize = 8;
const MAX_FLOWS: usize = 6;
const MAX_VIOLATIONS: usize = 8;
/// A kiírt körök száma.
const MAX_CYCLES: usize = 10;

/// Egy fájl rétege és a döntéshez kötődő mappa.
pub(crate) struct FileLayer {
    pub layer: Layer,
    pub anchor: String,
}

/// A jelentés közös adatai.
pub(crate) struct Ctx<'a> {
    pub project: &'a Project<'a>,
    /// A `CallGraph` fájlsorszámai szerint: a réteg (csak az alkalmazás-rétegek), ha van.
    pub layers: Vec<Option<FileLayer>>,
    pub scope: &'a Scope,
    pub lang: Lang,
    /// `--full`: minden réteg, szabálysértés és kör, `+N további` sor nélkül.
    pub full: bool,
}

impl Ctx<'_> {
    pub(crate) fn graph(&self) -> &CallGraph {
        self.project.graph
    }

    pub(crate) fn layer_of(&self, node: NodeId) -> Option<&FileLayer> {
        let info = self.graph().node(node);
        if info.is_leaf() {
            return None;
        }
        self.layers.get(info.file as usize)?.as_ref()
    }

    pub(crate) fn in_scope(&self, node: NodeId) -> bool {
        self.scope
            .contains(self.project.file_rel(self.graph().node(node).file))
    }

    pub(crate) fn rel(&self, node: NodeId) -> &str {
        self.project.file_rel(self.graph().node(node).file)
    }
}

/// Valódi (nem teszt, nem `Leaf`, nem szintetikus) definíció-e.
pub(crate) fn real(graph: &CallGraph, node: NodeId) -> bool {
    let info = graph.node(node);
    !info.is_leaf() && !info.has(FLAG_TEST) && !info.has(FLAG_SYNTHETIC)
}

/// Útvonal-definíciós fájl-e: PHP-nál egy kisbetűs `routes` mappa alatt (`routes/web.php`, `config/routes/x.php`),
/// minden más nyelvnél (JS / TS `routes`, `router`, Wayfinder / Ziggy generált) a név szerinti besorolás marad.
/// A `\` és `/` elválasztó egyaránt jó.
fn is_route_definition(rel: &str) -> bool {
    if !rel.to_ascii_lowercase().ends_with(".php") {
        return true;
    }
    let mut parts: Vec<&str> = rel.split(['/', '\\']).collect();
    parts.pop();
    parts.contains(&"routes")
}

/// A fájlok rétege a profillal azonos besorolással: az útjukból, a kód-jelet kívánó szerepeket (`event`,
/// `listener`, `job`, `mail`, `notification`) a gráf kód-jele (öröklés, hívás) erősíti meg.
fn file_layers(project: &Project<'_>, classifier: &Classifier) -> Vec<Option<FileLayer>> {
    let hierarchy = TypeHierarchy::from_graphs(project.facts.iter().map(|(_, graph)| *graph));
    let by_path: HashMap<&str, &FileGraph> = project.facts.iter().copied().collect();
    project
        .rels
        .iter()
        .enumerate()
        .map(|(at, rel)| {
            let graph = by_path.get(project.graph.file(at as u32)).copied();
            let class = settled_class(classifier, rel, graph, &hierarchy)?;
            let layer = class.layer().filter(|layer| layer.role.in_flow())?;
            // a `route` réteg csak útvonal-definíciós fájl; egy PHP-osztály (pl. `app/Support/Urls`) nem
            if layer.role.name() == "route" && !is_route_definition(rel) {
                return None;
            }
            Some(FileLayer {
                layer,
                anchor: class.anchor,
            })
        })
        .collect()
}

/// A jelentés a megnyitott projektről.
pub(crate) fn report(
    project: &Project<'_>,
    scope: &Scope,
    classifier: &Classifier,
    lang: Lang,
    full: bool,
) -> String {
    let compute = || {
        let _timing = crate::timing::span("arch");
        let ctx = Ctx {
            project,
            layers: file_layers(project, classifier),
            scope,
            lang,
            full,
        };
        let mut lines = layers_section(&ctx);
        lines.extend(coupling::section(&ctx));
        lines.extend(violations::section(&ctx));
        lines.extend(cycles::section(&ctx));
        let mut text = lines.join("\n");
        text.push('\n');
        text
    };
    // a jelentés a gráf, a tények és a kulcsban álló bemenetek tiszta függvénye: a tárolt gráfnál a gráf
    // élettartamára megjegyezve (ugyanaz a szöveg, újraszámolás nélkül)
    match project.cache() {
        Some(cache) => cache.report(&memo_key(project, scope, classifier, lang, full), compute),
        None => compute(),
    }
}

/// A megjegyzett jelentés kulcsa: minden bemenet, ami a gráfon és a tényeken kívül a szöveget alakítja (a gyökér, a
/// hatókör, a `.callgraph-layers` hozzárendelései, a nyelv és a `--full`).
fn memo_key(
    project: &Project<'_>,
    scope: &Scope,
    classifier: &Classifier,
    lang: Lang,
    full: bool,
) -> String {
    format!(
        "arch\u{0}{:?}\u{0}{scope:?}\u{0}{:?}\u{0}{lang:?}\u{0}{full}",
        project.root(),
        classifier.overrides()
    )
}

/// A belépő: a projekt megnyitása és a jelentés; `None`, ha a projekt nem olvasható.
pub(crate) fn run(root: &Path, scope: &Scope, lang: Lang, full: bool) -> Option<String> {
    let classifier = Classifier::for_root(root);
    super::project::open(root, &|project| {
        report(project, scope, &classifier, lang, full)
    })
}

/// A réteg kiírt neve.
fn label(layer: Layer, mixed: &Mixed) -> String {
    layer.label(mixed)
}

fn layers_section(ctx: &Ctx<'_>) -> Vec<String> {
    let graph = ctx.graph();
    let mut methods: HashMap<Layer, usize> = HashMap::new();
    let mut folders: HashMap<Layer, HashMap<&str, usize>> = HashMap::new();
    let mut flows: HashMap<(Layer, Layer), usize> = HashMap::new();
    // a réteg-párok hívásai közül ennyi event-kiváltás (`wire_event`: a kiváltó hely → az event figyelője)
    let mut by_event: HashMap<(Layer, Layer), usize> = HashMap::new();
    for id in graph.ids() {
        if !real(graph, id) || !ctx.in_scope(id) {
            continue;
        }
        let Some(from) = ctx.layer_of(id) else {
            continue;
        };
        *methods.entry(from.layer).or_default() += 1;
        *folders
            .entry(from.layer)
            .or_default()
            .entry(from.anchor.as_str())
            .or_default() += 1;
        for edge in graph.callees(id) {
            // biztos hívás, vagy keretrendszer-bekötés (`Via`, wire_*: a kiváltó hely → event-figyelő / job), így az
            // event / listener / job rétegek is szerepelnek (pl. `service→listener`)
            let wired = edge.certainty == Certainty::Via && edge.category >= FIRST_WIRE;
            if !(edge.certainty == Certainty::Certain || wired) || !real(graph, edge.to) {
                continue;
            }
            if let Some(to) = ctx.layer_of(edge.to).filter(|to| to.layer != from.layer) {
                *flows.entry((from.layer, to.layer)).or_default() += 1;
                if wired && category_name(edge.category) == "wire_event" {
                    *by_event.entry((from.layer, to.layer)).or_default() += 1;
                }
            }
        }
    }
    let lang = ctx.lang;
    if methods.is_empty() {
        // nincs felismert réteg: a könyvtárak közti hívásokból vezetett szintek (vagy a „nincs réteg” sor)
        return depth::section(ctx);
    }
    let mixed = Mixed::of(methods.keys().copied());
    let mut layers: Vec<Layer> = methods.keys().copied().collect();
    layers.sort_by_key(|layer| (layer.role.display_order(), *layer));
    // `--full`: minden réteg
    let shown = if ctx.full { layers.len() } else { MAX_LAYERS };
    let more = layers.len().saturating_sub(shown);
    layers.truncate(shown);
    let rows: Vec<(String, String, usize)> = layers
        .iter()
        .map(|layer| {
            let folder = folders[layer]
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                .map_or("", |(folder, _)| *folder);
            (label(*layer, &mixed), folder.to_owned(), methods[layer])
        })
        .collect();
    let name_width = rows
        .iter()
        .map(|row| row.0.chars().count())
        .max()
        .unwrap_or(0);
    let folder_width = rows
        .iter()
        .map(|row| row.1.chars().count())
        .max()
        .unwrap_or(0);
    let mut lines = vec![crate::tfl!(
        lang,
        "layers ({}):",
        "rétegek ({}):",
        methods.len()
    )];
    for (name, folder, count) in rows {
        let count = if count == 1 {
            crate::tfl!(lang, "{count} method", "{count} metódus")
        } else {
            crate::tfl!(lang, "{count} methods", "{count} metódus")
        };
        lines.push(format!(
            "  {name:<name_width$}  {folder:<folder_width$}  {count}"
        ));
    }
    if more > 0 {
        lines.push(crate::tfl!(
            lang,
            "  +{more} more (--full)",
            "  +{more} további (--full)"
        ));
    }
    let mut pairs: Vec<((Layer, Layer), usize)> = flows.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    if !pairs.is_empty() {
        let shown: Vec<String> = pairs
            .iter()
            .take(MAX_FLOWS)
            .map(|((from, to), count)| {
                // az event-kiváltásból jövő él nem közvetlen hívás: `service→listener 2 (events)`
                let events = by_event.get(&(*from, *to)).copied().unwrap_or(0);
                let note = if events == 0 {
                    String::new()
                } else if events == *count {
                    crate::tfl!(lang, " (events)", " (eventek)")
                } else {
                    crate::tfl!(lang, " ({events} events)", " ({events} event)")
                };
                format!(
                    "{}→{} {count}{note}",
                    label(*from, &mixed),
                    label(*to, &mixed)
                )
            })
            .collect();
        lines.push(crate::tfl!(
            lang,
            "calls: {}",
            "hívások: {}",
            shown.join(", ")
        ));
    }
    lines
}
