//! Generics-lite (3. fázis): osztály-sablonok (`@template T` + `@extends Base<X>` → a `@return T` metódus a kötött
//! osztályt adja) és a kollekciók elem-osztálya (`Collection<int, X>`, `X[]`) a késleltetett láncban. Ami nem
//! bizonyított (kötetlen, nem projekt-osztály, kétféleképp kötött, a natív típusnak nem altípusa), az marad, ahogy volt.

use std::collections::HashSet;

use super::eloquent::{At, MODEL_BASES};
use super::{
    FUNCTION_ROOT, KnownNames, MAX_LINKS, Ret, ReturnTable, auth_user_class, class_return,
    relation_link, resolve_type,
};
use crate::index::anchor::plain_name;
use crate::index::hierarchy::{TypeHierarchy, normalize};
use crate::index::wiring::qualify;
use crate::lang::php::analysis::docblock::{class_type, iterable_element};
use crate::lang::php::eloquent::{
    ARG_LINK, ELEMENT_LINK, MANY_MARK, OWN_MARK, element_returning, keeps_elements,
};
use crate::model::{Call, FileGraph, GenericMeta, Method};

/// Egy metódus: (osztály, metódusnév).
type MethodKey = (String, String);
/// Egy közvetlen szülő és a neki adott sablon-argumentumok.
pub(super) type ParentArgs = (String, Vec<Option<TypeRef>>);

/// Egy docblock-típus a generikus táblákban: konkrét projekt-osztály, vagy a deklaráló osztály sablonja.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TypeRef {
    Class(String),
    Template(String),
}

/// Egy `@return T` metódus: a sablon, a natív típus (ha osztály), és a `class-string<T>` paraméter helye.
#[derive(Debug, Clone)]
pub(super) struct TemplateMethod {
    template: String,
    native: Option<String>,
    class_param: Option<u32>,
}

/// A lánc egy pontján ismert érték: az objektum (ha ismert), és ha kollekció, az elem osztálya (`true`: docblock
/// deklarálta — csak ilyennél ad a `first()` / `last()` típust).
struct Value {
    at: Option<At>,
    element: Option<(String, bool)>,
}

impl Value {
    fn class(class: String) -> Self {
        Self {
            at: Some(At::Class(class)),
            element: None,
        }
    }
}

/// A kollekciót adó Eloquent-lekérdezések (kisbetűvel).
fn fetches(lower: &str) -> bool {
    matches!(
        lower,
        "get"
            | "all"
            | "findmany"
            | "createmany"
            | "cursor"
            | "lazy"
            | "lazybyid"
            | "paginate"
            | "simplepaginate"
            | "cursorpaginate"
    )
}

/// Az egyetlen közös érték; üres sorozatnál vagy eltérésnél `None`.
fn same(mut values: impl Iterator<Item = Option<String>>) -> Option<String> {
    let first = values.next()??;
    values
        .all(|value| value.as_deref() == Some(first.as_str()))
        .then_some(first)
}

/// A docblock-típusnév projekt-osztályként vagy a deklaráló osztály sablonjaként.
fn type_ref(
    graph: &FileGraph,
    known: &KnownNames,
    templates: &[String],
    name: &str,
) -> Option<TypeRef> {
    if templates.iter().any(|t| t == name) {
        return Some(TypeRef::Template(name.to_owned()));
    }
    let full = resolve_type(graph, known, &class_type(name)?);
    known
        .types
        .contains(&normalize(&full))
        .then(|| TypeRef::Class(full.trim_start_matches('\\').to_owned()))
}

/// A metódus docblockjának `@return` típusa (a `doc_types`-ból).
fn doc_return(method: &Method) -> Option<&str> {
    method
        .doc_types
        .as_deref()?
        .split(';')
        .find_map(|part| part.trim().strip_prefix("@return "))
}

