//! PHP: a láncolt hívások (`X::make('k')->id(1)->push()`) fogadó-típusa a projekt metódusainak visszatérési
//! típusaiból. A frontend a feloldatlan, kifejezésen hívott metódus `on` mezőjébe a lánc kezdetét és a metódusnevek
//! sorát írja (`<expr>ret:App\X::make>id>ga`); itt, ahol minden fájl metódusa ismert, a láncot végigkövetjük:
//! `X::make` → a visszatérési osztálya, azon `id` → … → a hívás célja `Osztály::push`. A `CallerIndex` (hívók) és a
//! `CallGraph` (trace) ugyanezt a feloldót használja, így a kettő egyezik.
//!
//! A reláció-property láncszemei (`Ns\Order::*orderItems>.product`): a `*név` a `név` többes reláció eleme
//! (`foreach ($order->orderItems as $item)`), a `.név` az egy-az-egyhez reláció property-je (`$item->product`) — a
//! célmodell a modell `orm_relation` hívásából (`hasMany(OrderItem::class)`) jön.

use std::collections::{HashMap, HashSet};
mod eloquent;
mod generics;

use crate::model::{AUTH_USER_ROOT, Call, FileGraph, Method};

use super::anchor::plain_name;
use super::hierarchy::{TypeHierarchy, normalize};
use super::wiring::{qualify, resolve};
use crate::lang::php::eloquent::{ARG_LINK, MANY_MARK, OWN_MARK, builder_link};

/// Reláción hívva a célmodell tábláját író metódusok (az `associate` / `attach` / `sync` nem: más táblát írnak).
const MODEL_WRITERS: [&str; 15] = [
    "create",
    "createmany",
    "createquietly",
    "forcecreate",
    "firstorcreate",
    "updateorcreate",
    "update",
    "delete",
    "forcedelete",
    "insert",
    "upsert",
    "increment",
    "decrement",
    "save",
    "savemany",
];

/// Legfeljebb ennyi láncszemet követünk (a kezdettel együtt).
const MAX_LINKS: usize = 10;

/// Egy metódus visszatérése.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ret {
    /// `static` / `$this`: a hívott példány osztálya (öröklésnél a leszármazott).
    This,
    /// Egy konkrét osztály teljes neve (`self` a deklaráló osztály).
    Class(String),
}

/// A projekt PHP-metódusainak osztály-visszatérései: (normalizált típus, kisbetűs metódus) → visszatérés.
#[derive(Debug, Default)]
pub(crate) struct ReturnTable {
    returns: HashMap<(String, String), Ret>,
    /// Az Eloquent-relációk: (normalizált modell, kisbetűs reláció-metódus) → (a célmodell teljes neve, többes-e).
    /// A reláció-property láncszemeihez (`Ns\Order::*orderItems>.product`).
    relations: HashMap<(String, String), (String, bool)>,
    /// A több célmodellű reláció-metódusok (feltételes `hasMany(A::class)` / `hasMany(B::class)`): a cél csak tipp.
    ambiguous: HashSet<(String, String)>,
    /// A bejelentkezett felhasználó modellje (`Auth::user()`): a projekt `App\Models\User` / `App\User` osztálya, és
    /// hogy egyértelmű-e (mindkettő létezik: nem az).
    user_model: Option<(String, bool)>,
    /// A property-k deklarált osztály-típusa: (normalizált osztály, property-név) → a típus teljes neve. A `.név`
    /// láncszem ezt követi, ha a `név` nem reláció (`$this->effects->mailer->send()`, `Effects::$mailer: Mailer`).
    properties: HashMap<(String, String), String>,
    /// A szabad függvények deklarált osztály-visszatérése: kisbetűs teljes név → osztály (`None`: nincs, vagy a név
    /// több deklarációja eltér).
    functions: HashMap<String, Option<String>>,
    /// A projekt deklarált metódusai: (normalizált típus, kisbetűs név) → eredeti név. A beépített tábla előtt ezek
    /// döntenek.
    declared: HashMap<(String, String), String>,
    /// A modellek építő-jelöltjei: normalizált modell → (teljes modellnév, építő-osztályok).
    builders: HashMap<String, (String, Vec<String>)>,
    /// A docblockban deklarált kollekció-visszatérés elem-típusa: (típus, kisbetűs metódus).
    elements: HashMap<(String, String), generics::TypeRef>,
    /// A szabad függvények elem-típusa (`None`: nincs, vagy a deklarációk eltérnek).
    function_elements: HashMap<String, Option<String>>,
    /// A `@template` nevek típusonként.
    templates: HashMap<String, Vec<String>>,
    /// A közvetlen szülők (ős, interfész, trait) és a nekik adott argumentumok.
    parents: HashMap<String, Vec<generics::ParentArgs>>,
    /// Az interfészek: ha egy osztály / trait is deklarálja a metódust, az dönt.
    interfaces: HashSet<String>,
    /// A saját `@return`-nel dokumentált metódusok: nem öröklik az ős / interfész generikus docblockját.
    documented: HashSet<(String, String)>,
    /// A `@return T` metódusok.
    template_returns: HashMap<(String, String), generics::TemplateMethod>,
}

