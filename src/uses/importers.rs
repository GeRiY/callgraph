//! `find_callers` csak `path`-tal (egy fájl, `uses <fájl>`): ki importálja, regisztrálja és rendereli a fájlt —
//! `.vue`-nál a komponens-használatok (`import`, `register`, `tpl`), `.js` / `.ts`-nél az importálók.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::styles::IMPORT_PATH;
use super::{Item, Kind};
use crate::field::{files_under, rel_path};

/// A vizsgált kiterjesztések.
const EXTS: [&str; 8] = ["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "vue"];
/// Az ennél nagyobb fájl kimarad.
const MAX_BYTES: u64 = 1_000_000;

/// `import Card from …` / `import Card, { x } from …`: az alapértelmezett import helyi neve.
static DEFAULT_BINDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bimport\s+([A-Za-z_$][\w$]*)\s*(?:,|from\b)").expect("binding regex")
});

/// Az út normalizálása: `.` és `..` szegmensek feloldva, `/` elválasztóval.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Az út kiterjesztés nélkül.
fn without_ext(path: &str) -> &str {
    match path.rfind('.') {
        Some(at) if !path[at..].contains('/') => &path[..at],
        _ => path,
    }
}

/// A `spec` import-forrás (az `importer_dir` mappából) a `target` fájlra mutat-e. Relatív forrás pontosan oldódik fel;
/// alias (`@/comp/Card.vue`) a gyökér-relatív út végére illeszkedik.
fn points_at(spec: &str, importer_dir: &str, target: &str) -> bool {
    let noext = without_ext(target);
    let hit = |resolved: &str| {
        resolved == target
            || resolved == noext
            || noext
                .strip_suffix("/index")
                .is_some_and(|dir| dir == resolved)
    };
    if spec.starts_with('.') {
        return hit(&normalize(&format!("{importer_dir}/{spec}")));
    }
    let tail = spec.trim_start_matches(['@', '~', '#', '/']);
    if !tail.contains('/') && !tail.contains('.') {
        return false;
    }
    let ends = |full: &str| full == tail || full.ends_with(&format!("/{tail}"));
    ends(target) || ends(noext)
}

/// Egy Twig-sablon egy hivatkozója: fájl, sor, a hivatkozás fajtája és a sor szövege.
pub(crate) struct TemplateRef {
    pub file: String,
    pub line: u32,
    pub how: &'static str,
    pub text: String,
}

/// Egy Twig-sablon hivatkozói (`extends` / `include` / `embed` / `import` … más sablonokban); a `target` a sablon
/// fájlja vagy neve (`blog/_tags.html.twig`).
pub(crate) fn template_refs(root: &Path, target: &str) -> Vec<TemplateRef> {
    let wanted = if root.join(target).is_file() {
        crate::lang::twig::view_name(target)
    } else {
        target.trim_start_matches('/').to_owned()
    };
    let mut out = Vec::new();
    let mut files = files_under(root, &["twig"]);
    files.sort();
    for path in files {
        let file = rel_path(root, &path);
        if file == target || std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for found in crate::lang::twig::view_refs(&file, &text) {
            if found.view != wanted {
                continue;
            }
            let shown = text
                .lines()
                .nth(found.line.saturating_sub(1) as usize)
                .unwrap_or_default();
            out.push(TemplateRef {
                file: file.clone(),
                line: found.line,
                how: found.how,
                text: shown.trim().chars().take(100).collect(),
            });
        }
    }
    out
}

fn templates(root: &Path, target: &str) -> Vec<Item> {
    template_refs(root, target)
        .into_iter()
        .map(|found| Item {
            kind: Kind::Import,
            file: found.file,
            line: found.line,
            text: found.text,
            unsure: false,
        })
        .collect()
}

/// A fájl importálói és (komponensnél) használatai.
pub(super) fn run(root: &Path, target: &str) -> Vec<Item> {
    let target = normalize(target);
    if target.ends_with(".twig") {
        return templates(root, &target);
    }
    let stem = Path::new(&target)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut items = Vec::new();
    for path in files_under(root, &EXTS) {
        let file = rel_path(root, &path);
        if file == target || std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        if !text.contains(stem.as_str()) && stem != "index" {
            continue;
        }
        let dir = file.rsplit_once('/').map_or("", |(dir, _)| dir);
        for (index, line) in text.lines().enumerate() {
            let hit = IMPORT_PATH
                .captures_iter(line)
                .any(|c| points_at(&c[1], dir, &target));
            if !hit {
                continue;
            }
            let shown: String = line.trim().chars().take(100).collect();
            items.push(Item {
                kind: Kind::Import,
                file: file.clone(),
                line: index as u32 + 1,
                text: shown,
                unsure: false,
            });
            // a helyi név használatai ugyanabban a fájlban: regisztráció, template-tag, példányosítás
            let Some(binding) = DEFAULT_BINDING.captures(line).map(|c| c[1].to_owned()) else {
                continue;
            };
            for event in super::js::scan(&path, &text, &binding, false, None, true) {
                if matches!(event.kind, Kind::Register | Kind::Tpl | Kind::New) {
                    items.push(Item {
                        kind: event.kind,
                        file: file.clone(),
                        line: event.line,
                        text: event.text,
                        unsure: false,
                    });
                }
            }
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_and_alias_sources_resolve_to_the_target() {
        let target = "src/comp/Card.vue";
        assert!(points_at("../comp/Card.vue", "src/pages", target));
        assert!(points_at("./Card", "src/comp", target));
        assert!(points_at("@/comp/Card.vue", "src/pages", target));
        assert!(!points_at("../comp/XyzCard.vue", "src/pages", target));
        assert!(!points_at("vue", "src/pages", target));
        assert!(points_at("./widgets", "src", "src/widgets/index.ts"));
    }
}