impl ReturnTable {
    /// A generikus táblák: a sablonok, a szülőknek adott argumentumok, a `@return T` metódusok és az elem-típusok.
    pub(super) fn collect_generics(&mut self, records: &[(&str, &FileGraph)], known: &KnownNames) {
        for (path, graph) in records {
            if !path.ends_with(".php") {
                continue;
            }
            let namespace = graph.namespace.as_deref().unwrap_or("");
            for container in &graph.containers {
                let key = normalize(&qualify(namespace, plain_name(&container.name)));
                let meta = graph
                    .generics
                    .iter()
                    .find(|m| m.container == container.name);
                if container.kind == "interface" {
                    self.interfaces.insert(key.clone());
                }
                for method in meta.iter().flat_map(|m| &m.documented) {
                    self.documented
                        .insert((key.clone(), method.to_ascii_lowercase()));
                }
                let templates = meta.map(|m| m.templates.as_slice()).unwrap_or_default();
                if !templates.is_empty() {
                    self.templates.insert(key.clone(), templates.to_vec());
                }
                let parents = [&container.extends, &container.implements, &container.traits];
                for parent in parents.into_iter().flatten().flatten() {
                    let parent = normalize(parent);
                    let args = Self::bound_args(graph, known, meta, &parent);
                    self.parents
                        .entry(key.clone())
                        .or_default()
                        .push((parent, args));
                }
            }
            for method in &graph.methods {
                self.collect_method_generics(graph, known, method);
            }
        }
    }

    /// A `parent`-nek a docblockban adott argumentumok (`None`: nem projekt-osztály / unió / skalár).
    fn bound_args(
        graph: &FileGraph,
        known: &KnownNames,
        meta: Option<&GenericMeta>,
        parent: &str,
    ) -> Vec<Option<TypeRef>> {
        let Some(meta) = meta else {
            return Vec::new();
        };
        let mut found = meta
            .bindings
            .iter()
            .filter(|(head, _)| normalize(&resolve_type(graph, known, head)) == parent)
            .map(|(_, args)| {
                args.iter()
                    .map(|arg| {
                        if arg.contains(['|', '?']) {
                            return None;
                        }
                        type_ref(graph, known, &meta.templates, arg)
                    })
                    .collect::<Vec<_>>()
            });
        let Some(first) = found.next() else {
            return Vec::new();
        };
        // kétszer, eltérően kötve: kötetlen
        if found.all(|other| other == first) {
            first
        } else {
            Vec::new()
        }
    }

    fn collect_method_generics(&mut self, graph: &FileGraph, known: &KnownNames, method: &Method) {
        let namespace = graph.namespace.as_deref().unwrap_or("");
        let element = doc_return(method).and_then(iterable_element);
        let Some(container) = method.container.as_deref() else {
            if method.kind.as_deref() != Some("function") {
                return;
            }
            let full = qualify(namespace, &method.name)
                .trim_start_matches('\\')
                .to_ascii_lowercase();
            let element = element.and_then(|name| match type_ref(graph, known, &[], &name) {
                Some(TypeRef::Class(class)) => Some(class),
                _ => None,
            });
            self.function_elements
                .entry(full)
                .and_modify(|old| {
                    if *old != element {
                        *old = None;
                    }
                })
                .or_insert(element);
            return;
        };
        let container = plain_name(container);
        let owner = qualify(namespace, container);
        let name = plain_name(&method.name);
        let key = (normalize(&owner), name.to_ascii_lowercase());
        let templates = self.templates.get(&key.0).map_or(&[][..], Vec::as_slice);
        if let Some(found) = element.and_then(|e| type_ref(graph, known, templates, &e)) {
            self.elements.entry(key.clone()).or_insert(found);
        }
        let Some(entry) = graph
            .generics
            .iter()
            .filter(|m| m.container == container)
            .flat_map(|m| &m.returns)
            .find(|r| r.method == name)
        else {
            return;
        };
        let native = match method.return_type.as_deref() {
            None => None,
            Some(raw)
                if raw.eq_ignore_ascii_case("mixed") || raw.eq_ignore_ascii_case("object") =>
            {
                None
            }
            Some(raw) => match class_return(graph, known, &owner, false, raw) {
                Some(Ret::Class(class)) => Some(class),
                // tömb, skalár, `static`: a docblock nem írhatja felül
                _ => return,
            },
        };
        self.template_returns.entry(key).or_insert(TemplateMethod {
            template: entry.template.clone(),
            native,
            class_param: entry.class_param,
        });
    }