/// A többes relációk (`hasMany` …): a property egy kollekció, az eleme a célmodell. A többi ismert fajta egy modellt
/// ad; a `morphTo` célja nem egy osztály.
const MANY_RELATIONS: [&str; 6] = [
    "hasmany",
    "belongstomany",
    "hasmanythrough",
    "morphmany",
    "morphtomany",
    "morphedbymany",
];
const ONE_RELATIONS: [&str; 4] = ["hasone", "belongsto", "hasonethrough", "morphone"];
/// A Laravel alap felhasználó-modelljei, előnyben az első (`config/auth.php` `providers.users.model` alapértéke).
const USER_MODELS: [&str; 2] = ["App\\Models\\User", "App\\User"];

/// A függvényhívásból induló lánc gyökere (`@fn::Ns\f,f`: a jelölt teljes nevek a feloldási sorrendben).
const FUNCTION_ROOT: &str = "@fn";
/// A bejelentkezett felhasználó lánc-kezdetének (`@auth::user`) osztály-része.
fn auth_user_class() -> &'static str {
    AUTH_USER_ROOT
        .split_once("::")
        .map_or(AUTH_USER_ROOT, |(class, _)| class)
}

/// Reláció-láncszem-e (`*név`: többes reláció eleme, `.név`: egy-az-egyhez reláció property-je).
pub(super) fn relation_link(link: &str) -> bool {
    link.starts_with(['*', '.'])
}

/// Reláció-property-ből vagy reláció-closure-ből induló lánc-e (`Ns\Order::.customer>…`, `User::{}>{posts}`): a
/// gyökér osztálya ekkor nem a fogadó típusa.
pub(super) fn relation_rooted(chain: &str) -> bool {
    chain
        .split('>')
        .next()
        .and_then(|root| root.rsplit_once("::"))
        .is_some_and(|(_, link)| relation_link(link))
        || chain
            .split(['>', ':'])
            .any(|link| link.len() > 2 && link.starts_with('{') && link.ends_with('}'))
}

impl ReturnTable {
    /// A fájlok (út, gráf) PHP-metódusaiból; nem PHP fájl kimarad.
    pub(crate) fn build(records: &[(&str, &FileGraph)]) -> Self {
        let mut returns = HashMap::new();
        let mut relations: HashMap<(String, String), (String, bool)> = HashMap::new();
        let mut ambiguous = HashSet::new();
        let mut properties = HashMap::new();
        let mut functions: HashMap<String, Option<String>> = HashMap::new();
        let mut users: Vec<&str> = Vec::new();
        let mut declared = HashMap::new();
        let mut builders: HashMap<String, (String, Vec<String>)> = HashMap::new();
        let known = KnownNames::collect(records);
        for (path, graph) in records {
            if !crate::lang::filetype::is_php_path(path) {
                continue;
            }
            let namespace = graph.namespace.as_deref().unwrap_or("");
            for container in graph.containers.iter().filter(|c| c.kind == "class") {
                let full = qualify(namespace, &container.name);
                if let Some(known) = USER_MODELS.iter().find(|known| full == **known)
                    && !users.contains(known)
                {
                    users.push(*known);
                }
                // `#[UseEloquentBuilder(SongBuilder::class)]`: az osztály sorában álló hivatkozás
                for call in graph.calls.iter().filter(|c| {
                    c.kind == "class_ref"
                        && c.caller.as_deref() == Some("__top__")
                        && c.container.as_deref() == Some(container.name.as_str())
                        && c.line == container.line
                }) {
                    if let Some(builder) = &call.resolved {
                        add_builder(&mut builders, &full, builder);
                    }
                }
            }
            // a reláció-metódus (`return $this->hasMany(OrderItem::class)`): az `orm_relation` hívás és a vele
            // azonos metódusban, azonos soron álló `X::class` hivatkozás (a célmodell)
            for call in graph.calls.iter().filter(|c| c.category == "orm_relation") {
                let (Some(container), Some(caller)) = (&call.container, &call.caller) else {
                    continue;
                };
                let kind = call.target.to_ascii_lowercase();
                let many = MANY_RELATIONS.contains(&kind.as_str());
                if !many && !ONE_RELATIONS.contains(&kind.as_str()) {
                    continue;
                }
                let related = graph.calls.iter().find_map(|other| {
                    (other.kind == "class_ref"
                        && other.line == call.line
                        && other.container == call.container
                        && other.caller == call.caller)
                        .then(|| other.resolved.clone())
                        .flatten()
                });
                if let Some(related) = related {
                    let key = (
                        normalize(&qualify(namespace, plain_name(container))),
                        plain_name(caller).to_ascii_lowercase(),
                    );
                    let related = related.trim_start_matches('\\').to_owned();
                    match relations.get(&key) {
                        Some((known, _)) if *known != related => {
                            ambiguous.insert(key);
                        }
                        Some(_) => {}
                        None => {
                            relations.insert(key, (related, many));
                        }
                    }
                }
            }
            for method in &graph.methods {
                let Some(container) = method.container.as_deref() else {
                    if method.kind.as_deref() == Some("function") {
                        let full = qualify(namespace, &method.name)
                            .trim_start_matches('\\')
                            .to_ascii_lowercase();
                        // `self` / `static` függvényben nem osztály
                        let ret = match method_return(graph, &known, "", false, method) {
                            Some(Ret::Class(class)) if !class.is_empty() => {
                                Some(class.trim_start_matches('\\').to_owned())
                            }
                            _ => None,
                        };
                        functions
                            .entry(full)
                            .and_modify(|known| {
                                if *known != ret {
                                    *known = None;
                                }
                            })
                            .or_insert(ret);
                    }
                    continue;
                };
                let container = plain_name(container);
                let in_trait = graph
                    .containers
                    .iter()
                    .any(|c| c.name == container && c.kind == "trait");
                let owner = qualify(namespace, container);
                let name = plain_name(&method.name);
                declared.insert(
                    (normalize(&owner), name.to_ascii_lowercase()),
                    name.to_owned(),
                );
                if let Some(ret) = method_return(graph, &known, &owner, in_trait, method) {
                    if let Ret::Class(class) = &ret
                        && ["query", "newEloquentBuilder"]
                            .iter()
                            .any(|known| name.eq_ignore_ascii_case(known))
                    {
                        add_builder(&mut builders, &owner, class);
                    }
                    returns
                        .entry((normalize(&owner), name.to_ascii_lowercase()))
                        .or_insert(ret);
                }
            }
            // a property-k (a promotált konstruktor-paraméterek is) natív osztály-típusa
            for property in &graph.properties {
                let (Some(container), Some(raw)) = (&property.container, &property.type_hint)
                else {
                    continue;
                };
                let container = plain_name(container);
                let in_trait = graph
                    .containers
                    .iter()
                    .any(|c| c.name == container && c.kind == "trait");
                let owner = qualify(namespace, container);
                let ty = match class_return(graph, &known, &owner, in_trait, raw) {
                    Some(Ret::Class(class)) => class,
                    // `self` / `static` trait-ben: a használó osztály ismeretlen
                    Some(Ret::This) if !in_trait => owner.clone(),
                    _ => continue,
                };
                properties
                    .entry((
                        normalize(&owner),
                        property.name.trim_start_matches('$').to_owned(),
                    ))
                    .or_insert_with(|| ty.trim_start_matches('\\').to_owned());
            }
        }
        let user_model = USER_MODELS
            .iter()
            .find(|known| users.contains(*known))
            .map(|known| ((*known).to_owned(), users.len() == 1));
        let mut table = Self {
            returns,
            relations,
            ambiguous,
            user_model,
            properties,
            functions,
            declared,
            builders,
            ..Self::default()
        };
        table.collect_generics(records, &known);
        table
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.returns.is_empty()
            && self.relations.is_empty()
            && self.user_model.is_none()
            && self.properties.is_empty()
            && self.functions.is_empty()
            && self.declared.is_empty()
            && self.function_elements.is_empty()
    }

