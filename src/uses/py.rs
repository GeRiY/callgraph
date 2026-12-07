//! A `uses` Python forrása (tree-sitter): egy attribútum-név érintései fájlonként `Event`-ekként.
//!
//! Két menet: az első a típusokat gyűjti (annotált paraméter / változó, `x = Osztály(...)`, `self.x: T`, osztály-szintű
//! annotáció), a második az érintéseket (írás, olvasás, hívás, kulcs), a fogadó típusát ezekből feloldva: a `self` /
//! `cls` a körülvevő osztály, a változó a (lapos, fájlon belüli) típus-térképből jön.

use std::collections::{HashMap, HashSet};

use tree_sitter::{Node, Parser};

use super::Kind;
use super::other::{Event, Recv};
use crate::lang::treesitter::{line, named_children};

/// A gyűjteményt módosító metódusok: `self.x.append(…)` az `x` írása.
const MUTATORS: [&str; 12] = [
    "append",
    "extend",
    "add",
    "update",
    "pop",
    "remove",
    "insert",
    "clear",
    "setdefault",
    "discard",
    "sort",
    "reverse",
];

/// A fájl típus-információja.
#[derive(Default)]
struct Types {
    /// Változó- / paraméter-név → típus (`None`: egymásnak ellentmondó kötések).
    vars: HashMap<String, Option<String>>,
    /// `(osztály, attribútum)` → típus.
    members: HashMap<(String, String), String>,
}

fn is_ident(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|c: char| c.is_ascii_digit())
        && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// A típus-annotáció neve: `Report`, `"Report"`, `pkg.Report`, `Optional[Report]`, `Report | None`.
fn type_name(text: &str) -> Option<String> {
    let mut t = text.trim().trim_matches(['"', '\'']).trim();
    if let Some(inner) = t
        .strip_prefix("Optional[")
        .and_then(|rest| rest.strip_suffix(']'))
    {
        t = inner.trim();
    }
    let t = t
        .trim_end_matches("| None")
        .trim_start_matches("None |")
        .trim();
    (!t.is_empty() && t.split('.').all(is_ident))
        .then(|| t.rsplit('.').next().unwrap_or(t).to_owned())
}

/// A string-literál értéke (az f-string és a nem-literál `None`).
fn string_value(node: Node<'_>, src: &str) -> Option<String> {
    if node.kind() != "string"
        || named_children(node)
            .iter()
            .any(|c| c.kind() == "interpolation")
    {
        return None;
    }
    let raw = &src[node.byte_range()];
    let start = raw.find(['"', '\''])?;
    if raw[..start].to_ascii_lowercase().contains('f') {
        return None;
    }
    let quote = raw[start..].chars().next()?;
    let triple = raw[start..].starts_with(&quote.to_string().repeat(3));
    let width = if triple { 3 } else { 1 };
    let inner = raw.get(start + width..raw.len().checked_sub(width)?)?;
    Some(inner.to_owned())
}

/// A hozzárendelés / törlés céljai közül az attribútumok (`self.a, self.b = …`, `self.x[0] = …` a gyűjteményé).
fn targets<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    match node.kind() {
        "attribute" => vec![node],
        "subscript" => node
            .child_by_field_name("value")
            .filter(|value| value.kind() == "attribute")
            .into_iter()
            .collect(),
        "pattern_list" | "tuple_pattern" | "list_pattern" | "expression_list" | "tuple"
        | "list" => named_children(node).into_iter().flat_map(targets).collect(),
        _ => Vec::new(),
    }
}

struct Walk<'s> {
    src: &'s str,
    name: &'s str,
    /// Csak a string-literálok (`'x'` lekérdezés).
    quoted: bool,
    /// Az első menet (típusok) fut-e.
    typing: bool,
    types: Types,
    classes: Vec<String>,
    funcs: Vec<String>,
    handled: HashSet<usize>,
    events: Vec<Event>,
}

