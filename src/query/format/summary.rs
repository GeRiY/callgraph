//! Fájlonkénti, tömör projekt-áttekintés.

use crate::i18n::Lang;
use crate::query::QueryResult;
use std::fmt::Write as _;

use super::Formatter;

pub struct Summary;

/// A container utáni számláló: kódnál metódus, stíluslapnál szabály, JSON-dokumentumnál kulcs, más dokumentumnál
/// (Markdown / HTML) szakasz — a `(0 metódus)` hamis állítás lenne rájuk.
fn count_label(
    row: &QueryResult,
    container: &crate::model::Container,
    methods: usize,
    lang: Lang,
) -> String {
    let plural = |n: usize, en: [&str; 2], hu: &str| match lang {
        Lang::En if n == 1 => format!("  ({n} {})", en[0]),
        Lang::En => format!("  ({n} {})", en[1]),
        Lang::Hu => format!("  ({n} {hu})"),
    };
    match container.kind.as_str() {
        "stylesheet" => plural(methods, ["rule", "rules"], "szabály"),
        // Blade: a szakaszon kívüli rész `template` ál-metódus, nem szakasz
        "view" => {
            let sections = row
                .graph
                .methods
                .iter()
                .filter(|m| {
                    m.name != "template" && m.container.as_deref() == Some(container.name.as_str())
                })
                .count();
            plural(sections.min(methods), ["section", "sections"], "szakasz")
        }
        "document" => {
            let keys = row
                .graph
                .constants
                .iter()
                .filter(|k| {
                    k.kind == "key" && row.graph.owns(container, k.container.as_deref(), k.line)
                })
                .count();
            if keys > 0 {
                plural(keys, ["key", "keys"], "kulcs")
            } else {
                plural(methods, ["section", "sections"], "szakasz")
            }
        }
        _ => plural(methods, ["method", "methods"], "metódus"),
    }
}

/// A fájl útjának mappa-része (záró elválasztóval), üres ha a fájl a gyökérben van.
fn dir_of(file: &str) -> &str {
    file.rfind(['/', '\\']).map_or("", |i| &file[..=i])
}

impl Formatter for Summary {
    /// Több fájl esetén a mappa is látszik, hogy az azonos nevű fájlok megkülönböztethetők legyenek.
    /// Az egymást követő, azonos mappájú sorok egy `mappa/` fejléc alá kerülnek (két szóközzel
    /// behúzva) — ez olcsóbb, mint minden sorban megismételni az utat; az egyedül álló sor
    /// inkább a teljes útját kapja fejléc nélkül (a fejléc + behúzás ott drágább lenne).
    /// Egyetlen fájlnál a fájlnév, alatta a metódusok mérőszámai (`summary_metrics::block`).
    fn format(&self, rows: &[QueryResult], lang: Lang) -> String {
        let mut out = rows_text(rows, lang);
        // egy fájl: a metódusok hossz / ág / mélység szerint (kód-fájlnál, legalább két metódusnál)
        if !is_multi(rows)
            && let Some(row) = rows.first()
        {
            out.push_str(&super::summary_metrics::block(&row.graph, lang));
        }
        out
    }
}

/// Több fájl van-e a sorok közt.
fn is_multi(rows: &[QueryResult]) -> bool {
    rows.iter()
        .skip(1)
        .any(|row| row.graph.file != rows[0].graph.file)
}

/// A fájl-sorok a metódus-mérőszámok nélkül (a rétegenkénti summary fájlonként ezt hívja).
pub(crate) fn rows_text(rows: &[QueryResult], lang: Lang) -> String {
    {
        let multi = rows
            .iter()
            .skip(1)
            .any(|row| row.graph.file != rows[0].graph.file);
        let mut out = String::new();
        let mut i = 0;
        while i < rows.len() {
            if !multi {
                write_row(&mut out, &rows[i], "", "", lang);
                i += 1;
                continue;
            }
            let dir = dir_of(&rows[i].graph.file);
            let run = rows[i..]
                .iter()
                .take_while(|row| dir_of(&row.graph.file) == dir)
                .count();
            if run == 1 {
                write_row(&mut out, &rows[i], dir, "", lang);
            } else {
                let header = if dir.is_empty() { "./" } else { dir };
                writeln!(out, "{header}").unwrap();
                for row in &rows[i..i + run] {
                    write_row(&mut out, row, "", "  ", lang);
                }
            }
            i += run;
        }
        out
    }
}