    /// A `class` osztály `name` property-jének deklarált osztály-típusa (örökölt property-é is).
    fn property(&self, hierarchy: &TypeHierarchy, class: &str, name: &str) -> Option<String> {
        let ty = normalize(class);
        self.properties
            .get(&(ty.clone(), name.to_owned()))
            .or_else(|| {
                hierarchy
                    .ancestors(&ty)
                    .into_iter()
                    .find_map(|(ancestor, _)| self.properties.get(&(ancestor, name.to_owned())))
            })
            .cloned()
    }

    /// A `class` modell `name` relációjának célmodellje (örökölt relációé is), ha a reláció többes volta egyezik
    /// (`many`): a többes reláció property-je kollekció, nem modell.
    fn relation(
        &self,
        hierarchy: &TypeHierarchy,
        class: &str,
        name: &str,
        many: bool,
    ) -> Option<String> {
        let ty = normalize(class);
        let name = name.to_ascii_lowercase();
        let (related, is_many) = self
            .relations
            .get(&(ty.clone(), name.clone()))
            .or_else(|| {
                hierarchy
                    .ancestors(&ty)
                    .into_iter()
                    .find_map(|(ancestor, _)| self.relations.get(&(ancestor, name.clone())))
            })?;
        (*is_many == many).then(|| related.clone())
    }

