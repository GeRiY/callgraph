//! Az `api` formátum `inherited:` szakasza (PHP): az osztályban nem deklarált, de rajta hívható publikus metódusok,
//! és hogy melyik törzs fut le — a PHP feloldási sorrendjében: az osztály saját metódusa > a trait-jeié (a `use`
//! sorrendjében, a trait trait-jeivel) > a szülő-osztályé (ugyanígy felfelé). Az interfész nem ad törzset.
//!
//! Az ősök forrása: ugyanaz a fájl, a Composer PSR-4 térképe (`vendor/composer/autoload_psr4.php`), végül a projekt
//! azonos nevű `.php` fájlja. A projekten kívüli (vendor) ős tagjai nem íródnak ki egyenként (`+N from Model`); a nem
//! található ős kimarad (a fejsor `extends …` része úgyis megnevezi).

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::i18n::Lang;
use crate::model::{Container, FileGraph};

/// Ennyi örökölt metódus íródik ki (`--full`: mind).
pub(super) const MAX_LINES: usize = 12;

/// Egy metódus az ős-láncban.
struct Member {
    name: String,
    /// `név(paraméterek): típus` és a `[static]` jelző, ahogy a `public API` sorai.
    text: String,
    line: u32,
    public: bool,
    private: bool,
    /// Van törzse (nem absztrakt, nem interfész-deklaráció).
    concrete: bool,
}

/// Egy ős (osztály / trait) a tagjaival.
struct Class {
    name: String,
    /// A kiírt út (a gyökérhez relatív, `/` jellel); üres: a kért fájl maga.
    path: String,
    /// A projekten kívül (vendor) áll.
    outside: bool,
    extends: Vec<String>,
    traits: Vec<String>,
    members: Vec<Member>,
}

/// Hogyan kerül az ős a láncba.
enum Origin {
    Parent,
    /// Trait; `via`: az a szülő / trait, amely használja (`None`: maga az osztály).
    Trait {
        via: Option<String>,
    },
}

struct Step {
    class: Rc<Class>,
    origin: Origin,
    /// A projekten kívüli ág gyökere (`Model`): az ág tagjai ide számolódnak.
    bucket: Option<String>,
}

/// A szakasz adatai egy konténerhez.
#[derive(Default)]
pub(super) struct Inherited {
    /// A kiírandó sorok (behúzás és sorvége nélkül), a feloldás sorrendjében.
    lines: Vec<String>,
    /// A projekten kívüli ősök: (név, publikus metódusok száma).
    outside: Vec<(String, usize)>,
    /// A saját metódus (kisbetűs név) által felülírt törzs: `AbstractGateway::charge`.
    overrides: HashMap<String, String>,
}