/// Egy fájl sorai: `indent` + `dir` + fájlnév + tartalom. Az `dir` üres, ha fejléc alatt áll.
fn write_row(out: &mut String, row: &QueryResult, dir: &str, indent: &str, lang: Lang) {
    // a fájlnév mindkét elválasztóval (Windowson az út `\`-es)
    let name = row
        .graph
        .file
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&row.graph.file);
    let file = format!("{indent}{dir}{name}");
    if row.graph.containers.is_empty() {
        let n = row.graph.calls.len();
        let line = match lang {
            Lang::En if n == 1 => format!("{file}  procedural ({n} call)"),
            Lang::En => format!("{file}  procedural ({n} calls)"),
            Lang::Hu => format!("{file}  procedurális ({n} hívás)"),
        };
        writeln!(out, "{line}{}", crate::io::protect_mark(&row.graph.file)).unwrap();
        return;
    }
    let mut containers: Vec<_> = row.graph.containers.iter().collect();
    containers.sort_by_key(|container| container.line);
    for container in containers {
        let methods = row
            .graph
            .methods
            .iter()
            .filter(|m| row.graph.owns(container, m.container.as_deref(), m.line))
            .count();
        write!(out, "{file}  {} {}", container.kind, container.name).unwrap();
        if let Some(extends) = &container.extends
            && !extends.is_empty()
        {
            write!(out, " extends {}", extends.join(", ")).unwrap();
        }
        if let Some(implements) = &container.implements
            && !implements.is_empty()
        {
            write!(out, " implements {}", implements.join(", ")).unwrap();
        }
        let count = count_label(row, container, methods, lang);
        out.push_str(&count);
        if let Some(doc) = &container.doc {
            let doc = if doc.chars().count() > 100 {
                format!("{}…", doc.chars().take(100).collect::<String>())
            } else {
                doc.clone()
            };
            write!(out, " — {doc}").unwrap();
        }
        out.push_str(crate::io::protect_mark(&row.graph.file));
        out.push('\n');
    }
}

/// Egy mappa összesítő sora: fájlok, konténerek, metódusok; kevés fájlnál a fájlnevek is (`… +N`).
struct FolderTotal<'a> {
    key: String,
    files: Vec<&'a str>,
    containers: usize,
    methods: usize,
}

/// A mappa-szintű összesítés: mappánként egy sor (`dir/  3 files · 4 containers · 21 methods — a.vue, b.ts`).
/// Ha ez is több sor lenne `max`-nál, a mappák az útjuk első néhány szegmensére vonódnak (egyre durvábban).
/// A `--format summary` korlát fölötti alakja; minden fájl száma megmarad, a részlet almappával kérhető.
pub(crate) fn folder_summary(rows: &[QueryResult], lang: Lang, max: usize) -> String {
    let segments = |file: &str| -> Vec<String> {
        let dir = dir_of(file).trim_end_matches(['/', '\\']);
        dir.split(['/', '\\'])
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let deepest = rows
        .iter()
        .map(|row| segments(&row.graph.file).len())
        .max()
        .unwrap_or(0);
    let mut depth = deepest;
    loop {
        let mut totals: Vec<FolderTotal<'_>> = Vec::new();
        for row in rows {
            let parts = segments(&row.graph.file);
            let key = format!("{}/", parts[..parts.len().min(depth)].join("/"));
            let name = row
                .graph
                .file
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&row.graph.file);
            let at = match totals.iter().position(|t| t.key == key) {
                Some(at) => at,
                None => {
                    totals.push(FolderTotal {
                        key,
                        files: Vec::new(),
                        containers: 0,
                        methods: 0,
                    });
                    totals.len() - 1
                }
            };
            let total = &mut totals[at];
            total.files.push(name);
            total.containers += row.graph.containers.len();
            total.methods += row.graph.methods.len();
        }
        if totals.len() <= max || depth <= 1 {
            let mut out = String::new();
            for total in &totals {
                let key = if total.key == "/" { "./" } else { &total.key };
                let n = total.files.len();
                let (files, containers, methods) = match lang {
                    Lang::En => (
                        if n == 1 { "file" } else { "files" },
                        "containers",
                        "methods",
                    ),
                    Lang::Hu => ("fájl", "konténer", "metódus"),
                };
                write!(
                    out,
                    "{key}  {n} {files} · {} {containers} · {} {methods}",
                    total.containers, total.methods
                )
                .unwrap();
                if n <= 6 {
                    write!(out, " — {}", total.files.join(", ")).unwrap();
                } else {
                    write!(out, " — {}, … +{}", total.files[..4].join(", "), n - 4).unwrap();
                }
                out.push('\n');
            }
            return out;
        }
        depth -= 1;
    }
}