    /// A `name` metódust deklaráló legközelebbi típus (a `class` vagy őse); osztály / trait az interfész előtt.
    fn declaring(&self, hierarchy: &TypeHierarchy, class: &str, name: &str) -> Option<String> {
        let ty = normalize(class);
        let name = name.to_ascii_lowercase();
        let owners: Vec<String> = std::iter::once(ty.clone())
            .chain(hierarchy.ancestors(&ty).into_iter().map(|(a, _)| a))
            .filter(|owner| self.declared.contains_key(&(owner.clone(), name.clone())))
            .collect();
        owners
            .iter()
            .find(|owner| !self.interfaces.contains(*owner))
            .or_else(|| owners.first())
            .cloned()
    }

    /// Hol van a metódus generikus adata (`has`): a deklaráló típusnál, ennek híján (ha nincs saját `@return`-je, pl.
    /// `@inheritDoc`) az őseinél / interfészeinél. Visszaadja a deklaráló kulcsot és a forrás-kulcsokat.
    fn generic_sources(
        &self,
        hierarchy: &TypeHierarchy,
        class: &str,
        method: &str,
        has: impl Fn(&(String, String)) -> bool,
    ) -> Option<(MethodKey, Vec<MethodKey>)> {
        let owner = self.declaring(hierarchy, class, method)?;
        let key = (owner, method.to_ascii_lowercase());
        if has(&key) {
            return Some((key.clone(), vec![key]));
        }
        if self.documented.contains(&key) {
            return None;
        }
        let sources = hierarchy
            .ancestors(&key.0)
            .into_iter()
            .map(|(ancestor, _)| (ancestor, key.1.clone()))
            .filter(&has)
            .collect();
        Some((key, sources))
    }

    /// Mit ad az `owner` `template` sablonja a `class` szemszögéből: a külső `None`: nem őse; a belső `None`: kötetlen.
    fn template_value(
        &self,
        class: &str,
        owner: &str,
        template: &str,
        depth: usize,
        seen: &mut HashSet<String>,
    ) -> Option<Option<TypeRef>> {
        if class == owner {
            return Some(Some(TypeRef::Template(template.to_owned())));
        }
        if depth >= MAX_LINKS || !seen.insert(class.to_owned()) {
            return None;
        }
        let mut found: Option<Option<TypeRef>> = None;
        for (parent, args) in self.parents.get(class).into_iter().flatten() {
            let Some(value) = self.template_value(parent, owner, template, depth + 1, seen) else {
                continue;
            };
            let value = match value {
                Some(TypeRef::Template(name)) => self
                    .templates
                    .get(parent)
                    .and_then(|names| names.iter().position(|n| *n == name))
                    .and_then(|at| args.get(at).cloned().flatten()),
                other => other,
            };
            match &found {
                None => found = Some(value),
                Some(old) if *old != value => found = Some(None),
                Some(_) => {}
            }
        }
        seen.remove(class);
        found
    }

    /// Az `owner` sablonjához a `class`-ban kötött konkrét osztály.
    fn bound(&self, class: &str, owner: &str, template: &str) -> Option<String> {
        let ty = normalize(class);
        match self.template_value(&ty, owner, template, 0, &mut HashSet::new())?? {
            TypeRef::Class(found) => Some(found),
            TypeRef::Template(_) => None,
        }
    }