    /// A `name` reláció-metódust deklaráló összes modell célmodelljei (a fogadó ismeretlen, csak a lánc utolsó
    /// reláció-neve látszik: `->contacts()->create()`); `None`, ha nincs ilyen reláció, vagy valamelyik célja feltételes.
    pub(crate) fn relation_targets(&self, name: &str) -> Option<Vec<&str>> {
        let name = name.to_ascii_lowercase();
        if self.ambiguous.iter().any(|(_, method)| *method == name) {
            return None;
        }
        let targets: Vec<&str> = self
            .relations
            .iter()
            .filter(|((_, method), _)| *method == name)
            .map(|(_, (related, _))| related.as_str())
            .collect();
        (!targets.is_empty()).then_some(targets)
    }
    /// A reláció-lekérdezés lánca (`Ns\Account::contacts>orderByName`, `Ns\User::.account>contacts`): az első
    /// reláció-metódus hívásának (`contacts()`, nem a property-je) célmodellje, a hívás után következő láncszemek, és
    /// hogy a cél egyértelmű-e (a reláció-metódusnak egyetlen célmodellje van). Nincs ilyen láncszem, vagy előtte egy
    /// szem ismeretlen: `None`.
    pub(crate) fn relation_query<'c>(
        &self,
        hierarchy: &TypeHierarchy,
        chain: &'c str,
    ) -> Option<(String, Vec<&'c str>, bool)> {
        if self.relations.is_empty() {
            return None;
        }
        // az `X::class` argumentum-jelölők nem láncszemek
        let mut links = chain.split('>').filter(|link| !link.starts_with(ARG_LINK));
        let (root, first) = links.next()?.rsplit_once("::")?;
        let mut class = root.trim_start_matches('\\').to_owned();
        let mut link = first;
        // minden láncszem egyértelmű-e (a felhasználó-modell, a reláció-property-k célmodellje)
        let mut sure = true;
        for _ in 0..MAX_LINKS {
            if !relation_link(link)
                && let Some((related, unique)) = self.relation_call(hierarchy, &class, link)
            {
                return Some((related, links.collect(), sure && unique));
            }
            let (next, unique) = self.step_sure(hierarchy, &class, link)?;
            sure &= unique;
            class = next;
            link = links.next()?;
        }
        None
    }
    /// Reláció-lekérdezésen hívott író metódus (`$account->users()->create()` → `HasMany::create`) célmodellje: a
    /// hatás-nézet ezt írja a reláció-osztály helyett. Bizonytalan vagy más reláción át vezető láncnál `None`.
    pub(crate) fn write_model(
        &self,
        hierarchy: &TypeHierarchy,
        call: &Call,
        target: &str,
    ) -> Option<String> {
        let (class, method) = target.rsplit_once("::")?;
        if !class
            .trim_start_matches('\\')
            .starts_with("Illuminate\\Database\\Eloquent\\Relations\\")
            || !MODEL_WRITERS.contains(&method.to_ascii_lowercase().as_str())
        {
            return None;
        }
        let (model, rest, sure) = self.relation_query(hierarchy, call.deferred_chain()?)?;
        let same_model = rest
            .iter()
            .all(|link| !relation_link(link) && builder_link(&link.to_ascii_lowercase()));
        (sure && same_model).then_some(model)
    }

    /// Egy láncszem (`step`) és hogy egyértelmű-e: a felhasználó-modell és a reláció-property célmodellje lehet
    /// bizonytalan, a visszatérési típus nem.
    fn step_sure(
        &self,
        hierarchy: &TypeHierarchy,
        class: &str,
        method: &str,
    ) -> Option<(String, bool)> {
        if class == auth_user_class() {
            return self.user_model.clone();
        }
        if let Some(name) = method.strip_prefix(OWN_MARK) {
            if self
                .declared(hierarchy, class, name.trim_end_matches(MANY_MARK))
                .is_none()
            {
                return Some((class.to_owned(), true));
            }
            return self.step_sure(hierarchy, class, name);
        }
        if let Some(name) = method.strip_prefix(['*', '.']) {
            let ty = normalize(class);
            let name = name.to_ascii_lowercase();
            let ambiguous = std::iter::once(ty.clone())
                .chain(
                    hierarchy
                        .ancestors(&ty)
                        .into_iter()
                        .map(|(ancestor, _)| ancestor),
                )
                .any(|owner| self.ambiguous.contains(&(owner, name.clone())));
            return Some((self.step(hierarchy, class, method)?, !ambiguous));
        }
        Some((self.step(hierarchy, class, method)?, true))
    }

    /// A `class` modell `name` reláció-metódusának célmodellje (örökölt relációé is), és hogy egyértelmű-e.
    fn relation_call(
        &self,
        hierarchy: &TypeHierarchy,
        class: &str,
        name: &str,
    ) -> Option<(String, bool)> {
        let ty = normalize(class);
        let name = name.to_ascii_lowercase();
        let key = std::iter::once(ty.clone())
            .chain(
                hierarchy
                    .ancestors(&ty)
                    .into_iter()
                    .map(|(ancestor, _)| ancestor),
            )
            .map(|owner| (owner, name.clone()))
            .find(|key| self.relations.contains_key(key))?;
        let (related, _) = self.relations.get(&key)?;
        Some((related.clone(), !self.ambiguous.contains(&key)))
    }

    /// A `class` osztály `method` metódusának visszatérési osztálya (örökölt metódusé is); a `*név` / `.név`
    /// láncszem a `név` reláció célmodellje (`relation_link`).
    fn step(&self, hierarchy: &TypeHierarchy, class: &str, method: &str) -> Option<String> {
        // `@auth::user`: a bejelentkezett felhasználó modellje
        if class == auth_user_class() {
            return self.user_model.as_ref().map(|(model, _)| model.clone());
        }
        if class == FUNCTION_ROOT {
            // az első létező jelölt dönt (a PHP a névtérbelit a globális előtt veszi)
            return method
                .split(',')
                .find_map(|name| self.functions.get(&name.to_ascii_lowercase()))
                .cloned()
                .flatten();
        }
        if let Some(name) = method.strip_prefix('*') {
            return self.relation(hierarchy, class, name, true);
        }
        if let Some(name) = method.strip_prefix('.') {
            // reláció híján a property deklarált típusa (`Effects::$mailer: Mailer`)
            return self
                .relation(hierarchy, class, name, false)
                .or_else(|| self.property(hierarchy, class, name));
        }
        if let Some(found) = self.template_return(hierarchy, class, method, None) {
            return Some(found);
        }
        let ty = normalize(class);
        let name = method.to_ascii_lowercase();
        let found = self.returns.get(&(ty.clone(), name.clone())).or_else(|| {
            hierarchy
                .ancestors(&ty)
                .into_iter()
                .find_map(|(ancestor, _)| self.returns.get(&(ancestor, name.clone())))
        })?;
        Some(match found {
            Ret::This => class.trim_start_matches('\\').to_owned(),
            Ret::Class(class) => class.clone(),
        })
    }

    /// A késleltetett lánc-típussal rendelkező hívás feloldott célja (`App\X::push`); nincs lánc, vagy a lánc
    /// valamelyik szeme ismeretlen / nem osztályt ad: `None`.
    pub(crate) fn chain_target(&self, hierarchy: &TypeHierarchy, call: &Call) -> Option<String> {
        if self.is_empty() || call.resolved.is_some() {
            return None;
        }
        self.walk_chain(hierarchy, call)
    }
}