/// A `layout` nézet formázója (alap mélység 1; a `--depth N`-t a `FormatterRegistry::format_layout` adja).
pub(crate) struct Layout;

impl super::Formatter for Layout {
    fn format(&self, rows: &[QueryResult], lang: Lang) -> String {
        layout(rows, lang, 1, LAYOUT_MAX)
    }
}

/// A `layout` nézet sorainak felső korlátja.
pub(crate) const LAYOUT_MAX: usize = 60;

/// Mint a `layout`, de a `root` (projekt-gyökér) alatti utak ahhoz viszonyítottak (mint a munkamappánál).
pub(crate) fn layout_rooted(
    rows: &[QueryResult],
    lang: Lang,
    depth: usize,
    max: usize,
    root: Option<&std::path::Path>,
) -> String {
    let prefix =
        |dir: &std::path::Path| format!("{}/", dir.to_string_lossy().trim_end_matches(['/', '\\']));
    let prefixes: Vec<String> = root
        .map(prefix)
        .into_iter()
        .chain(std::env::current_dir().ok().map(|dir| prefix(&dir)))
        .collect();
    layout_of(rows, lang, depth, max, &prefixes)
}

/// Egy mappa a `layout` nézetben: a benne közvetlenül álló fájlok (a mélyebb fájlokat a `layout` számolja).
struct LayoutDir<'a> {
    key: String,
    direct: Vec<&'a str>,
}

/// Mappa-elrendezés: a mappák az első `depth` szintig, mappánként a közvetlen fájlok nevei, a mélyebb részből csak az
/// almappák és a bennük lévő fájlok száma (a tartalmuk nélkül). Legfeljebb `max` sor, a maradék `+N` jelzéssel.
pub(crate) fn layout(rows: &[QueryResult], lang: Lang, depth: usize, max: usize) -> String {
    layout_rooted(rows, lang, depth, max, None)
}