impl Inherited {
    /// A saját `name` metódus mit ír felül (`Szülő::név`), ha van ilyen törzs az ősökben.
    pub(super) fn overridden(&self, name: &str) -> Option<&str> {
        self.overrides
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// A szakasz szövege (üres, ha nincs örökölt publikus metódus); `full`: a sorkorlát nélkül.
    pub(super) fn render(&self, full: bool, lang: Lang) -> String {
        if self.lines.is_empty() && self.outside.is_empty() {
            return String::new();
        }
        let mut out = String::from(lang.pick("  inherited:\n", "  örökölt:\n"));
        let shown = if full {
            self.lines.len()
        } else {
            self.lines.len().min(MAX_LINES)
        };
        for line in &self.lines[..shown] {
            writeln!(out, "    {line}").unwrap();
        }
        let mut tail: Vec<String> = Vec::new();
        let rest = self.lines.len() - shown;
        if rest > 0 {
            tail.push(crate::tfl!(
                lang,
                "+{rest} more (--full)",
                "+{rest} további (--full)"
            ));
        }
        for (name, count) in &self.outside {
            tail.push(crate::tfl!(
                lang,
                "+{count} from {name}",
                "+{count} innen: {name}"
            ));
        }
        if !tail.is_empty() {
            writeln!(out, "    {}", tail.join(", ")).unwrap();
        }
        out
    }
}

/// A teljes név kulcsa: vezető `\` nélkül, kisbetűvel (a PHP osztálynevei kisbetű-érzéketlenek).
fn key_of(fqn: &str) -> String {
    fqn.trim_start_matches('\\').to_ascii_lowercase()
}

fn short_of(fqn: &str) -> &str {
    fqn.rsplit('\\').next().unwrap_or(fqn)
}

/// A gráf `fqn` nevű osztálya / trait-je (névtérrel együtt egyezik; névtér nélküli névnél a rövid név dönt).
fn class_in(graph: &FileGraph, fqn: &str, path: &str, outside: bool) -> Option<Class> {
    let wanted = key_of(fqn);
    let namespace = graph.namespace.as_deref().unwrap_or("");
    let container = graph.containers.iter().find(|c| {
        if c.kind == "interface" {
            return false;
        }
        let full = if namespace.is_empty() {
            c.name.clone()
        } else {
            format!("{namespace}\\{}", c.name)
        };
        key_of(&full) == wanted || (!wanted.contains('\\') && c.name.eq_ignore_ascii_case(&wanted))
    })?;
    let members = graph
        .methods
        .iter()
        .filter(|m| graph.owns(container, m.container.as_deref(), m.line))
        .map(|m| {
            let mut text = format!("{}({})", m.name, m.params.join(", "));
            if let Some(return_type) = &m.return_type {
                write!(text, ": {return_type}").unwrap();
            }
            if m.is_static {
                text.push_str(" [static]");
            }
            Member {
                name: m.name.clone(),
                text,
                line: m.line,
                public: m.visibility.as_deref() == Some("public"),
                private: m.visibility.as_deref() == Some("private"),
                concrete: !m.is_abstract,
            }
        })
        .collect();
    Some(Class {
        name: container.name.clone(),
        path: path.to_owned(),
        outside,
        extends: container.extends.clone().unwrap_or_default(),
        traits: container.traits.clone().unwrap_or_default(),
        members,
    })
}

/// A lemezről feloldott ősök forrása egy projekt-gyökérhez.
struct Disk {
    root: PathBuf,
    /// A Composer PSR-4 térképe: (névtér-előtag `\`-re végződve, kisbetűvel; mappa), a hosszabb előtag elöl.
    psr4: Option<Vec<(String, PathBuf)>>,
    /// A projekt `.php` fájljai (az első név szerinti keresésnél járja be).
    files: Option<Vec<PathBuf>>,
}

impl Disk {
    /// A `vendor/composer/autoload_psr4.php` sorai: `'App\\' => array($baseDir . '/app'),`.
    fn psr4(&mut self) -> &[(String, PathBuf)] {
        let root = &self.root;
        self.psr4.get_or_insert_with(|| {
            let vendor = root.join("vendor");
            let Ok(text) =
                std::fs::read_to_string(vendor.join("composer").join("autoload_psr4.php"))
            else {
                return Vec::new();
            };
            let mut map: Vec<(String, PathBuf)> = Vec::new();
            for line in text.lines() {
                let Some((prefix, dirs)) = line.split_once("=>") else {
                    continue;
                };
                let prefix = prefix.trim().trim_matches('\'').replace("\\\\", "\\");
                if prefix.is_empty() || !prefix.ends_with('\\') {
                    continue;
                }
                // `$vendorDir . '/laravel/framework/src/Illuminate'` / `$baseDir . '/app'`, több mappa is lehet
                for part in dirs.split('$').skip(1) {
                    let base = if part.starts_with("vendorDir") {
                        vendor.clone()
                    } else if part.starts_with("baseDir") {
                        root.clone()
                    } else {
                        continue;
                    };
                    let mut quoted = part.split('\'');
                    let Some(tail) = quoted.nth(1) else {
                        continue;
                    };
                    let mut dir = base;
                    dir.extend(tail.split('/').filter(|segment| !segment.is_empty()));
                    map.push((prefix.to_ascii_lowercase(), dir));
                }
            }
            map.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
            map
        })
    }

