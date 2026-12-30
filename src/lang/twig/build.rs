//! A Twig-sablon gráfja: a `view` container (neve a sablon-gyökérhez relatív út, `extends` a szülő), a `block` és
//! `macro` metódusként sortartománnyal, a sablon-hivatkozások (`extends` / `include` / `embed` / `use` / `import` /
//! `from` / `source()`) és a makróhívások hívásként, a `for` / `if` vezérlési ágként, a `set` és a kiolvasott
//! változók property-ként, a string-literálok és a HTML szövege `strings`-ként.

use std::collections::{HashMap, HashSet};

use super::scan::{self, Item, Tok, tokens};
use super::view;
use crate::core::LineIndex;
use crate::core::text::collapse_ws;
use crate::model::{
    Branch, Call, Container, ControlFlow, FileGraph, FileGraphBuilder, Method, Property, StringLit,
};

/// A blokk metódusának `kind`-ja (az outline `block név` alakban írja).
pub const BLOCK_KIND: &str = "twig-block";
/// A makró metódusának `kind`-ja (`macro név(paraméterek)`).
pub const MACRO_KIND: &str = "twig-macro";
/// A blokkon kívüli (felső szintű) sablon-rész pszeudo-metódusának `kind`-ja.
pub const TEMPLATE_KIND: &str = "twig";

const TEMPLATE: &str = "template";

/// Ennyi kiolvasott változó kerül a property-k közé (a `set`-ek ezen felül).
const MAX_VARS: usize = 30;

/// Nem változók: operátorok, literálok és címke-kulcsszavak.
const KEYWORDS: &[&str] = &[
    "and", "or", "not", "in", "is", "matches", "starts", "ends", "with", "true", "false", "null",
    "none", "only", "ignore", "missing", "from", "as", "import", "into", "if",
];
/// A Twig saját globálisai.
const GLOBALS: &[&str] = &[
    "_self", "_context", "_charset", "_key", "_seq", "_parent", "loop",
];

/// Egy blokk vagy makró (metódus).
struct Unit {
    name: String,
    kind: &'static str,
    params: Vec<String>,
    start: u32,
    end: u32,
    /// Bájt-tartomány (`from..to`): a hivatkozás gazdáját a helye dönti el, nem a sora (`<a {% block x %}{% endblock %} {{ f() }}>`).
    from: usize,
    to: usize,
}

/// Egy nyitott `for` / `if`.
struct Flow {
    kind: &'static str,
    cond: String,
    line: u32,
    owner: String,
    branches: Vec<(String, u32)>,
}

impl Flow {
    /// A kész szerkezet; `end`: a záró címke sora (az utolsó ág az előtte levő sorig tart).
    fn finish(self, container: &str, end: u32) -> ControlFlow {
        let starts: Vec<u32> = self.branches.iter().map(|(_, start)| *start).collect();
        let branches = self
            .branches
            .into_iter()
            .enumerate()
            .map(|(i, (label, start))| Branch {
                label,
                start_line: start,
                end_line: starts
                    .get(i + 1)
                    .copied()
                    .unwrap_or(end)
                    .saturating_sub(1)
                    .max(start),
                fall_through: None,
            })
            .collect();
        ControlFlow {
            container: Some(container.to_owned()),
            caller: Some(self.owner),
            kind: self.kind.to_owned(),
            line: self.line,
            cond: Some(self.cond),
            branches,
        }
    }
}

struct Builder<'a> {
    path: &'a str,
    name: String,
    lines: LineIndex,
    len: usize,
    units: Vec<Unit>,
    /// `import … as m`: az alias → sablon-név.
    aliases: HashMap<String, String>,
    /// `from … import a as b`: a helyi név → (sablon-név, makró).
    imported: HashMap<String, (String, String)>,
    parent: Option<String>,
    calls: Vec<Call>,
    strings: Vec<StringLit>,
    /// A helyben kötött nevek (ciklusváltozó, makró-paraméter, alias, nyíl-függvény paramétere).
    locals: HashSet<String>,
    /// `set`-változók: (név, sor).
    sets: Vec<(String, u32)>,
    /// Kiolvasott legfelső szintű nevek: (név, első sor).
    reads: Vec<(String, u32)>,
}

