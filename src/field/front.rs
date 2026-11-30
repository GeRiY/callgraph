//! A `field` nézet frontend-oldala: szó-határos szöveg-keresés a `resources/js` azon fájljaiban, amelyek a modellre
//! hivatkoznak (a nevével az útban vagy a szövegben: `Client`, `client`, `clients`, `ClientController`). Egy
//! előfordulás fajtái: TS típus tulajdonsága (`type Client`), a `useForm({..})` kulcsa, `v-model`, tulajdonság-olvasás
//! (`client.phone`, `props.client.phone`). Biztos az, ami szerkezetileg a modellhez köthető (a modell nevű típus, az
//! űrlap, a modell nevű változó); a többi csak szöveg-egyezés (`?`). Ha egy fájlban van biztos hely, a bizonytalanok
//! kimaradnak (zaj: `id="phone"`).

use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::php::camel;
use super::{Hit, Site, files_under, find_word, line_of, rel_path};
use crate::core::srcscan::{self, Dialect};
use crate::packages::frameworks::laravel::{plural, snake};

/// A frontend-fájlok kiterjesztései.
const EXTS: [&str; 5] = ["vue", "ts", "tsx", "js", "jsx"];
/// A `useForm<..>(` generikus paramétere legfeljebb ennyi bájt.
const MAX_GENERIC: usize = 300;

/// A frontend találatai.
pub(super) struct FrontHits {
    /// Fájlonként a helyek; a biztos fájlok elöl.
    pub hits: Vec<Hit>,
    /// A modell nevű TS típusok (`fájl:sor`), amelyekben a mező nincs meg.
    pub type_gaps: Vec<String>,
}

/// A modell névalakjai a hivatkozás-kereséshez.
struct Names {
    /// `WorkOrder`: részszövegként keresve (`WorkOrderController`, `WorkOrderForm` is találat).
    studly: String,
    /// `workOrder`: a modell-példány szokásos változóneve.
    camel: String,
    /// Egész szóként keresett alakok: `workOrder`, `workOrders`, `work_order`, `work_orders`, `work-order`, `work-orders`.
    words: Vec<String>,
    /// `workorder`: az út kisbetűs, elválasztók nélküli alakjában keresve.
    path_key: String,
}

impl Names {
    fn of(model: &str) -> Self {
        let camel = camel(model);
        let snake = snake(model);
        let kebab = snake.replace('_', "-");
        let mut words = vec![
            plural(&camel),
            plural(&snake),
            plural(&kebab),
            snake,
            kebab,
            camel.clone(),
        ];
        words.sort();
        words.dedup();
        Self {
            studly: model.to_owned(),
            camel,
            words,
            path_key: model.to_lowercase(),
        }
    }

    /// A fájl hivatkozik-e a modellre (az útja vagy a szövege szerint).
    fn relevant(&self, rel: &str, text: &str) -> bool {
        rel.to_lowercase()
            .replace(['-', '_'], "")
            .contains(&self.path_key)
            || text.contains(&self.studly)
            || self
                .words
                .iter()
                .any(|word| find_word(text, word, 0).is_some())
    }

    /// A lánc egy tagja a modell példánya vagy egy űrlap-e (`client`, `form`, `editForm`).
    fn is_owner(&self, part: &str) -> bool {
        part.eq_ignore_ascii_case(&self.camel) || part == "form" || part.ends_with("Form")
    }
}

/// Egy `interface X { .. }` / `type X = { .. }` törzse: a kapcsos zárójelek bájt-helye és a típus neve.
struct TypeSpan {
    from: usize,
    to: usize,
    name: String,
}

fn type_spans(text: &str) -> Vec<TypeSpan> {
    static TYPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:interface|type)\s+([A-Za-z_]\w*)[^{;\n]*\{").expect("valid regex")
    });
    TYPE.captures_iter(text)
        .filter_map(|found| {
            let from = found.get(0)?.end() - 1;
            let to = srcscan::matching(text, from, text.len(), Dialect::Js)?;
            Some(TypeSpan {
                from,
                to,
                name: found[1].to_owned(),
            })
        })
        .collect()
}