    /// Az út a gyökérhez relatívan, `/` jellel.
    fn shown(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    fn parse(&self, path: &Path, fqn: &str) -> Option<Class> {
        let graph = crate::analysis::Analyzer::shared()
            .analyze_path(path)
            .ok()?
            .graph;
        let outside = path.starts_with(self.root.join("vendor"));
        class_in(&graph, fqn, &self.shown(path), outside)
    }

    fn find(&mut self, fqn: &str) -> Option<Class> {
        let name = fqn.trim_start_matches('\\');
        let lower = name.to_ascii_lowercase();
        let candidates: Vec<PathBuf> = self
            .psr4()
            .iter()
            .filter(|(prefix, _)| lower.starts_with(prefix.as_str()))
            .map(|(prefix, dir)| {
                let mut path = dir.clone();
                path.extend(name[prefix.len()..].split('\\'));
                path.set_extension("php");
                path
            })
            .collect();
        for path in candidates {
            if path.is_file()
                && let Some(found) = self.parse(&path, fqn)
            {
                return Some(found);
            }
        }
        // PSR-4 térkép nélkül (vagy azon kívül): a projekt azonos nevű fájlja
        let root = &self.root;
        let files = self
            .files
            .get_or_insert_with(|| crate::field::files_under(root, &["php"]));
        let short = short_of(name);
        let named: Vec<PathBuf> = files
            .iter()
            .filter(|path| {
                path.file_stem()
                    .is_some_and(|stem| stem.to_string_lossy().eq_ignore_ascii_case(short))
            })
            .cloned()
            .collect();
        named.iter().find_map(|path| self.parse(path, fqn))
    }
}

/// Az ősök keresője: előbb a kért fájl saját konténerei, utána a lemez.
struct Lookup<'a> {
    local: &'a FileGraph,
    disk: Option<Disk>,
    cache: HashMap<String, Option<Rc<Class>>>,
}

impl Lookup<'_> {
    fn find(&mut self, fqn: &str) -> Option<Rc<Class>> {
        let key = key_of(fqn);
        if let Some(known) = self.cache.get(&key) {
            return known.clone();
        }
        let found = class_in(self.local, fqn, "", false)
            .or_else(|| self.disk.as_mut()?.find(fqn))
            .map(Rc::new);
        self.cache.insert(key, found.clone());
        found
    }
}

/// Egy ős felvétele a láncba (egyszer), utána a saját ősei.
fn enter(
    lookup: &mut Lookup<'_>,
    fqn: &str,
    origin: Origin,
    bucket: Option<&str>,
    seen: &mut HashSet<String>,
    steps: &mut Vec<Step>,
) {
    if !seen.insert(key_of(fqn)) {
        return;
    }
    let Some(found) = lookup.find(fqn) else {
        return;
    };
    let bucket: Option<String> = match bucket {
        Some(root) => Some(root.to_owned()),
        None => found.outside.then(|| found.name.clone()),
    };
    steps.push(Step {
        class: Rc::clone(&found),
        origin,
        bucket: bucket.clone(),
    });
    walk(
        lookup,
        &found,
        Some(found.name.as_str()),
        bucket.as_deref(),
        seen,
        steps,
    );
}

/// A `class` ősei a feloldás sorrendjében: a trait-jei (és azok trait-jei), utána a szülője ugyanígy.
fn walk(
    lookup: &mut Lookup<'_>,
    class: &Class,
    via: Option<&str>,
    bucket: Option<&str>,
    seen: &mut HashSet<String>,
    steps: &mut Vec<Step>,
) {
    for used in &class.traits {
        let origin = Origin::Trait {
            via: via.map(str::to_owned),
        };
        enter(lookup, used, origin, bucket, seen, steps);
    }
    for parent in &class.extends {
        enter(lookup, parent, Origin::Parent, bucket, seen, steps);
    }
}

/// Egy örökölt metódus sora: `describe(): string  ← HasAuditTrail app/…/HasAuditTrail.php:14 (trait via AbstractGateway)`;
/// az ős útja csak az első sorában áll (`named`), utána `← AbstractGateway :12`.
fn place(step: &Step, member: &Member, named: &mut HashSet<String>) -> String {
    let class = &step.class;
    let mut text = format!("{}  ← {}", member.text, class.name);
    if named.insert(class.name.clone()) && !class.path.is_empty() {
        write!(text, " {}:{}", class.path, member.line).unwrap();
    } else {
        write!(text, " :{}", member.line).unwrap();
    }
    match &step.origin {
        Origin::Parent => {}
        Origin::Trait { via: None } => text.push_str(" (trait)"),
        Origin::Trait { via: Some(via) } => {
            write!(text, " (trait via {via})").unwrap();
        }
    }
    text
}