    /// A docblock csak szűkíthet: a talált osztály a natív típus (vagy altípusa).
    fn narrows(hierarchy: &TypeHierarchy, found: &str, native: Option<&str>) -> bool {
        let Some(native) = native else {
            return true;
        };
        let (found, native) = (normalize(found), normalize(native));
        found == native
            || hierarchy
                .ancestors(&found)
                .iter()
                .any(|(ancestor, _)| *ancestor == native)
            || (native == MODEL_BASES[0] && Self::has_ancestor(hierarchy, &found, &MODEL_BASES))
    }

    /// A `class` `method` metódusának `@return T` szerinti osztálya (`args`: a lánc `X::class` argumentumai).
    pub(super) fn template_return(
        &self,
        hierarchy: &TypeHierarchy,
        class: &str,
        method: &str,
        args: Option<&str>,
    ) -> Option<String> {
        if self.template_returns.is_empty() {
            return None;
        }
        let (own, sources) = self.generic_sources(hierarchy, class, method, |key| {
            self.template_returns.contains_key(key)
        })?;
        // az örököltnél a felülíró metódus natív típusa a szigorúbb korlát
        let own_native = match self.returns.get(&own) {
            Some(Ret::Class(native)) => Some(native.as_str()),
            _ => None,
        };
        same(sources.iter().map(|source| {
            let entry = self.template_returns.get(source)?;
            let found = match entry.class_param {
                Some(position) => args?
                    .trim_start_matches(ARG_LINK)
                    .split(',')
                    .filter_map(|arg| arg.split_once('='))
                    .find(|(at, _)| at.parse() == Ok(position))
                    .map(|(_, class)| class.to_owned())?,
                None => self.bound(class, &source.0, &entry.template)?,
            };
            let native = own_native.or(entry.native.as_deref());
            Self::narrows(hierarchy, &found, native).then_some(found)
        }))
    }

    /// A deklarált metódus docblockjának elem-osztálya.
    fn declared_element(
        &self,
        hierarchy: &TypeHierarchy,
        class: &str,
        method: &str,
    ) -> Option<String> {
        let (_, sources) = self.generic_sources(hierarchy, class, method, |key| {
            self.elements.contains_key(key)
        })?;
        same(
            sources
                .iter()
                .map(|source| match self.elements.get(source)? {
                    TypeRef::Class(found) => Some(found.clone()),
                    TypeRef::Template(template) => self.bound(class, &source.0, template),
                }),
        )
    }

    /// Kollekciót ad-e a `name` láncszem az `at` értéken, és mi az eleme.
    fn element_of(
        &self,
        hierarchy: &TypeHierarchy,
        at: &At,
        name: &str,
        marked: bool,
    ) -> Option<(String, bool)> {
        let lower = name.to_ascii_lowercase();
        match at {
            At::Class(class) => {
                if let Some(relation) = name.strip_prefix('.') {
                    return self
                        .relation(hierarchy, class, relation, true)
                        .map(|related| (related, false));
                }
                if self.declared(hierarchy, class, name).is_some() {
                    return self
                        .declared_element(hierarchy, class, name)
                        .map(|found| (found, true));
                }
                (fetches(&lower) && Self::has_ancestor(hierarchy, class, &MODEL_BASES))
                    .then(|| (class.clone(), false))
            }
            At::Query { model, builder, .. } => {
                if let Some(own) = builder
                    && self.declared(hierarchy, own, name).is_some()
                {
                    return self
                        .declared_element(hierarchy, own, name)
                        .map(|found| (found, true));
                }
                fetches(&lower).then(|| (model.clone(), false))
            }
            At::Factory(model, counted) => (lower == "createmany"
                || (lower == "create" && (*counted || marked)))
                .then(|| (model.clone(), false)),
        }
    }