fn layout_of(
    rows: &[QueryResult],
    lang: Lang,
    depth: usize,
    max: usize,
    prefixes: &[String],
) -> String {
    let depth = depth.max(1);
    let files: Vec<(&str, Vec<&str>)> = rows
        .iter()
        .map(|row| {
            // Windows: a kanonikus út `\\?\` előtagja nem mappa, ne kerüljön a kiírásba
            let file = row.graph.file.as_str();
            let plain = file.strip_prefix(r"\\?\").unwrap_or(file);
            let file = prefixes
                .iter()
                .find_map(|prefix| {
                    file.strip_prefix(prefix.as_str())
                        .or_else(|| plain.strip_prefix(prefix.as_str()))
                })
                .unwrap_or(plain);
            let parts: Vec<&str> = dir_of(file)
                .trim_end_matches(['/', '\\'])
                .split(['/', '\\'])
                .filter(|segment| !segment.is_empty())
                .collect();
            (file, parts)
        })
        .collect();
    // abszolút (a gyökéren kívüli) utaknál a vezető `/` a kiírt mappákon marad
    let lead = if files.first().is_some_and(|(file, _)| file.starts_with('/')) {
        "/"
    } else {
        ""
    };
    // the shown folder: the folder segments every file shares
    let base = files.first().map_or(0, |(_, first)| {
        files.iter().fold(first.len(), |shared, (_, parts)| {
            first
                .iter()
                .zip(parts)
                .take(shared)
                .take_while(|(a, b)| a == b)
                .count()
        })
    });
    let depth = base + depth;
    let mut dirs: Vec<LayoutDir<'_>> = Vec::new();
    for (file, parts) in &files {
        let file = *file;
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let head = &parts[..parts.len().min(depth)];
        let key = if head.is_empty() {
            "./".to_owned()
        } else {
            format!("{}/", head.join("/"))
        };
        let at = match dirs.iter().position(|dir| dir.key == key) {
            Some(at) => at,
            None => {
                dirs.push(LayoutDir {
                    key,
                    direct: Vec::new(),
                });
                dirs.len() - 1
            }
        };
        if parts.len() <= depth {
            dirs[at].direct.push(name);
        }
    }
    // a saját fájl nélküli, de almappás mappák (`app/Http/`) is kapnak sort: az összesítésük
    let shown: Vec<String> = dirs.iter().map(|dir| dir.key.clone()).collect();
    for key in &shown {
        let segments: Vec<&str> = key.trim_end_matches('/').split('/').collect();
        for len in base.max(1)..segments.len() {
            let ancestor = format!("{}/", segments[..len].join("/"));
            if !dirs.iter().any(|dir| dir.key == ancestor) {
                dirs.push(LayoutDir {
                    key: ancestor,
                    direct: Vec::new(),
                });
            }
        }
    }
    dirs.sort_by(|a, b| a.key.cmp(&b.key));
    let (files_word, subs) = match lang {
        Lang::En => ("files", "subfolders"),
        Lang::Hu => ("fájl", "almappa"),
    };
    let mut out = String::new();
    for dir in dirs.iter().take(max) {
        if dir.key != "./" {
            out.push_str(lead);
        }
        write!(out, "{}", dir.key).unwrap();
        let head: Vec<&str> = if dir.key == "./" {
            Vec::new()
        } else {
            dir.key.trim_end_matches('/').split('/').collect()
        };
        // a mappa alatti (almappákban álló) fájlok és a közvetlen almappák
        let mut kids: Vec<&str> = Vec::new();
        let mut below = 0usize;
        for (_, parts) in &files {
            if parts.len() > head.len() && parts[..head.len()] == head[..] {
                below += 1;
                let kid = parts[head.len()];
                if !kids.contains(&kid) {
                    kids.push(kid);
                }
            }
        }
        kids.sort_unstable();
        let list = if kids.len() <= 6 {
            format!("{}/", kids.join("/, "))
        } else {
            format!("{}/, … +{}", kids[..4].join("/, "), kids.len() - 4)
        };
        let n = dir.direct.len();
        if n > 0 {
            let word = if n == 1 && matches!(lang, Lang::En) {
                "file"
            } else {
                files_word
            };
            write!(out, "  {n} {word}").unwrap();
            if below > 0 {
                let into = if kids.len() <= 2 {
                    list.clone()
                } else {
                    format!("{} {subs}", kids.len())
                };
                write!(out, " (+{below} in {into})").unwrap();
            }
            write!(out, " — ").unwrap();
            if n <= 6 {
                write!(out, "{}", dir.direct.join(", ")).unwrap();
            } else {
                write!(out, "{}, … +{}", dir.direct[..4].join(", "), n - 4).unwrap();
            }
        } else if below > 0 {
            let k = kids.len();
            let (files_en, subs_en) = (
                if below == 1 { "file" } else { "files" },
                if k == 1 { "subfolder" } else { "subfolders" },
            );
            let line = crate::tfl!(
                lang,
                "{below} {files_en} in {k} {subs_en}: {list}",
                "{below} fájl {k} almappában: {list}"
            );
            write!(out, "  {line}").unwrap();
        }
        out.push('\n');
    }
    if dirs.len() > max {
        let rest = dirs.len() - max;
        out.push_str(&crate::tfl!(
            lang,
            "… +{rest} more folders (a deeper path, or --full)\n",
            "… +{rest} további mappa (mélyebb út, vagy --full)\n"
        ));
    }
    out
}