impl Walk<'_> {
    fn text(&self, node: Node<'_>) -> &str {
        &self.src[node.byte_range()]
    }

    fn field_text(&self, node: Node<'_>, field: &str) -> Option<String> {
        node.child_by_field_name(field)
            .map(|n| self.text(n).to_owned())
    }

    /// `Osztály.függvény` + a művelet.
    fn label(&self, op: &str) -> String {
        let mut label = match (self.classes.last(), self.funcs.last()) {
            (Some(c), Some(f)) => format!("{c}.{f}"),
            (None, Some(f)) => f.clone(),
            (Some(c), None) => c.clone(),
            (None, None) => String::new(),
        };
        if !op.is_empty() {
            if !label.is_empty() {
                label.push(' ');
            }
            label.push_str(op);
        }
        label
    }

    fn push(&mut self, kind: Kind, at: Node<'_>, op: &str, recv: Recv) {
        let text = self.label(op);
        self.events.push(Event {
            kind,
            line: line(at),
            text,
            recv,
        });
    }

    fn type_of(&self, node: Node<'_>) -> Option<String> {
        match node.kind() {
            "identifier" => {
                let text = self.text(node);
                if matches!(text, "self" | "cls")
                    && let Some(class) = self.classes.last()
                {
                    return Some(class.clone());
                }
                self.types.vars.get(text).cloned().flatten()
            }
            "attribute" => {
                let owner = self.type_of(node.child_by_field_name("object")?)?;
                let attr = self.text(node.child_by_field_name("attribute")?);
                self.types.members.get(&(owner, attr.to_owned())).cloned()
            }
            "call" => constructed(self.text(node.child_by_field_name("function")?)),
            _ => None,
        }
    }

    fn recv_of(&self, node: Option<Node<'_>>) -> Recv {
        node.and_then(|n| self.type_of(n))
            .map_or(Recv::Unknown, Recv::Type)
    }

    fn walk(&mut self, node: Node<'_>) {
        let kind = node.kind();
        let mut class = false;
        let mut func = false;
        match kind {
            "class_definition" => {
                if let Some(name) = self.field_text(node, "name") {
                    if !self.typing && !self.quoted {
                        self.class_defs(node, &name);
                    }
                    self.classes.push(name);
                    class = true;
                }
            }
            "function_definition" => {
                if let Some(name) = self.field_text(node, "name") {
                    self.funcs.push(name);
                    func = true;
                }
            }
            _ => {}
        }
        if self.typing {
            self.record_types(node, kind);
        } else if self.quoted {
            if let Some(value) = string_value(node, self.src)
                && value == self.name
            {
                self.push(Kind::Key, node, "", Recv::Unknown);
            }
        } else {
            self.emit(node, kind);
        }
        for child in named_children(node) {
            self.walk(child);
        }
        if class {
            self.classes.pop();
        }
        if func {
            self.funcs.pop();
        }
    }

    /// Az osztály-test deklarációi: a `name = …` / `name: T` mező és a `def name`.
    fn class_defs(&mut self, node: Node<'_>, class: &str) {
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        for statement in named_children(body) {
            let mut candidates = vec![statement];
            if statement.kind() == "decorated_definition"
                && let Some(definition) = statement.child_by_field_name("definition")
            {
                candidates = vec![definition];
            }
            for candidate in candidates {
                match candidate.kind() {
                    "expression_statement" => {
                        for child in named_children(candidate) {
                            let left = child
                                .child_by_field_name("left")
                                .filter(|l| l.kind() == "identifier");
                            if child.kind() == "assignment"
                                && left.is_some_and(|l| self.text(l) == self.name)
                            {
                                self.def(candidate, class, "field");
                            }
                        }
                    }
                    "function_definition" => {
                        if self.field_text(candidate, "name").as_deref() == Some(self.name) {
                            self.def(candidate, class, "method");
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn def(&mut self, at: Node<'_>, class: &str, what: &str) {
        self.events.push(Event {
            kind: Kind::Def,
            line: line(at),
            text: format!("{class} {what}"),
            recv: Recv::Type(class.to_owned()),
        });
    }

    fn bind_var(&mut self, name: &str, ty: String) {
        match self.types.vars.get(name) {
            Some(Some(old)) if *old == ty => {}
            Some(_) => {
                self.types.vars.insert(name.to_owned(), None);
            }
            None => {
                self.types.vars.insert(name.to_owned(), Some(ty));
            }
        }
    }

    /// Az `x` / `self.x` cél típusa (osztály-testben a mezőé, függvényben a változóé).
    fn bind_target(&mut self, target: Node<'_>, ty: String) {
        match target.kind() {
            "identifier" => {
                let name = self.text(target).to_owned();
                match self.classes.last() {
                    Some(class) if self.funcs.is_empty() => {
                        self.types.members.insert((class.clone(), name), ty);
                    }
                    _ => self.bind_var(&name, ty),
                }
            }
            "attribute" => {
                let object = target.child_by_field_name("object");
                let attr = target.child_by_field_name("attribute");
                if let (Some(object), Some(attr), Some(class)) = (object, attr, self.classes.last())
                    && self.text(object) == "self"
                {
                    let key = (class.clone(), self.text(attr).to_owned());
                    self.types.members.insert(key, ty);
                }
            }
            _ => {}
        }
    }

    fn record_types(&mut self, node: Node<'_>, kind: &str) {
        match kind {
            "typed_parameter" => {
                let name = named_children(node)
                    .into_iter()
                    .find(|c| c.kind() == "identifier")
                    .map(|c| self.text(c).to_owned());
                let ty = self.field_text(node, "type").and_then(|t| type_name(&t));
                if let (Some(name), Some(ty)) = (name, ty) {
                    self.bind_var(&name, ty);
                }
            }
            "typed_default_parameter" => {
                let name = self.field_text(node, "name");
                let ty = self.field_text(node, "type").and_then(|t| type_name(&t));
                if let (Some(name), Some(ty)) = (name, ty) {
                    self.bind_var(&name, ty);
                }
            }
            "assignment" => {
                let Some(left) = node.child_by_field_name("left") else {
                    return;
                };
                let annotated = self.field_text(node, "type").and_then(|t| type_name(&t));
                let ty = annotated.or_else(|| {
                    node.child_by_field_name("right")
                        .and_then(|right| self.type_of(right))
                });
                if let Some(ty) = ty {
                    self.bind_target(left, ty);
                }
            }
            _ => {}
        }
    }

    fn write_target(&mut self, target: Node<'_>, op: &str) {
        let Some(attr) = target.child_by_field_name("attribute") else {
            return;
        };
        if self.text(attr) != self.name {
            return;
        }
        let recv = self.recv_of(target.child_by_field_name("object"));
        self.handled.insert(attr.start_byte());
        self.push(Kind::Write, attr, op, recv);
    }

    fn emit(&mut self, node: Node<'_>, kind: &str) {
        match kind {
            "assignment" | "augmented_assignment" => {
                let op = if kind == "assignment" {
                    "=".to_owned()
                } else {
                    self.field_text(node, "operator")
                        .unwrap_or_else(|| "+=".to_owned())
                };
                if let Some(left) = node.child_by_field_name("left") {
                    for target in targets(left) {
                        self.write_target(target, &op);
                    }
                }
            }
            "delete_statement" => {
                for child in named_children(node) {
                    for target in targets(child) {
                        self.write_target(target, "del");
                    }
                }
            }
            "call" => self.call(node),
            "subscript" => {
                let key = node
                    .child_by_field_name("subscript")
                    .and_then(|s| string_value(s, self.src));
                if key.as_deref() == Some(self.name) {
                    let recv = self.recv_of(node.child_by_field_name("value"));
                    self.push(Kind::Key, node, "", recv);
                }
            }
            "pair" => {
                let key = node
                    .child_by_field_name("key")
                    .and_then(|k| string_value(k, self.src));
                if key.as_deref() == Some(self.name) {
                    self.push(Kind::Key, node, "", Recv::Unknown);
                }
            }
            "attribute" => {
                if let Some(attr) = node.child_by_field_name("attribute")
                    && self.text(attr) == self.name
                    && !self.handled.contains(&attr.start_byte())
                {
                    let recv = self.recv_of(node.child_by_field_name("object"));
                    self.push(Kind::Read, attr, "", recv);
                }
            }
            _ => {}
        }
    }

    fn call(&mut self, node: Node<'_>) {
        if let Some(function) = node.child_by_field_name("function")
            && function.kind() == "attribute"
            && let Some(method) = function.child_by_field_name("attribute")
        {
            let method_name = self.text(method).to_owned();
            if method_name == self.name {
                let recv = self.recv_of(function.child_by_field_name("object"));
                self.handled.insert(method.start_byte());
                self.push(Kind::Call, method, "", recv);
            } else if MUTATORS.contains(&method_name.as_str())
                && let Some(inner) = function.child_by_field_name("object")
                && inner.kind() == "attribute"
                && let Some(attr) = inner.child_by_field_name("attribute")
                && self.text(attr) == self.name
            {
                let recv = self.recv_of(inner.child_by_field_name("object"));
                self.handled.insert(attr.start_byte());
                self.push(Kind::Write, attr, &method_name, recv);
            }
        }
        let Some(arguments) = node.child_by_field_name("arguments") else {
            return;
        };
        for argument in named_children(arguments) {
            let literal = string_value(argument, self.src).is_some_and(|v| v == self.name);
            let keyword = argument.kind() == "keyword_argument"
                && self.field_text(argument, "name").as_deref() == Some(self.name);
            if literal || keyword {
                self.push(Kind::Key, argument, "", Recv::Unknown);
            }
        }
    }
}

/// `Report(...)` / `pkg.Report(...)` hívás típusa: a nagybetűvel kezdődő név (a konstruktor-hívás).
fn constructed(function: &str) -> Option<String> {
    let name = function.rsplit('.').next()?.trim();
    (is_ident(name) && name.starts_with(|c: char| c.is_ascii_uppercase())).then(|| name.to_owned())
}

/// A fájl érintései a `name` névre (`quoted`: csak a string-literálok).
pub(super) fn scan(src: &str, name: &str, quoted: bool) -> Vec<Event> {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
        .is_err()
    {
        return Vec::new();
    }
    let Some(tree) = parser.parse(src, None) else {
        return Vec::new();
    };
    let mut walk = Walk {
        src,
        name,
        quoted,
        typing: !quoted,
        types: Types::default(),
        classes: Vec::new(),
        funcs: Vec::new(),
        handled: HashSet::new(),
        events: Vec::new(),
    };
    if !quoted {
        walk.walk(tree.root_node());
        walk.typing = false;
    }
    walk.walk(tree.root_node());
    walk.events
}
