//! Rust: a szerkesztés által használaton kívül hagyott `use` elemek (név-alapú, konzervatív): csak az a név számít, amely
//! a régi fájlban a `use` sorokon kívül szerepelt, az újban már nem; a glob (`*`), a `_`, a `pub use` és az olyan import,
//! amelyet a régi fájl sem használt névvel (pl. csak metódus-hívásra szolgáló trait), kimarad.

use std::collections::BTreeSet;

use syn::UseTree;
use syn::spanned::Spanned;
use syn::visit::Visit;

/// A fájl `use`-elemei: (név, a név sora) és a `use` elemek által elfoglalt sorok (1-alapú).
#[derive(Default)]
struct Uses {
    names: Vec<(String, usize)>,
    masked: BTreeSet<usize>,
}

impl Uses {
    fn tree(&mut self, prefix: &mut Vec<String>, tree: &UseTree) {
        match tree {
            UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                self.tree(prefix, &p.tree);
                prefix.pop();
            }
            UseTree::Name(n) => {
                let name = n.ident.to_string();
                let line = n.ident.span().start().line;
                if name == "self" {
                    if let Some(last) = prefix.last() {
                        self.names.push((last.clone(), line));
                    }
                } else {
                    self.names.push((name, line));
                }
            }
            UseTree::Rename(r) => {
                let alias = r.rename.to_string();
                if alias != "_" {
                    self.names.push((alias, r.rename.span().start().line));
                }
            }
            UseTree::Glob(_) => {}
            UseTree::Group(g) => {
                for item in &g.items {
                    self.tree(prefix, item);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for Uses {
    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        let span = node.span();
        self.masked.extend(span.start().line..=span.end().line);
        // a `pub use` újraexport: nem „használaton kívüli”
        if matches!(node.vis, syn::Visibility::Inherited) {
            self.tree(&mut Vec::new(), &node.tree);
        }
    }
}

fn parse(text: &str) -> Option<Uses> {
    let file = syn::parse_file(text).ok()?;
    let mut uses = Uses::default();
    uses.visit_file(&file);
    Some(uses)
}

/// A `use` sorokon kívüli szöveg (a megjegyzések és a makrók szövege is számít: konzervatív).
fn outside(text: &str, masked: &BTreeSet<usize>) -> String {
    text.lines()
        .enumerate()
        .filter(|(i, _)| !masked.contains(&(i + 1)))
        .map(|(_, l)| l)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Az azonosító szóhatáron szerepel-e a szövegben.
fn has_word(text: &str, word: &str) -> bool {
    let is_id = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(is_id)
            && !text[at + word.len()..].chars().next().is_some_and(is_id)
    })
}

/// A szerkesztés után használaton kívül maradt importok figyelmeztetése (egy sor), vagy `None`.
pub(super) fn after_edit(old: &str, new: &str) -> Option<String> {
    let old_uses = parse(old)?;
    let new_uses = parse(new)?;
    let old_rest = outside(old, &old_uses.masked);
    let new_rest = outside(new, &new_uses.masked);
    let mut names: Vec<&str> = Vec::new();
    let mut lines: BTreeSet<usize> = BTreeSet::new();
    for (name, line) in &new_uses.names {
        if has_word(&old_rest, name) && !has_word(&new_rest, name) {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
            lines.insert(*line);
        }
    }
    if names.is_empty() {
        return None;
    }
    let at = lines
        .iter()
        .map(|l| format!("L{l}"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(crate::tf!(
        "⚠ unused import(s) after the edit: {} ({})",
        "⚠ az szerkesztés után nem használt import: {} ({})",
        names.join(", "),
        at
    ))
}