/// A `useForm(..)` / `useForm<T>(..)` hívások argumentum-tartományai (a zárójelek bájt-helye).
fn form_spans(text: &str) -> Vec<(usize, usize)> {
    const NAME: &str = "useForm";
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(pos) = find_word(text, NAME, at) {
        at = pos + NAME.len();
        let rest = &text[at..];
        let open = if rest.starts_with('(') {
            Some(at)
        } else if rest.starts_with('<') {
            rest.find(">(")
                .filter(|gap| *gap <= MAX_GENERIC)
                .map(|gap| at + gap + 1)
        } else {
            None
        };
        if let Some(open) = open
            && let Some(close) = srcscan::matching(text, open, text.len(), Dialect::Js)
        {
            out.push((open, close));
        }
    }
    out
}

/// A `pos` helyen álló előfordulás fajtája: `(címke, bizonytalan-e)`; `None`: nem érintési pont (próza, egy másik
/// azonosító része, az űrlap hibaüzenete).
fn classify(
    text: &str,
    pos: usize,
    field: &str,
    names: &Names,
    types: &[TypeSpan],
    forms: &[(usize, usize)],
) -> Option<(String, bool)> {
    let end = pos + field.len();
    let line_start = text[..pos].rfind('\n').map_or(0, |at| at + 1);
    let before = &text[line_start..pos];
    let after = text[end..].lines().next().unwrap_or("");

    // tulajdonság-olvasás: `client.phone`, `props.client?.phone`, `v-model="form.phone"`
    if let Some(owner) = before.strip_suffix('.') {
        let owner = owner.strip_suffix('?').unwrap_or(owner);
        let raw = owner
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$' | '?')))
            .next()
            .unwrap_or("");
        let chain = raw.replace('?', "");
        let chain = chain.trim_matches('.');
        if chain.is_empty() {
            return Some((format!(".{field}"), true));
        }
        // az űrlap hibaüzenete (`form.errors.phone`) a mező származéka, nem külön érintési pont
        if chain.split('.').any(|part| part == "errors") {
            return None;
        }
        let prefix = &owner[..owner.len() - raw.len()];
        let v_model = prefix
            .strip_suffix(['"', '\''])
            .and_then(|attr| attr.strip_suffix('='))
            .and_then(|attr| attr.rsplit(char::is_whitespace).next())
            .is_some_and(|attr| attr.starts_with("v-model"));
        let owned = chain.split('.').any(|part| names.is_owner(part));
        let label = if v_model {
            format!("v-model {chain}.{field}")
        } else {
            format!("{chain}.{field}")
        };
        return Some((label, !owned));
    }

    // idézőjelben: csak a pontos `'phone'` számít (a `'phone number'` próza)
    let quote = before
        .chars()
        .next_back()
        .filter(|c| matches!(*c, '\'' | '"' | '`'));
    let rest = match quote {
        Some(quote) => after.strip_prefix(quote)?,
        None => after,
    };
    let is_key = (rest.starts_with(':') && !rest.starts_with("::")) || rest.starts_with("?:");
    let in_form = forms.iter().any(|(from, to)| *from < pos && pos < *to);
    // az űrlapban a rövidített kulcs is számít: `useForm({ name, phone })`
    let shorthand = quote.is_none()
        && in_form
        && (rest.trim().is_empty() || rest.trim_start().starts_with([',', '}']));
    if in_form && (is_key || shorthand) {
        return Some(("useForm".to_owned(), false));
    }
    if is_key {
        // a legbelső típus-törzs (a későbbi kezdetű), amiben a kulcs áll
        let inside = types
            .iter()
            .rev()
            .find(|span| span.from < pos && pos < span.to);
        return Some(match inside {
            Some(span) => (
                format!("type {}", span.name),
                !span.name.contains(&names.studly),
            ),
            None => ("key".to_owned(), true),
        });
    }
    quote.map(|_| (format!("'{field}'"), true))
}