/// Egy építő-jelölt felvétele a modellhez.
fn add_builder(builders: &mut HashMap<String, (String, Vec<String>)>, model: &str, builder: &str) {
    let entry = builders
        .entry(normalize(model))
        .or_insert_with(|| (model.trim_start_matches('\\').to_owned(), Vec::new()));
    let builder = builder.trim_start_matches('\\').to_owned();
    if !entry.1.contains(&builder) {
        entry.1.push(builder);
    }
}

/// A metódus visszatérése: a natív típus, ennek híján a docblock `@return` típusa.
fn method_return(
    graph: &FileGraph,
    known: &KnownNames,
    owner: &str,
    in_trait: bool,
    method: &Method,
) -> Option<Ret> {
    let doc = method.doc_types.as_deref().and_then(|text| {
        text.split(';')
            .find_map(|part| part.trim().strip_prefix("@return "))
    });
    method
        .return_type
        .as_deref()
        .and_then(|raw| class_return(graph, known, owner, in_trait, raw))
        .or_else(|| doc.and_then(|raw| class_return(graph, known, owner, in_trait, raw)))
}

/// Egy típus-szöveg (`?self`, `static`, `Foo|null`, `\App\Foo`) osztály-visszatérése; beépített / összetett: `None`.
fn class_return(
    graph: &FileGraph,
    known: &KnownNames,
    owner: &str,
    in_trait: bool,
    raw: &str,
) -> Option<Ret> {
    let parts: Vec<&str> = raw
        .split('|')
        .map(|part| part.trim().trim_start_matches('?'))
        .filter(|part| !part.is_empty() && !part.eq_ignore_ascii_case("null"))
        .collect();
    let [only] = parts.as_slice() else {
        return None;
    };
    if only.contains(['<', '[', '&', '(', '{', ' ']) {
        return None;
    }
    if only.eq_ignore_ascii_case("static") || only.eq_ignore_ascii_case("$this") {
        return Some(Ret::This);
    }
    if only.eq_ignore_ascii_case("self") {
        // trait-ben a `self` a használó osztály
        return Some(if in_trait {
            Ret::This
        } else {
            Ret::Class(owner.to_owned())
        });
    }
    let class_like = only
        .chars()
        .next()
        .is_some_and(|c| c.is_uppercase() || c == '\\');
    class_like.then(|| Ret::Class(resolve_type(graph, known, only)))
}

/// A projekt PHP-típusai és névterei (normalizálva): a vezető `\` nélkül tárolt típusnevek feloldásához.
#[derive(Default)]
struct KnownNames {
    types: HashSet<String>,
    /// Minden fájl névtere az összes szülő-névterével együtt.
    namespaces: HashSet<String>,
}

impl KnownNames {
    fn collect(records: &[(&str, &FileGraph)]) -> Self {
        let mut known = Self::default();
        let php = records
            .iter()
            .filter(|(path, _)| crate::lang::filetype::is_php_path(path));
        for (_, graph) in php {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            let mut prefix = normalize(namespace);
            while !prefix.is_empty() {
                let parent = prefix.rfind("::").unwrap_or(0);
                known.namespaces.insert(prefix.clone());
                prefix.truncate(parent);
            }
            for container in &graph.containers {
                known
                    .types
                    .insert(normalize(&qualify(namespace, plain_name(&container.name))));
            }
        }
        known
    }
}

