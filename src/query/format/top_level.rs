//! A fájl top-level kódja (`<fájl>::__top__` / `::__module__`): azok a sorok, amelyek sem metódusba, sem konténerbe
//! (osztály, trait, impl…) nem tartoznak — procedurális PHP-nél a PHP-tagek közti nyers HTML is. Ahol a nyelv
//! elemzője már ad `__module__` metódust (JS, Python, Go), az marad; ez csak a hiányzó pszeudo-nevet pótolja.

use super::body_filter::{Syntax, lead_start};
use crate::model::{FileGraph, Method};

/// A pszeudo-metódus `kind`-ja (a `--body` ebből ismeri fel).
pub(crate) const KIND: &str = "top_level";

/// Pszeudo-névként kérhető top-level szelektorok.
pub(crate) fn is_pseudo_name(name: &str) -> bool {
    matches!(name, "__top__" | "__module__")
}

/// A pszeudo-metódus-e (a `--body` külön ágon írja ki).
pub(crate) fn is_top(method: &Method) -> bool {
    method.kind.as_deref() == Some(KIND)
}

/// A top-level sorok összefüggő sávjai (első, utolsó sor); a sáv szélén az üres sorok levágva, üres sáv nincs.
pub(crate) fn ranges(graph: &FileGraph, lines: &[String]) -> Vec<(u32, u32)> {
    let total = lines.len();
    let mut covered = vec![false; total + 2];
    let syntax = Syntax::for_path(&graph.file);
    let mut cover = |start: u32, end: u32, has_doc: bool| {
        // a fölötte álló docblock / attribútum a metódushoz, konténerhez tartozik, nem a top-level kódhoz
        let start = match syntax {
            Some(syntax) if has_doc => lead_start(lines, start, syntax, true),
            _ => start,
        };
        for number in start.max(1)..=end {
            if let Some(slot) = covered.get_mut(number as usize) {
                *slot = true;
            }
        }
    };
    for container in &graph.containers {
        cover(container.line, container.end_line, container.doc.is_some());
    }
    for method in graph.methods.iter().filter(|m| !is_top(m)) {
        cover(
            method.line,
            method.end_line.unwrap_or(method.line),
            method.doc.is_some(),
        );
    }
    let blank = |number: usize| lines[number - 1].trim().is_empty();
    let mut out = Vec::new();
    let mut number = 1usize;
    while number <= total {
        if covered[number] {
            number += 1;
            continue;
        }
        let first = number;
        while number <= total && !covered[number] {
            number += 1;
        }
        let mut last = number - 1;
        let mut start = first;
        while start <= last && blank(start) {
            start += 1;
        }
        while last >= start && blank(last) {
            last -= 1;
        }
        if start <= last {
            out.push((start as u32, last as u32));
        }
    }
    out
}

/// A kért pszeudo-név (`__top__` / `__module__`) metódus-sora, ha a fájlnak van top-level kódja; a sora az első, a
/// vége az utolsó top-level sor.
pub(crate) fn pseudo_method(graph: &FileGraph, name: &str, lines: &[String]) -> Option<Method> {
    let ranges = ranges(graph, lines);
    let (first, _) = *ranges.first()?;
    let (_, last) = *ranges.last()?;
    Some(Method {
        container: None,
        name: name.to_owned(),
        line: first,
        end_line: Some(last),
        visibility: None,
        is_static: false,
        is_abstract: false,
        kind: Some(KIND.to_owned()),
        params: Vec::new(),
        return_type: None,
        doc_types: None,
        doc: None,
        body: None,
    })
}

/// A fejléc sávlistája: `L6-8, L12-20` (legfeljebb hat sáv, utána `+N`).
pub(crate) fn range_label(ranges: &[(u32, u32)]) -> String {
    let shown: Vec<String> = ranges
        .iter()
        .take(6)
        .map(|(a, b)| format!("L{a}-{b}"))
        .collect();
    let more = ranges.len().saturating_sub(6);
    if more > 0 {
        format!("{} +{more}", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FileGraphBuilder;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn free_lines_between_functions_are_merged_and_trimmed() {
        let source = lines("const a = 1;\n\nfunction f() {\n  return 1;\n}\n\nf();\n");
        let empty = FileGraphBuilder::new("x.js").build();
        let mut b = FileGraphBuilder::new("x.js");
        let mut method = pseudo_method(&empty, "f", &lines("x")).unwrap();
        method.kind = None;
        method.line = 3;
        method.end_line = Some(5);
        b.method(method);
        let graph = b.build();
        assert_eq!(ranges(&graph, &source), [(1, 1), (7, 7)]);
        assert_eq!(range_label(&[(1, 1), (7, 7)]), "L1-1, L7-7");
        // csak top-level kód: a pszeudo-metódus az első és az utolsó sort fogja
        let only = FileGraphBuilder::new("x.js").build();
        let pseudo = pseudo_method(&only, "__top__", &source).unwrap();
        assert_eq!((pseudo.line, pseudo.end_line), (1, Some(7)));
    }
}
