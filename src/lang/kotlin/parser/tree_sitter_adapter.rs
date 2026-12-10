//! `TreeSitterKotlin`: a `KotlinParser` tree-sitter-kotlin-ng alapú implementációja.

use tree_sitter::{Node, Parser};

use super::soft_keywords::mask_modifier_identifiers;
use super::{KotlinParser, ParsedKotlin};

/// Adapter a `tree-sitter` + `tree-sitter-kotlin-ng` crate-ek köré (hívásonként saját `Parser`, így szálbiztos).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct TreeSitterKotlin;

impl KotlinParser for TreeSitterKotlin {
    fn parse<'s>(&self, source: &'s str) -> Option<ParsedKotlin<'s>> {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_kotlin_ng::LANGUAGE.into())
            .ok()?;
        let mut tree = parser.parse(source, None)?;
        // Hibás fánál: az azonosítóként használt módosító-szavak (`var open`) maszkolt, azonos hosszú másolata;
        // ha az kevésbé hibás, annak a fája marad (a szöveg az eredeti forrásból jön, a pozíciók egyeznek).
        if tree.root_node().has_error()
            && let Some(masked) = mask_modifier_identifiers(source)
            && let Some(alt) = parser.parse(&masked, None)
            && error_weight(alt.root_node()) < error_weight(tree.root_node())
        {
            tree = alt;
        }
        Some(ParsedKotlin::new(tree, source))
    }
}

/// A fa hibásságának mértéke: az ERROR node-ok bájthossza + 1 minden ERROR-ra és hiányzó tokenre.
fn error_weight(node: Node<'_>) -> usize {
    if node.is_error() {
        return node.byte_range().len() + 1;
    }
    if node.is_missing() {
        return 1;
    }
    if !node.has_error() {
        return 0;
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).map(error_weight).sum()
}
