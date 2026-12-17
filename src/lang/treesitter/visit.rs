//! Közös visitor-segédek a tree-sitter alapú nyelvekhez (Go, Python): a hívott kifejezés felbontása
//! (`Callee`), az `a.b.c` út / lánc-gyökér a nyelv node-neveivel paraméterezve, az argumentumok,
//! a `__module__` pszeudo-metódus és a string-literál felvétele.

use tree_sitter::Node;

use super::{end_line, line, named_children};
use crate::core::text::flat_clip as clip;
use crate::model::{FileGraphBuilder, Method, StringLit};

/// Node-szöveg lekérése (a visitor `text`-je).
pub(crate) type TextFn<'a, 'f> = dyn Fn(Node<'_>) -> &'a str + 'f;

/// A hívott kifejezés felbontása.
pub(crate) struct Callee<'t> {
    pub(crate) name_node: Node<'t>,
    pub(crate) name: String,
    pub(crate) member: bool,
    /// A fogadó pontozott útja, ha csak azonosítókból áll (`r.repo`, `http`).
    pub(crate) path: Option<String>,
    /// A lánc bal szélső azonosítója.
    pub(crate) root: Option<String>,
    /// A fogadó maga is hívás (`a().b()`).
    pub(crate) chained: bool,
}

/// A nyelv node-nevei az `a.b.c` út és a lánc-gyökér felbontásához.
pub(crate) struct ChainKinds {
    /// Önálló azonosító node.
    pub(crate) ident: &'static str,
    /// Tagelérés node (`selector_expression` / `attribute`): ebből épül az út.
    pub(crate) member: &'static str,
    /// A tagelérés fogadó-mezője (`operand` / `object`).
    pub(crate) object: &'static str,
    /// A tagelérés név-mezője (`field` / `attribute`).
    pub(crate) field: &'static str,
    /// A lánc-gyökér keresésekor a fogadóba lépő node-ok (a tagelérés is).
    pub(crate) through: &'static [&'static str],
    /// Hívás node (a `function` mezőjén át lépünk tovább).
    pub(crate) call: &'static str,
    /// Zárójeles kifejezés node, ha a nyelvben a gyökér-keresés belép (az első névvel ellátott gyerekbe).
    pub(crate) paren: Option<&'static str>,
}

/// `a.b.c` alakú út (csak azonosítók).
pub(crate) fn path_of(k: &ChainKinds, text: &TextFn<'_, '_>, node: Node<'_>) -> Option<String> {
    let kind = node.kind();
    if kind == k.ident {
        Some(text(node).to_string())
    } else if kind == k.member {
        let object = path_of(k, text, node.child_by_field_name(k.object)?)?;
        let field = node.child_by_field_name(k.field)?;
        Some(format!("{object}.{}", text(field)))
    } else {
        None
    }
}

/// A lánc bal szélső azonosítója, és hogy hívás(oka)n át értük-e el.
pub(crate) fn root_of(
    k: &ChainKinds,
    text: &TextFn<'_, '_>,
    node: Node<'_>,
) -> (Option<String>, bool) {
    let kind = node.kind();
    if kind == k.ident {
        (Some(text(node).to_string()), false)
    } else if k.through.contains(&kind) {
        match node.child_by_field_name(k.object) {
            Some(o) => root_of(k, text, o),
            None => (None, false),
        }
    } else if kind == k.call {
        match node.child_by_field_name("function") {
            Some(f) => (root_of(k, text, f).0, true),
            None => (None, true),
        }
    } else if k.paren == Some(kind) {
        named_children(node)
            .first()
            .map_or((None, false), |inner| root_of(k, text, *inner))
    } else {
        (None, false)
    }
}

/// Az első ≤4 argumentum forrása (≤60 kar.); `None`, ha nincs argumentum.
pub(crate) fn args(text: &TextFn<'_, '_>, node: Node<'_>) -> Option<Vec<String>> {
    let arguments = node.child_by_field_name("arguments")?;
    let args: Vec<String> = named_children(arguments)
        .into_iter()
        .filter(|c| c.kind() != "comment")
        .take(4)
        .map(|a| clip(text(a), 60))
        .collect();
    (!args.is_empty()).then_some(args)
}

/// A `__module__` pszeudo-metódus a `first`..`last` node-ok sorain.
pub(crate) fn module_method(
    b: &mut FileGraphBuilder,
    container: String,
    first: Node<'_>,
    last: Node<'_>,
) {
    b.method(Method {
        container: Some(container),
        name: "__module__".to_string(),
        line: line(first),
        end_line: Some(end_line(last)),
        visibility: Some("public".to_string()),
        is_static: false,
        is_abstract: false,
        kind: Some("top-level".to_string()),
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    });
}

/// String-literál felvétele a node soraival (≤300 karakter).
pub(crate) fn push_string(
    b: &mut FileGraphBuilder,
    node: Node<'_>,
    container: Option<String>,
    caller: String,
    value: &str,
) {
    let end = end_line(node);
    b.string(StringLit {
        inline: false,
        container,
        caller: Some(caller),
        line: line(node),
        end_line: (end > line(node)).then_some(end),
        value: value.chars().take(300).collect(),
    });
}