    /// Egy láncszem; `None`: innen nincs se típus, se elem-típus.
    fn hop(
        &self,
        hierarchy: &TypeHierarchy,
        value: Value,
        link: &str,
        args: Option<&str>,
    ) -> Option<Value> {
        let Value { at, element } = value;
        // `!név`: a projektben nem deklarált láncszem az osztályt tartja meg (a frontend tábla-típusa)
        let link = match link.strip_prefix(OWN_MARK) {
            Some(name) => {
                if let Some(At::Class(class)) = &at
                    && self
                        .declared(hierarchy, class, name.trim_end_matches(MANY_MARK))
                        .is_none()
                {
                    return Some(Value { at, element });
                }
                name
            }
            None => link,
        };
        // `{}` / `{rel}`: egy builder-closure paraméterének építője (`calls/builders.rs`)
        if let Some(relation) = link.strip_prefix('{').and_then(|l| l.strip_suffix('}')) {
            let at = self.closure_builder(hierarchy, at?, relation)?;
            return Some(Value {
                at: Some(at),
                element: None,
            });
        }
        if link == ELEMENT_LINK {
            return element.map(|(class, _)| Value::class(class));
        }
        let (name, marked) = match link.strip_suffix(MANY_MARK) {
            Some(name) => (name, true),
            None => (link, false),
        };
        let lower = name.to_ascii_lowercase();
        let declared = !relation_link(name)
            && match &at {
                Some(At::Class(class)) => self.declared(hierarchy, class, name).is_some(),
                Some(At::Query {
                    builder: Some(own), ..
                }) => self.declared(hierarchy, own, name).is_some(),
                _ => false,
            };
        if !marked
            && !declared
            && element_returning(&lower)
            && let Some((class, true)) = &element
        {
            return Some(Value::class(class.clone()));
        }
        let mut next_element = at
            .as_ref()
            .and_then(|at| self.element_of(hierarchy, at, name, marked));
        if next_element.is_none() && !declared && keeps_elements(&lower) {
            next_element = element;
        }
        let at = at.and_then(|at| {
            if let At::Class(class) = &at
                && args.is_some()
                && let Some(found) = self.template_return(hierarchy, class, name, args)
            {
                return Some(At::Class(found));
            }
            self.advance(hierarchy, at, link)
        });
        (at.is_some() || next_element.is_some()).then_some(Value {
            at,
            element: next_element,
        })
    }

    /// A késleltetett lánc végigjárása: a hívás célja (`App\X::push`), vagy `None`.
    pub(super) fn walk_chain(&self, hierarchy: &TypeHierarchy, call: &Call) -> Option<String> {
        let mut links = call.deferred_chain()?.split('>').peekable();
        let (class, method) = links.next()?.rsplit_once("::")?;
        let args = links.next_if(|link| link.starts_with(ARG_LINK));
        // a felhasználó-modell és a függvény-gyökér saját feloldása; a többi gyökér a statikus hívás osztálya
        let mut value = if class == auth_user_class() {
            Value::class(self.step(hierarchy, class, method)?)
        } else if class == FUNCTION_ROOT {
            let at = self.step(hierarchy, class, method).map(At::Class);
            let element = method
                .split(',')
                .find_map(|name| self.function_elements.get(&name.to_ascii_lowercase()))
                .cloned()
                .flatten()
                .map(|found| (found, true));
            if at.is_none() && element.is_none() {
                return None;
            }
            Value { at, element }
        } else {
            self.hop(hierarchy, Value::class(class.to_owned()), method, args)?
        };
        let mut count = 1;
        while let Some(link) = links.next() {
            let args = links.next_if(|link| link.starts_with(ARG_LINK));
            count += 1;
            if count > MAX_LINKS {
                return None;
            }
            value = self.hop(hierarchy, value, link, args)?;
        }
        self.target(hierarchy, value.at?, &call.target)
    }
}

#[cfg(test)]
mod tests;