/// A `container` örökölt publikus metódusai és a saját metódusai által felülírt törzsek. `None`: nem PHP-osztály /
/// trait, vagy nincs szülője és trait-je.
pub(super) fn of(graph: &FileGraph, container: &Container) -> Option<Inherited> {
    if !graph.file.to_ascii_lowercase().ends_with(".php") || container.kind == "interface" {
        return None;
    }
    let none = |list: &Option<Vec<String>>| list.as_ref().is_none_or(Vec::is_empty);
    if none(&container.extends) && none(&container.traits) {
        return None;
    }
    let file = Path::new(&graph.file);
    // csak létező fájlnál keresünk a lemezen (a memóriából elemzett forrásnál a fájl saját konténerei maradnak)
    let disk = file.is_file().then(|| {
        let start = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        Disk {
            root: crate::project::ProjectLocator::default()
                .locate(&start)
                .root()
                .to_path_buf(),
            psr4: None,
            files: None,
        }
    });
    let mut lookup = Lookup {
        local: graph,
        disk,
        cache: HashMap::new(),
    };
    let start = Class {
        name: container.name.clone(),
        path: String::new(),
        outside: false,
        extends: container.extends.clone().unwrap_or_default(),
        traits: container.traits.clone().unwrap_or_default(),
        members: Vec::new(),
    };
    let namespace = graph.namespace.as_deref().unwrap_or("");
    let own_key = if namespace.is_empty() {
        key_of(&container.name)
    } else {
        key_of(&format!("{namespace}\\{}", container.name))
    };
    let mut seen: HashSet<String> = HashSet::from([own_key]);
    let mut steps: Vec<Step> = Vec::new();
    walk(&mut lookup, &start, None, None, &mut seen, &mut steps);

    // a saját metódusok: (kisbetűs név → van törzse)
    let own: HashMap<String, bool> = graph
        .methods
        .iter()
        .filter(|m| graph.owns(container, m.container.as_deref(), m.line))
        .map(|m| (m.name.to_ascii_lowercase(), !m.is_abstract))
        .collect();
    let mut result = Inherited::default();
    // az első (legközelebbi) törzs nyer; a törzs nélküli deklaráció csak akkor látszik, ha senki sem ad törzset
    let mut provided: HashSet<String> = HashSet::new();
    let mut pending: Vec<(String, &Step, &Member)> = Vec::new();
    let mut named: HashSet<String> = HashSet::new();
    for step in &steps {
        for member in &step.class.members {
            // a szülő privát metódusa nem öröklődik (a trait-é igen, de nem publikus: itt nem sor)
            if member.private {
                continue;
            }
            let lower = member.name.to_ascii_lowercase();
            if provided.contains(&lower) {
                continue;
            }
            let own_body = own.get(&lower).copied();
            if !member.concrete {
                if member.public
                    && step.bucket.is_none()
                    && own_body.is_none()
                    && !pending.iter().any(|(name, _, _)| *name == lower)
                {
                    pending.push((lower, step, member));
                }
                continue;
            }
            provided.insert(lower.clone());
            if own_body == Some(true) {
                let target = format!("{}::{}", step.class.name, member.name);
                result.overrides.insert(lower, target);
                continue;
            }
            if own_body.is_some() || !member.public {
                continue;
            }
            let Some(bucket) = &step.bucket else {
                result.lines.push(place(step, member, &mut named));
                continue;
            };
            match result.outside.iter().position(|(name, _)| name == bucket) {
                Some(at) => result.outside[at].1 += 1,
                None => result.outside.push((bucket.clone(), 1)),
            }
        }
    }
    for (name, step, member) in pending {
        if !provided.contains(&name) {
            let text = format!("{} [abstract]", place(step, member, &mut named));
            result.lines.push(text);
        }
    }
    Some(result)
}