/// A literál-argumentumok a kifejezés tokenjeiből.
fn strings_in(toks: &[(Tok, usize)]) -> Vec<String> {
    toks.iter()
        .filter_map(|(tok, _)| match tok {
            Tok::Str(value) => Some(value.clone()),
            _ => None,
        })
        .collect()
}

/// Az `open` helyű `(` első argumentumának string-literáljai (tömb esetén mind).
fn first_argument(toks: &[(Tok, usize)], open: usize) -> Vec<String> {
    let mut depth = 0i32;
    let mut end = open + 1;
    while end < toks.len() {
        match toks[end].0 {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') if depth == 0 => break,
            Tok::Punct(')' | ']' | '}') => depth -= 1,
            Tok::Punct(',') if depth == 0 => break,
            _ => {}
        }
        end += 1;
    }
    strings_in(&toks[open + 1..end])
}

/// A makró paraméterlistája a felső szintű vesszőknél bontva (string / zárójel nem vág).
fn split_params(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut depth = 0i32;
    for (tok, at) in tokens(inner) {
        match tok {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => depth -= 1,
            Tok::Punct(',') if depth == 0 => {
                out.push(collapse_ws(&inner[from..at]));
                from = at + 1;
            }
            _ => {}
        }
    }
    out.push(collapse_ws(&inner[from..]));
    out.retain(|param| !param.is_empty());
    out
}

fn is_punct(toks: &[(Tok, usize)], at: usize, c: char) -> bool {
    toks.get(at).is_some_and(|(tok, _)| *tok == Tok::Punct(c))
}

fn name_at(toks: &[(Tok, usize)], at: usize) -> Option<&str> {
    match toks.get(at) {
        Some((Tok::Name(name), _)) => Some(name),
        _ => None,
    }
}

