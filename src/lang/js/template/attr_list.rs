//! A `.vue` template HTML-attribútumai a `--strings` kereséshez: lekérdezéskor a forrásból (nincs index-tény, nincs
//! formátumváltás). A statikus attribútum neve és értéke, a kötött (`:név` / `v-bind:név`) attribútumnak csak a neve
//! kereshető — a kifejezésének string-literáljai már a gráf stringjei között vannak.

use super::node::{Node, Prop};
use super::parser;
use crate::lang::js::{LineIndex, Sfc};

/// Egy template-attribútum: a sora, a neve (kötöttnél `:`-tal) és az értéke (érték nélküli attribútumnál `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateAttr {
    pub line: u32,
    pub name: String,
    pub value: Option<String>,
    /// Kötött attribútum (`:data-state="o.status"`): az érték kifejezés, nem szöveg.
    pub bound: bool,
}

impl TemplateAttr {
    /// A forrásbeli alak: `data-testid="order-row"`, `data-foo`, `:data-state="o.status"`.
    pub fn text(&self) -> String {
        match &self.value {
            Some(value) => format!("{}=\"{value}\"", self.name),
            None => self.name.clone(),
        }
    }
}

/// A `.vue` fájl (`text`: a teljes forrás) template-jének attribútumai a forrás sorrendjében; sima HTML template
/// nélkül üres. A direktívák közül csak a kötés (`:x` / `v-bind:x`) számít attribútumnak.
pub fn template_attributes(text: &str) -> Vec<TemplateAttr> {
    let sfc = Sfc::parse(text);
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
    collect(&nodes, &mut out);
    out
}

fn collect(nodes: &[Node], out: &mut Vec<TemplateAttr>) {
    for node in nodes {
        let Node::Element(element) = node else {
            continue;
        };
        for prop in &element.props {
            match prop {
                Prop::Attr { line, name, value } => out.push(TemplateAttr {
                    line: *line,
                    name: name.clone(),
                    value: value.clone(),
                    bound: false,
                }),
                // a dinamikus argumentum (`:[kulcs]`) nem attribútumnév
                Prop::Dir {
                    line,
                    name,
                    arg: Some(arg),
                    exp,
                } if name == "bind" && !arg.starts_with('[') => out.push(TemplateAttr {
                    line: *line,
                    name: format!(":{arg}"),
                    value: exp.clone(),
                    bound: true,
                }),
                Prop::Dir { .. } => {}
            }
        }
        collect(&element.children, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_and_bound_attributes_with_lines() {
        let src = "<script setup>\nconst a = 1;\n</script>\n<template>\n  <div data-foo class=\"rows\">\n    <tr data-testid=\"order-row\" :data-state=\"o.status\" @click=\"open(o)\" v-if=\"a\"></tr>\n  </div>\n</template>\n";
        let attrs = template_attributes(src);
        let texts: Vec<(u32, String, bool)> =
            attrs.iter().map(|a| (a.line, a.text(), a.bound)).collect();
        assert_eq!(
            texts,
            [
                (5, "data-foo".to_owned(), false),
                (5, "class=\"rows\"".to_owned(), false),
                (6, "data-testid=\"order-row\"".to_owned(), false),
                (6, ":data-state=\"o.status\"".to_owned(), true),
            ]
        );
    }

    #[test]
    fn no_template_no_attributes() {
        assert!(template_attributes("<script>\nexport default {}\n</script>\n").is_empty());
    }
}
