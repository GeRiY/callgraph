//! `--format layout --budget [N]`: apró, bájt-keretes felső szintű index — mappák a fájlszámukkal, a legnagyobbak
//! kibontva a keret eléréséig, fájlnevek nélkül. Csak a fájlbejárásból dolgozik (nincs elemzés, nincs index).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::i18n::Lang;
use crate::io::FileWalker;
use crate::lang::LanguageRegistry;

/// A `--budget` alapértéke bájtban.
pub(crate) const BUDGET_DEFAULT: usize = 2000;

/// A mappa a fájlbejárásból; `name`: a mappa, ahogy a hívás megadta (a sorok előtagja, ha relatív).
pub(crate) fn budget_layout(dir: &Path, name: &Path, budget: usize, lang: Lang) -> String {
    let base = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let files: Vec<PathBuf> = FileWalker::for_registry(&LanguageRegistry::with_defaults())
        .collect(std::slice::from_ref(&base), &mut |_| {});
    let rels: Vec<String> = files
        .iter()
        .filter_map(|file| file.strip_prefix(&base).ok())
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .collect();
    let shown = name.to_string_lossy().replace('\\', "/");
    let shown = shown.trim_start_matches("./").trim_end_matches('/');
    let (title, prefix) = match shown {
        "" | "." => ("./".to_owned(), String::new()),
        // abszolút útnál csak a fejsor viseli: a sorok így rövidek maradnak
        _ if name.is_absolute() => (format!("{shown}/"), String::new()),
        _ => (format!("{shown}/"), format!("{shown}/")),
    };
    render(&rels, &title, &prefix, budget, lang)
}

/// A `parent` mappa közvetlen almappái, a legnagyobb elöl (egyformánál név szerint).
fn children<'a>(counts: &BTreeMap<&'a str, usize>, parent: &str) -> Vec<(&'a str, usize)> {
    let mut found: Vec<(&str, usize)> = counts
        .iter()
        .filter(|(key, _)| {
            key.strip_prefix(parent)
                .is_some_and(|rest| rest.matches('/').count() == 1)
        })
        .map(|(key, n)| (*key, *n))
        .collect();
    found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    found
}

/// A keretbe férő index a mappához viszonyított, `/`-es fájlutakból.
fn render(rels: &[String], title: &str, prefix: &str, budget: usize, lang: Lang) -> String {
    // mappa → a benne (bármilyen mélyen) álló fájlok száma; a gyökér kulcsa üres
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for rel in rels {
        for (at, _) in rel.match_indices('/') {
            *counts.entry(&rel[..=at]).or_default() += 1;
        }
    }
    let total = rels.len();
    let header = match lang {
        Lang::En => format!("{title}  {total} files\n"),
        Lang::Hu => format!("{title}  {total} fájl\n"),
    };
    let footer = crate::t!(
        "open one: callgraph <folder> --format layout\n",
        "egy megnyitása: callgraph <mappa> --format layout\n"
    );
    let line = |(key, n): (&str, usize)| format!("{prefix}{key}  {n}\n");
    let mut used = header.len() + footer.len();
    let mut lines: BTreeMap<&str, String> = BTreeMap::new();
    let mut dropped = 0;
    // a kibontható mappák; mindig a legnagyobb következik
    let mut open: Vec<(&str, usize)> = vec![("", total)];
    while let Some(at) = (0..open.len()).max_by(|&a, &b| {
        open[a]
            .1
            .cmp(&open[b].1)
            .then_with(|| open[b].0.cmp(open[a].0))
    }) {
        let (parent, _) = open.swap_remove(at);
        let kids = children(&counts, parent);
        let size: usize = kids.iter().map(|&kid| line(kid).len()).sum();
        let fits = used + size <= budget;
        // a felső szint akkor is látszik (a legnagyobbak), ha egészben nem fér be
        if !fits && !parent.is_empty() {
            continue;
        }
        for kid in kids {
            let text = line(kid);
            if used + text.len() > budget {
                dropped += 1;
                continue;
            }
            used += text.len();
            lines.insert(kid.0, text);
            open.push(kid);
        }
    }
    let mut out = header;
    out.extend(lines.into_values());
    if dropped > 0 {
        out.push_str(&match lang {
            Lang::En => format!("… +{dropped} more folders\n"),
            Lang::Hu => format!("… +{dropped} további mappa\n"),
        });
    }
    out.push_str(footer);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rels(folders: &[(&str, usize)]) -> Vec<String> {
        folders
            .iter()
            .flat_map(|(dir, n)| (0..*n).map(move |at| format!("{dir}f{at}.php")))
            .collect()
    }

    #[test]
    fn the_largest_folders_are_expanded_first_without_file_names() {
        let files = rels(&[("app/Http/", 5), ("app/Models/", 3), ("tests/Unit/", 1)]);
        let out = render(&files, "./", "", 2000, Lang::En);
        assert_eq!(
            out,
            "./  9 files\napp/  8\napp/Http/  5\napp/Models/  3\ntests/  1\ntests/Unit/  1\nopen one: callgraph <folder> --format layout\n"
        );
        // szűk keret: előbb a legnagyobb mappa bontódik ki
        let tight = render(&files, "./", "", out.len() - 10, Lang::En);
        assert!(
            tight.contains("app/Http/") && !tight.contains("tests/Unit/"),
            "{tight}"
        );
        assert!(tight.len() <= out.len() - 10, "{tight}");
    }

    #[test]
    fn a_top_level_that_does_not_fit_reports_the_rest() {
        let files = rels(&[("a/", 3), ("b/", 2), ("c/", 1)]);
        let out = render(&files, "./", "", 65, Lang::En);
        assert!(
            out.contains("a/  3\n") && out.contains("more folders"),
            "{out}"
        );
    }
}