/// Egy típusnév teljes neve. A parser a típus vezető `\`-jét elhagyja, így a több tagú, `use` nélküli név lehet
/// teljes (`\App\Models\X`) vagy a névtérhez képest relatív (`Sub\X`): a projektben létező osztály dönt; ha
/// mindkettő vagy egyik sem létezik, akkor relatív, ha az első tag a névtér meglévő al-névtere.
fn resolve_type(graph: &FileGraph, known: &KnownNames, raw: &str) -> String {
    let relative = resolve(graph, raw);
    let Some((head, _)) = raw.split_once('\\') else {
        return relative;
    };
    if head.is_empty() || graph.imports.get(head).is_some() {
        return relative;
    }
    let is_relative = match (
        known.types.contains(&normalize(&relative)),
        known.types.contains(&normalize(raw)),
    ) {
        (true, false) => true,
        (false, true) => false,
        _ => {
            let namespace = graph.namespace.as_deref().unwrap_or("");
            known
                .namespaces
                .contains(&normalize(&qualify(namespace, head)))
        }
    };
    if is_relative {
        relative
    } else {
        raw.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Container, FileGraphBuilder};

    fn container(name: &str, extends: Option<&str>) -> Container {
        Container {
            kind: "class".to_owned(),
            name: name.to_owned(),
            line: 1,
            end_line: 50,
            is_abstract: None,
            is_final: None,
            extends: extends.map(|e| vec![e.to_owned()]),
            implements: None,
            traits: None,
            doc: None,
        }
    }

    fn method(class: &str, name: &str, ret: Option<&str>, doc: Option<&str>) -> Method {
        Method {
            container: Some(class.to_owned()),
            name: name.to_owned(),
            line: 3,
            end_line: Some(4),
            visibility: Some("public".to_owned()),
            is_static: false,
            is_abstract: false,
            kind: None,
            params: Vec::new(),
            return_type: ret.map(str::to_owned),
            doc_types: doc.map(str::to_owned),
            doc: None,
            body: None,
        }
    }

    fn file(
        path: &str,
        namespace: &str,
        class: Container,
        methods: Vec<Method>,
        imports: &[(&str, &str)],
    ) -> (String, FileGraph) {
        let mut builder = FileGraphBuilder::new(path);
        builder.namespace_if_unset(Some(namespace.to_owned()));
        for (alias, full) in imports {
            builder.import((*alias).to_owned(), (*full).to_owned());
        }
        builder.container(class);
        for m in methods {
            builder.method(m);
        }
        (path.to_owned(), builder.build())
    }

    fn chain_call(chain: &str, target: &str) -> Call {
        let mut call = Call::new("method_call", target, "external_call");
        call.on = Some(Call::chain_on(chain));
        call
    }

    fn table(files: &[(String, FileGraph)]) -> (ReturnTable, TypeHierarchy) {
        let records: Vec<(&str, &FileGraph)> = files.iter().map(|(p, g)| (p.as_str(), g)).collect();
        (
            ReturnTable::build(&records),
            TypeHierarchy::from_graphs(files.iter().map(|(_, g)| g)),
        )
    }

    /// Egy modell a relációival: (metódus, fajta, célmodell teljes neve).
    fn model(name: &str, relations: &[(&str, &str, &str)]) -> (String, FileGraph) {
        let path = format!("/p/app/Models/{name}.php");
        let mut builder = FileGraphBuilder::new(&path);
        builder.namespace_if_unset(Some("App\\Models".to_owned()));
        builder.container(container(name, None));
        for (at, (relation, kind, related)) in relations.iter().enumerate() {
            let line = 10 + at as u32;
            let within = |call: Call| {
                call.at(line)
                    .within(Some(name.to_owned()), Some((*relation).to_owned()))
            };
            builder.method(method(name, relation, None, None));
            builder.call(within(Call::new("method_call", *kind, "orm_relation")));
            builder.call(within(
                Call::new("class_ref", "X", "model_use").resolved(Some((*related).to_owned())),
            ));
        }
        (path, builder.build())
    }

    #[test]
    fn a_relation_property_chain_resolves_through_the_related_models() {
        let order = model(
            "Order",
            &[
                ("orderItems", "hasMany", "App\\Models\\OrderItem"),
                ("customer", "belongsTo", "App\\Models\\Customer"),
            ],
        );
        let item = model(
            "OrderItem",
            &[("product", "belongsTo", "App\\Models\\Product")],
        );
        let (returns, hierarchy) = table(&[order, item]);
        let target =
            |chain: &str| returns.chain_target(&hierarchy, &chain_call(chain, "isInStock"));
        // `foreach ($order->orderItems as $item) $item->product->isInStock()`
        assert_eq!(
            target("App\\Models\\Order::*orderItems>.product").as_deref(),
            Some("App\\Models\\Product::isInStock")
        );
        assert_eq!(
            target("App\\Models\\Order::.customer").as_deref(),
            Some("App\\Models\\Customer::isInStock")
        );
        // a többes reláció property-je kollekció (nem modell), az egyes reláció nem bejárható; nem reláció: semmi
        assert_eq!(target("App\\Models\\Order::.orderItems"), None);
        assert_eq!(target("App\\Models\\Order::*customer"), None);
        assert_eq!(target("App\\Models\\Order::.note"), None);
        assert!(relation_rooted("App\\Models\\Order::.customer>x"));
        assert!(!relation_rooted("App\\Models\\Order::query>x"));
    }

    #[test]
    fn a_relation_query_from_the_logged_in_user_reaches_the_related_model() {
        let user = model("User", &[("account", "belongsTo", "App\\Models\\Account")]);
        let account = model(
            "Account",
            &[("contacts", "hasMany", "App\\Models\\Contact")],
        );
        let (returns, hierarchy) = table(&[user, account]);
        // `Auth::user()->account->contacts()->with('o')->filter()`
        let chain = format!("{AUTH_USER_ROOT}>.account>contacts>with");
        assert_eq!(
            returns.relation_query(&hierarchy, &chain),
            Some(("App\\Models\\Contact".to_owned(), vec!["with"], true))
        );
        // `Auth::user()->account->label()`: a felhasználó-modellen át a reláció célja
        assert_eq!(
            returns
                .chain_target(
                    &hierarchy,
                    &chain_call(&format!("{AUTH_USER_ROOT}>.account"), "label")
                )
                .as_deref(),
            Some("App\\Models\\Account::label")
        );
    }

    #[test]
    fn a_fluent_chain_resolves_through_self_and_static_returns() {
        let x = file(
            "/p/app/X.php",
            "App\\Support",
            container("X", None),
            vec![
                method("X", "make", Some("self"), None),
                method("X", "id", Some("static"), None),
                method("X", "ga", None, Some("@return $this")),
                method("X", "push", Some("void"), None),
            ],
            &[],
        );
        let (returns, hierarchy) = table(&[x]);
        let call = chain_call("App\\Support\\X::make>id>ga", "push");
        assert_eq!(
            returns.chain_target(&hierarchy, &call).as_deref(),
            Some("App\\Support\\X::push")
        );
        // egy ismeretlen szem: nincs feloldás
        let unknown = chain_call("App\\Support\\X::make>nothing", "push");
        assert_eq!(returns.chain_target(&hierarchy, &unknown), None);
    }

    #[test]
    fn a_class_return_is_resolved_with_the_imports_of_the_declaring_file() {
        let x = file(
            "/p/app/X.php",
            "App\\Support",
            container("X", None),
            vec![method("X", "make", Some("?Builder"), None)],
            &[("Builder", "App\\Other\\Builder")],
        );
        let b = file(
            "/p/app/Other/Builder.php",
            "App\\Other",
            container("Builder", None),
            vec![method("Builder", "build", Some("static"), None)],
            &[],
        );
        let (returns, hierarchy) = table(&[x, b]);
        let call = chain_call("App\\Support\\X::make>build", "go");
        assert_eq!(
            returns.chain_target(&hierarchy, &call).as_deref(),
            Some("App\\Other\\Builder::go")
        );
    }

    #[test]
    fn an_inherited_static_return_is_the_receiver_class() {
        let base = file(
            "/p/app/Base.php",
            "App",
            container("Base", None),
            vec![method("Base", "make", Some("static"), None)],
            &[],
        );
        let child = file(
            "/p/app/Child.php",
            "App",
            container("Child", Some("App\\Base")),
            vec![method("Child", "push", None, None)],
            &[],
        );
        let (returns, hierarchy) = table(&[base, child]);
        let call = chain_call("App\\Child::make", "push");
        assert_eq!(
            returns.chain_target(&hierarchy, &call).as_deref(),
            Some("App\\Child::push")
        );
    }

    fn typed_property(class: &str, name: &str, ty: Option<&str>) -> crate::model::Property {
        crate::model::Property {
            container: Some(class.to_owned()),
            name: name.to_owned(),
            line: 5,
            type_hint: ty.map(str::to_owned),
            visibility: "public".to_owned(),
            is_static: false,
            readonly: true,
            doc: None,
            default: None,
            js: false,
        }
    }

    /// Egy osztály property-kkel: (név, natív típus), a `uses` importokkal.
    fn holder(
        name: &str,
        props: &[(&str, Option<&str>)],
        uses: &[(&str, &str)],
    ) -> (String, FileGraph) {
        let path = format!("/p/src/{name}.php");
        let mut builder = FileGraphBuilder::new(&path);
        builder.namespace_if_unset(Some("App".to_owned()));
        for (alias, full) in uses {
            builder.import((*alias).to_owned(), (*full).to_owned());
        }
        builder.container(container(name, None));
        for (prop, ty) in props {
            builder.property(typed_property(name, prop, *ty));
        }
        (path, builder.build())
    }

    #[test]
    fn a_typed_property_link_resolves_to_the_declared_class_in_another_file() {
        // `$this->effects->mailer->send()`: `Effects::$mailer: Mailer` (másik fájl, másik névtér)
        let effects = holder(
            "Effects",
            &[("mailer", Some("?Mailer")), ("count", Some("int"))],
            &[("Mailer", "Infra\\Mail\\Mailer")],
        );
        let deps = holder("Deps", &[("effects", Some("\\App\\Effects"))], &[]);
        let (returns, hierarchy) = table(&[effects, deps]);
        let call = chain_call("App\\Effects::.mailer", "send");
        assert_eq!(
            returns.chain_target(&hierarchy, &call).as_deref(),
            Some("Infra\\Mail\\Mailer::send")
        );
        // két property-szem: `$this->deps->effects->mailer->send()`
        let call = chain_call("App\\Deps::.effects>.mailer", "send");
        assert_eq!(
            returns.chain_target(&hierarchy, &call).as_deref(),
            Some("Infra\\Mail\\Mailer::send")
        );
        // beépített típusú / ismeretlen property: nincs cél
        for chain in ["App\\Effects::.count", "App\\Effects::.missing"] {
            assert_eq!(
                returns.chain_target(&hierarchy, &chain_call(chain, "go")),
                None,
                "{chain}"
            );
        }
    }

    #[test]
    fn a_relation_wins_over_a_property_type_and_inherited_properties_count() {
        let order = model(
            "Order",
            &[("customer", "belongsTo", "App\\Models\\Customer")],
        );
        let (path, mut graph) = order;
        graph
            .properties
            .push(typed_property("Order", "customer", Some("Other")));
        let base = holder("Base", &[("mailer", Some("Mailer"))], &[]);
        let child = file(
            "/p/src/Child.php",
            "App",
            container("Child", Some("App\\Base")),
            vec![],
            &[],
        );
        let (returns, hierarchy) = table(&[(path, graph), base, child]);
        assert_eq!(
            returns
                .chain_target(
                    &hierarchy,
                    &chain_call("App\\Models\\Order::.customer", "go")
                )
                .as_deref(),
            Some("App\\Models\\Customer::go")
        );
        assert_eq!(
            returns
                .chain_target(&hierarchy, &chain_call("App\\Child::.mailer", "send"))
                .as_deref(),
            Some("App\\Mailer::send")
        );
    }

    #[test]
    fn builtin_and_generic_returns_are_not_classes() {
        let x = file(
            "/p/app/X.php",
            "App",
            container("X", None),
            vec![
                method("X", "a", Some("int"), None),
                method("X", "b", Some("array"), Some("@return Foo[]")),
                method("X", "c", None, Some("@return Collection<int, Foo>")),
                method("X", "d", Some("A|B"), None),
            ],
            &[],
        );
        let (returns, hierarchy) = table(&[x]);
        for name in ["a", "b", "c", "d"] {
            let call = chain_call(&format!("App\\X::{name}"), "go");
            assert_eq!(returns.chain_target(&hierarchy, &call), None, "{name}");
        }
    }

    #[test]
    fn a_declared_type_without_its_leading_backslash_still_finds_the_class() {
        let class = |namespace: &str, name: &str| {
            let path = format!("/p/{}/{name}.php", namespace.replace('\\', "/"));
            file(&path, namespace, container(name, None), vec![], &[])
        };
        // a parser a vezető `\`-t elhagyja: `\App\Models\Playlist` → `App\Models\Playlist`
        let builder = file(
            "/p/app/Builders/B.php",
            "App\\Builders",
            container("B", None),
            vec![
                method("B", "full", Some("App\\Models\\Playlist"), None),
                method("B", "doc", None, Some("@return App\\Models\\Playlist")),
                method("B", "relative", Some("Sub\\Thing"), None),
                method("B", "aliased", Some("M\\Playlist"), None),
                method("B", "imported", Some("Song"), None),
                method("B", "local", Some("Local"), None),
                method("B", "vendor", Some("Illuminate\\Support\\Fluent"), None),
                method("B", "unindexed", Some("Sub\\Missing"), None),
            ],
            &[("M", "App\\Models"), ("Song", "App\\Models\\Song")],
        );
        let (path, mut graph) = builder;
        graph.properties.push(typed_property(
            "B",
            "playlist",
            Some("App\\Models\\Playlist"),
        ));
        let mut make = method("B", "make", Some("App\\Models\\Playlist"), None);
        make.container = None;
        make.kind = Some("function".to_owned());
        graph.methods.push(make);
        let (returns, hierarchy) = table(&[
            (path, graph),
            class("App\\Models", "Playlist"),
            class("App\\Builders\\Sub", "Thing"),
        ]);
        let target = |chain: &str| returns.chain_target(&hierarchy, &chain_call(chain, "go"));
        for (link, class) in [
            ("full", "App\\Models\\Playlist"),
            ("doc", "App\\Models\\Playlist"),
            (".playlist", "App\\Models\\Playlist"),
            ("relative", "App\\Builders\\Sub\\Thing"),
            ("aliased", "App\\Models\\Playlist"),
            ("imported", "App\\Models\\Song"),
            ("local", "App\\Builders\\Local"),
            ("vendor", "Illuminate\\Support\\Fluent"),
            ("unindexed", "App\\Builders\\Sub\\Missing"),
        ] {
            assert_eq!(
                target(&format!("App\\Builders\\B::{link}")),
                Some(format!("{class}::go")),
                "{link}"
            );
        }
        assert_eq!(
            target("@fn::App\\Builders\\make").as_deref(),
            Some("App\\Models\\Playlist::go")
        );
    }
}
