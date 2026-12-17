//! Közös tree-sitter réteg a tree-sitter alapú frontendekhez (Go, Python, Swift, Kotlin): a parse-olt fájl
//! nézete ([`Parsed`]), a node-segédek és az `analyze` közös váza. A nyelvfüggő rész (a grammar betöltése, a
//! visitor) a nyelv-modulokban marad.
pub(crate) mod visit;

use tree_sitter::{Node, Tree};

use crate::core::SourceFile;
use crate::lang::Analysis;
use crate::model::{FileGraphBuilder, MAX_PARSE_ERRORS, ParseError};

/// Egy parse-olt forrásfájl nézete: a fa, a forrás és a sor-/szöveg-segédek.
pub(crate) struct Parsed<'s> {
    tree: Tree,
    source: &'s str,
}

impl<'s> Parsed<'s> {
    pub(crate) fn new(tree: Tree, source: &'s str) -> Self {
        Self { tree, source }
    }

    /// A fa gyökere.
    pub(crate) fn root(&self) -> Node<'_> {
        self.tree.root_node()
    }

    /// Egy node forrásszövege.
    pub(crate) fn text(&self, node: Node<'_>) -> &'s str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }

    /// Az első szintaktikai hiba (ERROR / hiányzó token) 1-alapú sora, ha van.
    pub(crate) fn first_error_line(&self) -> Option<u32> {
        let root = self.root();
        if !root.has_error() {
            return None;
        }
        first_error(root).map(line)
    }

    /// A szintaktikai hibák (ERROR / hiányzó token) dokumentum-sorrendben, legfeljebb `max` darab: 1-alapú sor
    /// (a fájlvégi hiba az utolsó tartalmas sorra) + rövid üzenet. A tree-sitter nem ad szöveges üzenetet, ezért
    /// az üzenet csak a node fajtája (pl. ``missing `)` ``), forrásszöveget nem idéz.
    pub(crate) fn errors(&self, max: usize) -> Vec<(u32, String)> {
        let root = self.root();
        let mut found = Vec::new();
        if root.has_error() {
            collect_errors(root, max, &mut found);
        }
        let last = self
            .source
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
            .last()
            .map(|(i, _)| i)
            .map_or(1, |i| i as u32 + 1);
        found
            .into_iter()
            .map(|node| {
                let message = if node.is_missing() {
                    format!("missing `{}`", node.kind())
                } else {
                    "unexpected syntax".to_owned()
                };
                (line(node).min(last), message)
            })
            .collect()
    }
}

/// Egy node kezdősora (1-alapú).
pub(crate) fn line(node: Node<'_>) -> u32 {
    node.start_position().row as u32 + 1
}

/// Egy node záró sora (1-alapú; a sor eleji záró pozíció az előző sorhoz tartozik).
pub(crate) fn end_line(node: Node<'_>) -> u32 {
    let end = node.end_position();
    let row = if end.column == 0 && end.row > node.start_position().row {
        end.row - 1
    } else {
        end.row
    };
    row as u32 + 1
}

/// A node közvetlen gyerekei (névtelen tokenekkel együtt).
pub(crate) fn children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

/// A node közvetlen nevesített gyerekei.
pub(crate) fn named_children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn first_error(node: Node<'_>) -> Option<Node<'_>> {
    if node.is_error() || node.is_missing() {
        return Some(node);
    }
    children(node)
        .into_iter()
        .filter(|c| c.has_error())
        .find_map(first_error)
}

/// Az ERROR / hiányzó node-ok gyűjtése (egy ERROR belsejébe nem megy tovább: az egy hiba).
fn collect_errors<'t>(node: Node<'t>, max: usize, out: &mut Vec<Node<'t>>) {
    if out.len() >= max {
        return;
    }
    if node.is_error() || node.is_missing() {
        out.push(node);
        return;
    }
    for child in children(node) {
        if child.has_error() || child.is_missing() {
            collect_errors(child, max, out);
        }
    }
}

/// A tree-sitter alapú frontendek `analyze`-ának közös váza: a fa hiánya és a szintaktikai hiba figyelmeztetés,
/// a hibák a gráfba (`MAX_PARSE_ERRORS`), majd a nyelv visitora (`visit`: a fa, a fájlnév és a builder).
/// A `language` a nyelv megjelenített neve az üzenetekben (pl. `Go`); a `builder`-t a hívó adja, így a nyelv
/// előre beállíthat rajta alapértéket (pl. framework). A `parsed` `None`, ha a parser nem adott fát.
pub(crate) fn analyze<'s>(
    file: &SourceFile,
    language: &str,
    mut builder: FileGraphBuilder,
    parsed: Option<Parsed<'s>>,
    visit: impl FnOnce(&Parsed<'s>, &str, &mut FileGraphBuilder),
) -> Analysis {
    let mut warnings = Vec::new();
    let Some(parsed) = parsed else {
        warnings.push(crate::tf!(
            "{}: {} parser produced no tree",
            "{}: a {}-parser nem adott szintaxisfát",
            file.path.display(),
            language
        ));
        return Analysis {
            graph: builder.build(),
            warnings,
        };
    };
    if let Some(line) = parsed.first_error_line() {
        warnings.push(crate::tf!(
            "{}: {} syntax error near line {}",
            "{}: {} szintaktikai hiba a(z) {}. sor körül",
            file.path.display(),
            language,
            line
        ));
    }
    // a tree-sitter hibatűrő: a gráf a hibák mellett is elkészül, a hibák a gráfba is bekerülnek
    for (line, message) in parsed.errors(MAX_PARSE_ERRORS) {
        builder.parse_error(ParseError::new(line, &message));
    }
    let stem = file
        .path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    visit(&parsed, &stem, &mut builder);
    Analysis {
        graph: builder.build(),
        warnings,
    }
}