/// A fájl helyei: címkénként az első sor (az ismétlődés `xN`); ha van biztos hely, csak azok.
fn sites(text: &str, field: &str, names: &Names, types: &[TypeSpan]) -> Vec<Site> {
    let forms = form_spans(text);
    let mut found: Vec<(Site, usize)> = Vec::new();
    let mut at = 0;
    while let Some(pos) = find_word(text, field, at) {
        at = pos + field.len();
        let Some((label, unsure)) = classify(text, pos, field, names, types, &forms) else {
            continue;
        };
        match found.iter().position(|(site, _)| site.label == label) {
            Some(index) => found[index].1 += 1,
            None => found.push((
                Site {
                    line: line_of(text, pos),
                    label,
                    unsure,
                },
                1,
            )),
        }
    }
    if found.iter().any(|(site, _)| !site.unsure) {
        found.retain(|(site, _)| !site.unsure);
    }
    found
        .into_iter()
        .map(|(mut site, count)| {
            if count > 1 {
                let _ = write!(site.label, " x{count}");
            }
            site
        })
        .collect()
}

/// A `resources/js` modellre hivatkozó fájljaiban a mező helyei, és a modell nevű TS típusok, amelyekből hiányzik.
pub(super) fn scan(root: &Path, model: &str, field: &str) -> FrontHits {
    let names = Names::of(model);
    let mut out = FrontHits {
        hits: Vec::new(),
        type_gaps: Vec::new(),
    };
    for path in files_under(&root.join("resources/js"), &EXTS) {
        let Ok(text) = crate::io::read_source_lossy(&path) else {
            continue;
        };
        let rel = rel_path(root, &path);
        if !names.relevant(&rel, &text) {
            continue;
        }
        let types = type_spans(&text);
        for span in types.iter().filter(|span| span.name == model) {
            if find_word(&text[span.from..span.to], field, 0).is_none() {
                out.type_gaps
                    .push(format!("{rel}:{}", line_of(&text, span.from)));
            }
        }
        if find_word(&text, field, 0).is_none() {
            continue;
        }
        let found = sites(&text, field, &names, &types);
        if !found.is_empty() {
            out.hits.push(Hit {
                file: rel,
                sites: found,
            });
        }
    }
    // a biztos fájlok elöl (stabil rendezés: azon belül út szerint)
    out.hits
        .sort_by_key(|hit| hit.sites.iter().all(|site| site.unsure));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(text: &str, field: &str, model: &str) -> Vec<String> {
        let names = Names::of(model);
        let types = type_spans(text);
        sites(text, field, &names, &types)
            .into_iter()
            .map(|site| {
                format!(
                    "{} {}{}",
                    site.line,
                    site.label,
                    if site.unsure { "?" } else { "" }
                )
            })
            .collect()
    }

    #[test]
    fn a_model_is_referenced_by_path_or_by_name() {
        let names = Names::of("WorkOrder");
        assert!(names.relevant("resources/js/pages/work-orders/Index.vue", ""));
        assert!(names.relevant("resources/js/x.ts", "import WorkOrderForm from './F.vue'"));
        assert!(names.relevant("resources/js/x.ts", "const workOrders = []"));
        assert!(names.relevant("resources/js/x.ts", "route('work-orders.index')"));
        assert!(!names.relevant("resources/js/x.ts", "const orders = []; network_order()"));
    }

    #[test]
    fn classifies_types_forms_models_and_reads() {
        let ts = "export interface Client {\n    id: number;\n    phone: string | null;\n}\nexport type Other = {\n    phone?: string;\n};\n";
        assert_eq!(labels(ts, "phone", "Client"), ["3 type Client"]);
        let vue = "<script setup lang=\"ts\">\nimport { useForm } from '@inertiajs/vue3';\nconst form = useForm({\n    name: '',\n    phone: props.client?.phone ?? '',\n});\n</script>\n<template>\n    <input id=\"phone\" v-model=\"form.phone\" />\n    <p>{{ form.errors.phone }}</p>\n    <span>{{ item.phone }}</span>\n</template>\n";
        assert_eq!(
            labels(vue, "phone", "Client"),
            ["5 useForm", "5 props.client.phone", "9 v-model form.phone"]
        );
    }

    #[test]
    fn text_only_matches_are_uncertain_and_prose_is_dropped() {
        let vue = "<template>\n    <label for=\"phone\">Your phone number</label>\n    <td>{{ row.phone }}</td>\n    <td>{{ row.phone }}</td>\n    <input id=\"client-phone\" />\n</template>\n";
        assert_eq!(
            labels(vue, "phone", "Client"),
            ["2 'phone'?", "3 row.phone x2?"]
        );
    }
}