impl Builder<'_> {
    fn line_of(&self, at: usize) -> u32 {
        self.lines.line_of(at.min(self.len))
    }

    /// Egy bájt-hely gazdája: a legbelső blokk / makró, különben a felső szint.
    fn owner(&self, at: usize) -> String {
        self.units
            .iter()
            .filter(|u| u.from <= at && at < u.to)
            .max_by_key(|u| u.from)
            .map_or_else(|| TEMPLATE.to_owned(), |u| u.name.clone())
    }

    fn call(&self, at: usize, kind: &str, target: &str, category: &str) -> Call {
        Call::new(kind, target, category)
            .at(self.line_of(at))
            .within(Some(self.name.clone()), Some(self.owner(at)))
    }

    /// Hivatkozás egy másik sablonra.
    fn template_ref(&mut self, at: usize, kind: &str, spec: &str) {
        let spec = view::normalize(spec);
        if spec.is_empty() {
            return;
        }
        let mut call = self.call(at, kind, &spec, "view_use");
        call.resolved = view::template_file(&spec, self.path);
        self.calls.push(call);
    }

    /// Makróhívás: a `resolved` a definiáló sablon `név::makró` kulcsa.
    fn macro_call(&mut self, at: usize, written: &str, template: &str, name: &str) {
        let category = if template == self.name {
            "internal_helper"
        } else {
            "module_use"
        };
        let mut call = self.call(at, "macro_call", written, category);
        call.resolved = Some(format!("{template}::{name}"));
        self.calls.push(call);
    }

    fn string(&mut self, value: &str, at: usize, inline: bool) {
        let short_key = value.len() == 2
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if value.chars().count() < 3 && !short_key {
            return;
        }
        let mut shown: String = value.chars().take(120).collect();
        if value.chars().count() > 120 {
            shown.push('…');
        }
        self.strings.push(StringLit {
            inline,
            container: Some(self.name.clone()),
            caller: Some(self.owner(at)),
            line: self.line_of(at),
            value: shown,
            end_line: None,
        });
    }

    fn read(&mut self, name: &str, line: u32) {
        if !GLOBALS.contains(&name) && !self.reads.iter().any(|(seen, _)| seen == name) {
            self.reads.push((name.to_owned(), line));
        }
    }

    /// Egy kifejezés (a sablon `base` bájt-helyétől): literálok, hívások, szűrők, kiolvasott változók.
    fn expression(&mut self, code: &str, base: usize) {
        let toks = tokens(code);
        // nyíl-függvény paraméterei (`v => …`, `(a, b) => …`): helyi nevek
        for i in 0..toks.len() {
            if !is_punct(&toks, i, '→') || i == 0 {
                continue;
            }
            let paren = is_punct(&toks, i - 1, ')');
            let mut at = i - 1;
            loop {
                if let Some(name) = name_at(&toks, at) {
                    self.locals.insert(name.to_owned());
                }
                if !paren || at == 0 || is_punct(&toks, at, '(') {
                    break;
                }
                at -= 1;
            }
        }
        let mut i = 0;
        while i < toks.len() {
            let at = base + toks[i].1;
            match &toks[i].0 {
                Tok::Str(value) => {
                    let value = value.clone();
                    self.string(&value, at, false);
                    i += 1;
                }
                Tok::Name(_) => i = self.name(&toks, i, at),
                _ => i += 1,
            }
        }
    }

    /// Az `i` helyű név feldolgozása; a következő feldolgozandó token helyét adja.
    fn name(&mut self, toks: &[(Tok, usize)], i: usize, at: usize) -> usize {
        let Some(first) = name_at(toks, i) else {
            return i + 1;
        };
        if i > 0 && is_punct(toks, i - 1, '|') {
            let call = self.call(at, "filter", &format!("|{first}"), "framework_use");
            self.calls.push(call);
            return i + 1;
        }
        // `foo().bar` / `a[0].b`: a lánc fejét már láttuk
        if i > 0 && is_punct(toks, i - 1, '.') {
            return i + 1;
        }
        let mut parts = vec![first];
        let mut end = i;
        while is_punct(toks, end + 1, '.')
            && let Some(next) = name_at(toks, end + 2)
        {
            parts.push(next);
            end += 2;
        }
        let open = is_punct(toks, end + 1, '(');
        if parts.len() == 1 {
            if KEYWORDS.contains(&first) {
                return i + 1;
            }
            // teszt: `x is defined`, `x is not empty`
            let after_is = i > 0 && name_at(toks, i - 1) == Some("is")
                || i > 1
                    && name_at(toks, i - 1) == Some("not")
                    && name_at(toks, i - 2) == Some("is");
            if after_is || is_punct(toks, end + 1, '→') {
                return i + 1;
            }
            // hash-kulcs (`{a: 1}`) és nevesített argumentum (`f(a = 1)`)
            let in_list = i > 0 && ['{', ',', '('].iter().any(|&c| is_punct(toks, i - 1, c));
            if in_list && (is_punct(toks, end + 1, ':') || is_punct(toks, end + 1, '=')) {
                return i + 1;
            }
            if open {
                self.function(toks, end + 1, first, at);
            } else {
                self.read(first, self.line_of(at));
            }
            return end + 1;
        }
        let head = parts[0];
        if open && parts.len() == 2 {
            let template = if head == "_self" {
                Some(self.name.clone())
            } else {
                self.aliases.get(head).cloned()
            };
            if let Some(template) = template {
                self.macro_call(at, &parts.join("."), &template, parts[1]);
                return end + 1;
            }
        }
        if open {
            let mut call = self.call(at, "method_call", &parts.join("."), "external_call");
            call.on = Some(head.to_owned());
            self.calls.push(call);
        }
        self.read(head, self.line_of(at));
        end + 1
    }

    /// Függvényhívás; `open`: a `(` token helye.
    fn function(&mut self, toks: &[(Tok, usize)], open: usize, name: &str, at: usize) {
        if let Some((template, original)) = self.imported.get(name).cloned() {
            self.macro_call(at, name, &template, &original);
            return;
        }
        match name {
            "include" | "source" => {
                for spec in first_argument(toks, open) {
                    self.template_ref(at, name, &spec);
                }
            }
            "block" => {
                let mut call = self.call(at, "func_call", "block", "internal_helper");
                if let Some(block) = first_argument(toks, open).first() {
                    call.resolved = Some(format!("{}::{block}", self.name));
                }
                self.calls.push(call);
            }
            "parent" => {
                let mut call = self.call(at, "func_call", "parent", "internal_helper");
                let owner = self.owner(at);
                if let Some(parent) = &self.parent
                    && owner != TEMPLATE
                {
                    call.resolved = Some(format!("{parent}::{owner}"));
                }
                self.calls.push(call);
            }
            _ => {
                let call = self.call(at, "func_call", name, "framework_use");
                self.calls.push(call);
            }
        }
    }

    /// Az első menet: a blokkok / makrók sortartománya, az importok és a szülő-sablon.
    fn outline(&mut self, items: &[Item], total: u32) {
        // (a nyitott egység indexe; `None`: `embed`, a benne levő blokkok neve `embed.` előtagot kap)
        let mut open: Vec<Option<usize>> = Vec::new();
        for item in items {
            let Item::Tag {
                name,
                rest,
                rest_at,
                start,
            } = item
            else {
                continue;
            };
            let line = self.line_of(*start);
            let toks = tokens(rest);
            match name.as_str() {
                "block" => {
                    let Some(block) = name_at(&toks, 0) else {
                        continue;
                    };
                    let embedded = open.iter().any(Option::is_none);
                    let block = if embedded {
                        format!("embed.{block}")
                    } else {
                        block.to_owned()
                    };
                    // `{% block title 'x' %}`: egysoros, nincs `endblock`
                    if toks.len() == 1 {
                        open.push(Some(self.units.len()));
                    }
                    self.units.push(Unit {
                        name: block,
                        kind: BLOCK_KIND,
                        params: Vec::new(),
                        start: line,
                        end: if toks.len() == 1 { total } else { line },
                        from: *start,
                        to: if toks.len() == 1 {
                            self.len + 1
                        } else {
                            rest_at + rest.len()
                        },
                    });
                }
                "macro" => {
                    let Some(macro_name) = name_at(&toks, 0) else {
                        continue;
                    };
                    let inner = rest
                        .split_once('(')
                        .and_then(|(_, tail)| tail.rsplit_once(')'))
                        .map_or("", |(inner, _)| inner);
                    let params: Vec<String> = split_params(inner);
                    for param in &params {
                        let bare = param.split('=').next().unwrap_or_default().trim();
                        self.locals.insert(bare.to_owned());
                    }
                    open.push(Some(self.units.len()));
                    self.units.push(Unit {
                        name: macro_name.to_owned(),
                        kind: MACRO_KIND,
                        params,
                        start: line,
                        end: total,
                        from: *start,
                        to: self.len + 1,
                    });
                }
                "embed" => open.push(None),
                "endblock" | "endmacro" => {
                    if let Some(at) = open.iter().rposition(Option::is_some)
                        && let Some(Some(unit)) = open.get(at).copied()
                    {
                        self.units[unit].end = line;
                        self.units[unit].to = *start;
                        open.truncate(at);
                    }
                }
                "endembed" => {
                    if let Some(at) = open.iter().rposition(Option::is_none) {
                        open.truncate(at);
                    }
                }
                "extends" if self.parent.is_none() => {
                    self.parent = strings_in(&toks).first().map(|s| view::normalize(s));
                }
                "import" => {
                    let template = match toks.first() {
                        Some((Tok::Str(spec), _)) => view::normalize(spec),
                        Some((Tok::Name(n), _)) if n == "_self" => self.name.clone(),
                        _ => continue,
                    };
                    if let Some(alias) = name_at(&toks, 2) {
                        self.locals.insert(alias.to_owned());
                        self.aliases.insert(alias.to_owned(), template);
                    }
                }
                "from" => {
                    let template = match toks.first() {
                        Some((Tok::Str(spec), _)) => view::normalize(spec),
                        Some((Tok::Name(n), _)) if n == "_self" => self.name.clone(),
                        _ => continue,
                    };
                    let mut i = 2;
                    while let Some(original) = name_at(&toks, i) {
                        let local = if name_at(&toks, i + 1) == Some("as") {
                            i += 2;
                            name_at(&toks, i).unwrap_or(original)
                        } else {
                            original
                        };
                        self.imported
                            .insert(local.to_owned(), (template.clone(), original.to_owned()));
                        i += 2;
                    }
                }
                _ => {}
            }
        }
    }
}

