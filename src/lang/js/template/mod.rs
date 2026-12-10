//! Vue template-elemzés: tűrő parser + bejárás a `caller:'template'` hívásokhoz, sztringekhez, elágazásokhoz.

mod attr_list;
mod attrs;
mod emit;
mod entities;
mod expr;
mod facts;
mod node;
mod parser;
mod reads;
mod script;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::Path;

use super::calls::Scope;
use super::lines::LineIndex;
use super::sfc::Sfc;
use crate::model::{Constant, FileGraph};
pub use attr_list::{TemplateAttr, template_attributes};
use emit::Emitter;
pub use facts::{ComponentUse, TemplateFacts};
use node::{Node, Prop};
pub use reads::{TemplateRead, TemplateReads};
use script::ExprAnalyzer;

/// The component-contract facts of a `.vue` template (component tags with what they pass, `<slot>` outlets,
/// `$attrs` use); `None` without a plain-HTML template.
pub fn template_facts(text: &str, sfc: &Sfc) -> Option<TemplateFacts> {
    let block = sfc.template()?;
    let html = block.lang.as_deref().is_none_or(|l| l == "html");
    if !html || text[block.start..block.end].trim().is_empty() {
        return None;
    }
    let lines = LineIndex::new(text);
    let nodes = parser::parse(text, block.start, block.end, &lines);
    Some(facts::collect(&nodes))
}

/// A `.vue` template által olvasott adatok és a komponens-tageknek átadott kötések (`reads`), a fájl forrásából;
/// `None`, ha nincs sima HTML template. A `functions` a komponens függvényeinek nevei (a puszta nevük nem adat).
pub fn template_reads(text: &str, sfc: &Sfc, functions: &[&str]) -> Option<TemplateReads> {
    let block = sfc.template()?;
    let html = block.lang.as_deref().is_none_or(|l| l == "html");
    if !html || text[block.start..block.end].trim().is_empty() {
        return None;
    }
    let lines = LineIndex::new(text);
    let nodes = parser::parse(text, block.start, block.end, &lines);
    Some(reads::collect(&nodes, functions))
}

/// A `<script setup>` legfelső szintű helyi nevei, amelyek egy propot (`props`) fednek el: a template ilyenkor a
/// helyi változót olvassa, nem a propot.
pub fn shadowed_props(text: &str, sfc: &Sfc, props: &[&str]) -> Vec<String> {
    sfc.blocks
        .iter()
        .filter(|block| block.kind == super::sfc::SfcBlockKind::ScriptSetup)
        .flat_map(|block| reads::shadowing(&text[block.start..block.end], props))
        .collect()
}

/// A `.vue` template elemzése; az eredményt a kész fájlgráfhoz fűzi (a script-passzok után hívandó).
pub fn analyze_template(graph: &mut FileGraph, text: &str, sfc: &Sfc, scope: Scope) {
    let Some(block) = sfc.template() else { return };
    let html = block.lang.as_deref().is_none_or(|l| l == "html");
    if !html || text[block.start..block.end].trim().is_empty() {
        return;
    }
    let lines = LineIndex::new(text);
    let nodes = parser::parse(text, block.start, block.end, &lines);
    let container = graph
        .containers
        .first()
        .map_or(String::new(), |c| c.name.clone());
    let emit_prefix = super::emit_prefix(Path::new(&graph.file));
    let methods: HashSet<&str> = graph
        .methods
        .iter()
        .filter(|m| m.kind.as_deref() != Some("template"))
        .map(|m| m.name.as_str())
        .collect();
    let ast = ExprAnalyzer::new(
        Path::new(&graph.file).to_path_buf(),
        &container,
        scope,
        methods.iter().map(|m| m.to_string()),
    );
    let mut emitter = Emitter {
        container: &container,
        emit_prefix: &emit_prefix,
        methods: &methods,
        imports: &graph.imports,
        ast,
        locals: Vec::new(),
        out: Default::default(),
    };
    emitter.walk(&nodes);
    let out = emitter.out;
    // the `<slot>` outlets are the component's slots (`slots (N): head, default` in the outline)
    let mut seen = HashSet::new();
    let slots: Vec<Constant> = facts::collect(&nodes)
        .slots
        .into_iter()
        .filter(|(name, _)| seen.insert(name.clone()))
        .map(|(name, line)| Constant {
            container: Some(container.clone()),
            kind: "slot".into(),
            name: format!("slot:{name}"),
            line,
            value: None,
            visibility: None,
            caller: None,
            doc: None,
            js: true,
        })
        .collect();
    graph.calls.extend(out.calls);
    graph.strings.extend(out.strings);
    graph.control_flow.extend(out.control_flow);
    graph.constants.extend(slots);
}

/// Egy template-kifejezés fajtája (a `uses` nézethez).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExprKind {
    /// `{{ kifejezés }}`.
    Interpolation,
    /// `:prop="…"`, `v-if`, `v-show`, … (minden más értékes direktíva).
    Bind,
    /// `@event="…"` (utasítás-lista is lehet).
    Handler,
    /// `v-model="…"`.
    Model,
    /// `v-for="x in xs"`.
    For,
}

/// Egy template-kifejezés: a kezdősora a fájlban, a szövege és a fajtája.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateExpr {
    pub line: u32,
    pub exp: String,
    pub kind: ExprKind,
}

/// A `.vue` template összes kifejezése dokumentum-sorrendben (egy elem direktívái a gyerekei előtt); üres, ha nincs
/// sima HTML template.
pub fn template_expressions(text: &str, sfc: &Sfc) -> Vec<TemplateExpr> {
    let Some(block) = sfc.template() else {
        return Vec::new();
    };
    let html = block.lang.as_deref().is_none_or(|l| l == "html");
    if !html || text[block.start..block.end].trim().is_empty() {
        return Vec::new();
    }
    let lines = LineIndex::new(text);
    let nodes = parser::parse(text, block.start, block.end, &lines);
    let mut out = Vec::new();
    collect_expressions(&nodes, &mut out);
    out
}

fn collect_expressions(nodes: &[Node], out: &mut Vec<TemplateExpr>) {
    for node in nodes {
        match node {
            Node::Interpolation { line, content } => out.push(TemplateExpr {
                line: *line,
                exp: content.clone(),
                kind: ExprKind::Interpolation,
            }),
            Node::Element(el) => {
                for prop in &el.props {
                    let Prop::Dir {
                        line,
                        name,
                        exp: Some(exp),
                        ..
                    } = prop
                    else {
                        continue;
                    };
                    let kind = match name.as_str() {
                        "slot" | "pre" | "cloak" | "once" => continue,
                        "on" => ExprKind::Handler,
                        "model" => ExprKind::Model,
                        "for" => ExprKind::For,
                        _ => ExprKind::Bind,
                    };
                    out.push(TemplateExpr {
                        line: *line,
                        exp: exp.clone(),
                        kind,
                    });
                }
                collect_expressions(&el.children, out);
            }
            Node::Text { .. } => {}
        }
    }
}