/// A sablon gráfja.
pub(super) fn build(path: &str, text: &str) -> FileGraph {
    let lines = LineIndex::new(text);
    let total = u32::try_from(text.lines().count())
        .unwrap_or(u32::MAX)
        .max(1);
    let items = scan::scan(text);
    let mut b = Builder {
        path,
        name: view::view_name(path),
        lines,
        len: text.len(),
        units: Vec::new(),
        aliases: HashMap::new(),
        imported: HashMap::new(),
        parent: None,
        calls: Vec::new(),
        strings: Vec::new(),
        locals: HashSet::new(),
        sets: Vec::new(),
        reads: Vec::new(),
    };
    b.outline(&items, total);
    let mut flows: Vec<ControlFlow> = Vec::new();
    let mut open: Vec<Flow> = Vec::new();
    for item in &items {
        match item {
            Item::Text { start, end } => {
                let html = &text[*start..*end];
                for found in crate::lang::html::scanner::scan(html).texts {
                    if found.value.chars().count() < 3 {
                        continue;
                    }
                    b.string(&found.value, start + found.start, true);
                }
            }
            Item::Output { body, body_at } => b.expression(body, *body_at),
            Item::Tag {
                name,
                rest,
                rest_at,
                start,
            } => {
                let line = b.line_of(*start);
                tag(&mut b, name, rest, *rest_at, *start);
                match name.as_str() {
                    "for" | "if" => {
                        let kind = if name == "for" { "foreach" } else { "if" };
                        open.push(Flow {
                            kind,
                            cond: collapse_ws(rest),
                            line,
                            owner: b.owner(*start),
                            branches: vec![(format!("{kind} ({})", collapse_ws(rest)), line)],
                        });
                    }
                    "elseif" => {
                        if let Some(top) = open.last_mut().filter(|f| f.kind == "if") {
                            top.branches
                                .push((format!("elseif ({})", collapse_ws(rest)), line));
                        }
                    }
                    "else" => {
                        if let Some(top) = open.last_mut() {
                            top.branches.push(("else".to_owned(), line));
                        }
                    }
                    "endfor" | "endif" => {
                        let kind = if name == "endfor" { "foreach" } else { "if" };
                        if let Some(at) = open.iter().rposition(|f| f.kind == kind) {
                            // a fölötte nyitva maradt szerkezetek is itt zárulnak
                            for flow in open.drain(at..) {
                                flows.push(flow.finish(&b.name, line));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    flows.extend(open.into_iter().map(|flow| flow.finish(&b.name, total + 1)));
    flows.sort_by_key(|f| f.line);
    graph(b, flows, total)
}

/// Egy `{% … %}` címke kifejezései és hivatkozásai.
fn tag(b: &mut Builder<'_>, name: &str, rest: &str, at: usize, start: usize) {
    let toks = tokens(rest);
    match name {
        "extends" => {
            for spec in strings_in(&toks) {
                b.template_ref(start, name, &spec);
            }
            b.expression(rest, at);
        }
        "include" | "embed" => {
            // a sablon-rész a `with` / `only` / `ignore` előtt
            let end = toks
                .iter()
                .position(|(tok, _)| {
                    matches!(tok, Tok::Name(n) if matches!(n.as_str(), "with" | "only" | "ignore"))
                })
                .unwrap_or(toks.len());
            for spec in strings_in(&toks[..end]) {
                b.template_ref(start, name, &spec);
            }
            b.expression(rest, at);
        }
        "use" | "import" | "from" => {
            if let Some((Tok::Str(spec), _)) = toks.first() {
                let spec = spec.clone();
                b.template_ref(start, name, &spec);
                b.string(&spec, start, false);
            }
        }
        "block" => {
            if let Some((_, from)) = toks.get(1) {
                b.expression(&rest[*from..], at + from);
            }
        }
        "macro" => {
            // csak az alapértékek: `name(a, b = expr)`
            for (i, (tok, from)) in toks.iter().enumerate() {
                if *tok == Tok::Punct('=')
                    && let Some((Tok::Str(value), _)) = toks.get(i + 1)
                {
                    b.string(value, at + from, false);
                }
            }
        }
        "set" => {
            let assign = toks.iter().position(|(tok, _)| *tok == Tok::Punct('='));
            for (tok, _) in &toks[..assign.unwrap_or(toks.len())] {
                if let Tok::Name(var) = tok
                    && !b.sets.iter().any(|(seen, _)| seen == var)
                {
                    b.sets.push((var.clone(), b.line_of(start)));
                }
            }
            if let Some(assign) = assign {
                let from = toks[assign].1 + 1;
                b.expression(&rest[from..], at + from);
            }
        }
        "for" => {
            let Some(split) = toks
                .iter()
                .position(|(tok, _)| matches!(tok, Tok::Name(n) if n == "in"))
            else {
                return;
            };
            for (tok, _) in &toks[..split] {
                if let Tok::Name(var) = tok {
                    b.locals.insert(var.clone());
                }
            }
            if let Some((_, from)) = toks.get(split + 1) {
                b.expression(&rest[*from..], at + from);
            }
        }
        // `apply upper|escape`: az első név is szűrő
        "apply" => {
            if let Some((Tok::Name(filter), _)) = toks.first() {
                let call = b.call(start, "filter", &format!("|{filter}"), "framework_use");
                b.calls.push(call);
                let from = filter.len();
                b.expression(&rest[from..], at + from);
            }
        }
        "else" | "verbatim" => {}
        other if other.starts_with("end") => {}
        _ => b.expression(rest, at),
    }
}

/// A gyűjtött tényekből a fájl gráfja.
fn graph(mut b: Builder<'_>, flows: Vec<ControlFlow>, total: u32) -> FileGraph {
    let name = b.name.clone();
    let method = |label: &str, kind: &str, params: Vec<String>, start: u32, end: u32| Method {
        container: Some(name.clone()),
        name: label.to_owned(),
        line: start,
        end_line: Some(end),
        visibility: None,
        is_static: false,
        is_abstract: false,
        params,
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
        kind: Some(kind.to_owned()),
    };
    let mut out = FileGraphBuilder::new(b.path.to_owned());
    out.container(Container {
        kind: "view".into(),
        name: name.clone(),
        line: 1,
        end_line: total,
        is_abstract: Some(false),
        is_final: Some(false),
        extends: Some(b.parent.clone().into_iter().collect()),
        implements: Some(vec![]),
        traits: Some(vec![]),
        doc: None,
    });
    let top_used = b
        .calls
        .iter()
        .any(|c| c.caller.as_deref() == Some(TEMPLATE))
        || flows.iter().any(|f| f.caller.as_deref() == Some(TEMPLATE));
    if top_used {
        out.method(method(TEMPLATE, TEMPLATE_KIND, Vec::new(), 1, total));
    }
    for unit in std::mem::take(&mut b.units) {
        out.method(method(
            &unit.name,
            unit.kind,
            unit.params,
            unit.start,
            unit.end,
        ));
    }
    let set_names: HashSet<&str> = b.sets.iter().map(|(n, _)| n.as_str()).collect();
    let reads = b
        .reads
        .iter()
        .filter(|(n, _)| !b.locals.contains(n) && !set_names.contains(n.as_str()))
        .take(MAX_VARS)
        .map(|(n, line)| (n, *line, None));
    let sets = b
        .sets
        .iter()
        .map(|(n, line)| (n, *line, Some("set".to_owned())));
    let mut vars: Vec<_> = reads.chain(sets).collect();
    vars.sort_by_key(|(_, line, _)| *line);
    for (var, line, type_hint) in vars {
        out.property(Property {
            container: Some(name.clone()),
            name: var.clone(),
            line,
            type_hint,
            visibility: "public".into(),
            is_static: false,
            readonly: false,
            doc: None,
            default: None,
            js: false,
        });
    }
    b.calls.sort_by_key(|c| c.line);
    b.strings.sort_by_key(|s| s.line);
    for call in b.calls {
        out.call(call);
    }
    for flow in flows {
        out.control_flow(flow);
    }
    for s in b.strings {
        out.string(s);
    }
    out.build()
}
