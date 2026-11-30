//! A `field` nézet frontend-oldala: szó-határos szöveg-keresés a `resources/js` azon fájljaiban, amelyek a modellre
//! hivatkoznak (a nevével az útban vagy a szövegben: `Client`, `client`, `clients`, `ClientController`). Egy
//! előfordulás fajtái: TS típus tulajdonsága (`type Client`), a `useForm({..})` kulcsa, `v-model`, tulajdonság-olvasás
//! (`client.phone`, `props.client.phone`). Biztos az, ami szerkezetileg a modellhez köthető: a modell nevű típus (és
//! amit az `extends` / `&` útján örököl), a modell nevű változó, és az űrlap akkor, ha a fájl a modellé (a neve vagy a
//! mappája szerint), vagy a modell controllerére / route-jára hivatkozik; a többi csak szöveg-egyezés (`?`). Ha egy
//! fájlban van biztos hely, a bizonytalanok kimaradnak (zaj: `id="phone"`).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::php::{camel, studly};
use super::{
    Hit, Owner, Site, files_under, find_word, is_ident_byte, line_of, name_owner, rel_path,
};
use crate::core::srcscan::{self, Dialect};
use crate::packages::frameworks::laravel::{plural, snake};

/// A frontend-fájlok kiterjesztései.
const EXTS: [&str; 5] = ["vue", "ts", "tsx", "js", "jsx"];
/// A `useForm<..>(` generikus paramétere legfeljebb ennyi bájt.
const MAX_GENERIC: usize = 300;
/// A frontend gyökere; az út-szakaszok vizsgálata ez után indul.
const FRONT_DIR: &str = "resources/js";
/// Az első út-szakaszként ezek a mappanevek nem modellt jelölnek (a `Page` modell nem birtokolja a `pages/` mappát).
const GENERIC_DIRS: [&str; 6] = [
    "pages",
    "components",
    "layouts",
    "types",
    "composables",
    "stores",
];

/// A frontend találatai.
pub(super) struct FrontHits {
    /// Fájlonként a helyek; a biztos fájlok elöl.
    pub hits: Vec<Hit>,
    /// A modell nevű TS típusok (`fájl:sor`), amelyekben a mező nincs meg (az örökölt típusokban sem).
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
    /// Az ismert modellnevek (a hosszabb, ezt tartalmazó modell neve nem ezé a modellé: `PhotoAlbum`).
    models: Vec<String>,
    /// A modell route-jára mutató szöveg: `'work-orders.store'` route-név vagy `/work-orders` URL.
    route: Option<Regex>,
}

impl Names {
    fn of(model: &str, models: &[String]) -> Self {
        let camel = camel(model);
        let snake = snake(model);
        let kebab = snake.replace('_', "-");
        let plurals = [plural(&camel), plural(&snake), plural(&kebab)];
        let mut words = plurals.to_vec();
        words.extend([snake, kebab, camel.clone()]);
        words.sort();
        words.dedup();
        let any = |words: &[String]| {
            words
                .iter()
                .map(|word| regex::escape(word))
                .collect::<Vec<_>>()
                .join("|")
        };
        // route-név (csak többes számú alak; az egyes számú `'client.name'` jellemzően fordítási kulcs):
        // `'clients.store'` (a beágyazott `'clients.cars.store'` másé); URL: `/clients'`, `/clients/' + id`,
        // `/clients/${id}`, `/clients/{client}/edit`
        let mut pattern = String::from(r#"['"`](?:"#);
        pattern.push_str(&any(&plurals));
        pattern.push_str(r#")\.[A-Za-z_-]+['"`]|/(?:"#);
        pattern.push_str(&any(&words));
        pattern.push_str(r#")(?:/(?:\$\{[^}]*\}|\{[^}]*\}|:\w+)?)?(?:/edit)?['"`?]"#);
        Self {
            studly: model.to_owned(),
            camel,
            words,
            path_key: model.to_lowercase(),
            models: models.to_vec(),
            route: Regex::new(&pattern).ok(),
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

    /// A név (típus, fájlnév-tő, controller) viszonya a modellhez.
    fn owner(&self, name: &str) -> Owner {
        name_owner(name, &self.studly, &self.models)
    }

    /// A lánc egy tagja a modell példánya-e (`client`).
    fn is_model(&self, part: &str) -> bool {
        part.eq_ignore_ascii_case(&self.camel)
    }

    /// A fájl űrlapjai ehhez a modellhez tartoznak-e: az út egy szakasza a modellé (`pages/Clients/Edit.vue`,
    /// `work-orders/`, `ClientFormDialog.vue`), vagy a szöveg a modell controllerére (`ClientController`) / route-jára
    /// (`'clients.store'`, `/clients`) hivatkozik.
    fn owns_forms(&self, rel: &str, text: &str) -> bool {
        let inner = rel
            .strip_prefix(FRONT_DIR)
            .unwrap_or(rel)
            .trim_start_matches('/');
        let by_path = inner.split('/').enumerate().any(|(index, segment)| {
            let segment = segment.split('.').next().unwrap_or(segment);
            let lower = segment.to_ascii_lowercase();
            let generic = index == 0 && GENERIC_DIRS.contains(&lower.as_str());
            !generic && self.owner(&studly(&segment.replace('-', "_"))) == Owner::Mine
        });
        by_path
            || self.posts_to_controller(text)
            || self
                .route
                .as_ref()
                .is_some_and(|route| route.is_match(text))
    }

    /// Van-e a szövegben a modell controllere (`ClientController`, `Admin/ClientsController`; a `ClientCarController`
    /// csak akkor, ha nincs `ClientCar` modell).
    fn posts_to_controller(&self, text: &str) -> bool {
        const SUFFIX: &str = "Controller";
        let bytes = text.as_bytes();
        text.match_indices(SUFFIX).any(|(at, _)| {
            let start = bytes[..at]
                .iter()
                .rposition(|b| !is_ident_byte(*b))
                .map_or(0, |before| before + 1);
            self.owner(&text[start..at]) == Owner::Mine
        })
    }
}

/// A lánc tagja űrlap-e (`form`, `editForm`).
fn is_form(part: &str) -> bool {
    part == "form" || part.ends_with("Form")
}

/// Egy `interface X { .. }` / `type X = { .. }` törzse: a kapcsos zárójelek bájt-helye, a típus neve és a szülők
/// (`extends A, B`, `= A & { .. }`, `{ .. } & A`).
struct TypeSpan {
    from: usize,
    to: usize,
    name: String,
    parents: Vec<String>,
}

/// A szövegrész azonosítói (a szülő-típusok jelöltjei; az `extends` kulcsszó nélkül).
fn identifiers(text: &str) -> Vec<String> {
    static IDENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[A-Za-z_]\w*").expect("valid regex"));
    IDENT
        .find_iter(text)
        .map(|found| found.as_str())
        .filter(|name| *name != "extends")
        .map(str::to_owned)
        .collect()
}

fn type_spans(text: &str) -> Vec<TypeSpan> {
    static TYPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:interface|type)\s+([A-Za-z_]\w*)([^{;\n]*)\{").expect("valid regex")
    });
    TYPE.captures_iter(text)
        .filter_map(|found| {
            let from = found.get(0)?.end() - 1;
            let to = srcscan::matching(text, from, text.len(), Dialect::Js)?;
            let mut parents = identifiers(found.get(2).map_or("", |header| header.as_str()));
            // a törzs utáni metszet: `type X = { .. } & Address;`
            let tail = text
                .get(to + 1..)
                .and_then(|rest| rest.lines().next())
                .unwrap_or("")
                .trim_start();
            if tail.starts_with('&') {
                parents.extend(identifiers(tail.split(['{', ';']).next().unwrap_or("")));
            }
            Some(TypeSpan {
                from,
                to,
                name: found[1].to_owned(),
                parents,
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

/// Egy fájl a besoroláshoz: a modell névalakjai, a fájl típus- és űrlap-tartományai, és hogy az űrlapjai a modellé-e.
struct FileCtx<'a> {
    names: &'a Names,
    types: &'a [TypeSpan],
    forms: &'a [(usize, usize)],
    forms_owned: bool,
}

/// A `pos` helyen álló előfordulás fajtája: `(címke, bizonytalan-e)`; `None`: nem érintési pont (próza, egy másik
/// azonosító része, az űrlap hibaüzenete, egy másik modell típusa).
fn classify(text: &str, pos: usize, field: &str, ctx: &FileCtx<'_>) -> Option<(String, bool)> {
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
        // a modell nevű változó mindig biztos; az űrlap csak akkor, ha a fájl űrlapjai ezé a modellé
        let owned = chain
            .split('.')
            .any(|part| ctx.names.is_model(part) || (ctx.forms_owned && is_form(part)));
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
    let in_form = ctx.forms.iter().any(|(from, to)| *from < pos && pos < *to);
    // az űrlapban a rövidített kulcs is számít: `useForm({ name, phone })`
    let shorthand = quote.is_none()
        && in_form
        && (rest.trim().is_empty() || rest.trim_start().starts_with([',', '}']));
    if in_form && (is_key || shorthand) {
        return Some(("useForm".to_owned(), !ctx.forms_owned));
    }
    if is_key {
        // a legbelső típus-törzs (a későbbi kezdetű), amiben a kulcs áll
        let inside = ctx
            .types
            .iter()
            .rev()
            .find(|span| span.from < pos && pos < span.to);
        return match inside {
            Some(span) => match ctx.names.owner(&span.name) {
                // egy másik (hosszabb nevű) modell típusa: `PhotoAlbumForm` nem a `Photo`-é
                Owner::Other => None,
                owner => Some((format!("type {}", span.name), owner != Owner::Mine)),
            },
            None => Some(("key".to_owned(), true)),
        };
    }
    quote.map(|_| (format!("'{field}'"), true))
}

/// A fájl helyei: címkénként az első sor (az ismétlődés `xN`); ha van biztos hely, csak azok.
fn sites(
    text: &str,
    field: &str,
    names: &Names,
    types: &[TypeSpan],
    forms_owned: bool,
) -> Vec<Site> {
    let forms = form_spans(text);
    let ctx = FileCtx {
        names,
        types,
        forms: &forms,
        forms_owned,
    };
    let mut found: Vec<(Site, usize)> = Vec::new();
    let mut at = 0;
    while let Some(pos) = find_word(text, field, at) {
        at = pos + field.len();
        let Some((label, unsure)) = classify(text, pos, field, &ctx) else {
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

/// Egy TS típus a projektben: a neve, benne van-e a mező, és a szülei.
struct TypeDef {
    name: String,
    has_field: bool,
    parents: Vec<String>,
}

/// A `start` típusnevek és minden ősük (az `extends` / `&` láncon, a bejárt típusok között).
fn ancestors(defs: &[TypeDef], start: &[String]) -> HashSet<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: Vec<&str> = start.iter().map(String::as_str).collect();
    while let Some(name) = queue.pop() {
        if !seen.insert(name.to_owned()) {
            continue;
        }
        for def in defs.iter().filter(|def| def.name == name) {
            queue.extend(def.parents.iter().map(String::as_str));
        }
    }
    seen
}

/// A `type X` / `type X xN` címke típusneve.
fn type_label(label: &str) -> Option<&str> {
    label.strip_prefix("type ")?.split(' ').next()
}

/// A `resources/js` modellre hivatkozó fájljaiban a mező helyei, és a modell nevű TS típusok, amelyekből hiányzik
/// (`models`: az ismert modellnevek, a névegyezés szó-határához).
pub(super) fn scan(root: &Path, model: &str, models: &[String], field: &str) -> FrontHits {
    let names = Names::of(model, models);
    let mut out = FrontHits {
        hits: Vec::new(),
        type_gaps: Vec::new(),
    };
    // minden bejárt fájl típusai (az öröklés fájlokon átível: `interface Client extends Address`)
    let mut defs: Vec<TypeDef> = Vec::new();
    // a modell nevű típusok, amelyek törzsében nincs meg a mező: `(fájl:sor, szülők)`
    let mut gaps: Vec<(String, Vec<String>)> = Vec::new();
    let mut model_parents: Vec<String> = Vec::new();
    for path in files_under(&root.join(FRONT_DIR), &EXTS) {
        let Ok(text) = crate::io::read_source_lossy(&path) else {
            continue;
        };
        let rel = rel_path(root, &path);
        let types = if text.contains("interface") || text.contains("type ") {
            type_spans(&text)
        } else {
            Vec::new()
        };
        for span in &types {
            let has_field = find_word(&text[span.from..span.to], field, 0).is_some();
            if span.name == model {
                model_parents.extend(span.parents.iter().cloned());
                if !has_field {
                    gaps.push((
                        format!("{rel}:{}", line_of(&text, span.from)),
                        span.parents.clone(),
                    ));
                }
            }
            defs.push(TypeDef {
                name: span.name.clone(),
                has_field,
                parents: span.parents.clone(),
            });
        }
        if !names.relevant(&rel, &text) || find_word(&text, field, 0).is_none() {
            continue;
        }
        let forms_owned = names.owns_forms(&rel, &text);
        let found = sites(&text, field, &names, &types, forms_owned);
        if !found.is_empty() {
            out.hits.push(Hit {
                file: rel,
                sites: found,
            });
        }
    }
    // a hiány csak akkor hiány, ha a mező az örökölt típusokban sincs meg
    let inherited_field = |parents: &[String]| {
        let line = ancestors(&defs, parents);
        defs.iter()
            .any(|def| def.has_field && line.contains(&def.name))
    };
    out.type_gaps = gaps
        .into_iter()
        .filter(|(_, parents)| !inherited_field(parents))
        .map(|(place, _)| place)
        .collect();
    // amit a modell típusa örököl (`Address`), annak a tulajdonsága a modellé: biztos találat
    let line = ancestors(&defs, &model_parents);
    for hit in &mut out.hits {
        let mut promoted = false;
        for site in &mut hit.sites {
            if site.unsure && type_label(&site.label).is_some_and(|name| line.contains(name)) {
                site.unsure = false;
                promoted = true;
            }
        }
        if promoted {
            hit.sites.retain(|site| !site.unsure);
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

    fn labels_in(text: &str, field: &str, names: &Names, forms_owned: bool) -> Vec<String> {
        let types = type_spans(text);
        sites(text, field, names, &types, forms_owned)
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

    /// A modell saját fájljában (az űrlapok a modellé), más ismert modell nélkül.
    fn labels(text: &str, field: &str, model: &str) -> Vec<String> {
        labels_in(text, field, &Names::of(model, &[]), true)
    }

    #[test]
    fn a_model_is_referenced_by_path_or_by_name() {
        let names = Names::of("WorkOrder", &[]);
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

    #[test]
    fn a_form_is_certain_only_in_the_models_own_file() {
        let vue = "<script setup>\nconst form = useForm({\n    title: '',\n});\n</script>\n<template>\n    <input v-model=\"form.title\" />\n</template>\n";
        let names = Names::of("Photo", &["Photo".to_owned(), "PhotoAlbum".to_owned()]);
        // más modell űrlapja: csak szöveg-egyezés
        assert_eq!(
            labels_in(vue, "title", &names, false),
            ["3 useForm?", "7 v-model form.title?"]
        );
        assert_eq!(
            labels_in(vue, "title", &names, true),
            ["3 useForm", "7 v-model form.title"]
        );
        // a modell nevű változó az űrlaptól függetlenül biztos
        let read =
            "<template>\n    <b>{{ photo.title }}</b>\n    <i>{{ form.title }}</i>\n</template>\n";
        assert_eq!(labels_in(read, "title", &names, false), ["2 photo.title"]);
    }

    #[test]
    fn form_ownership_comes_from_the_path_the_controller_or_the_route() {
        let models = ["Photo".to_owned(), "PhotoAlbum".to_owned()];
        let names = Names::of("Photo", &models);
        // az út egy szakasza a modellé
        assert!(names.owns_forms("resources/js/pages/Photos/Edit.vue", ""));
        assert!(names.owns_forms("resources/js/components/PhotoForm.vue", ""));
        assert!(names.owns_forms("resources/js/pages/manage/photos/edit.vue", ""));
        // a hosszabb nevű modell mappája / fájlja nem
        assert!(!names.owns_forms("resources/js/pages/PhotoAlbums/Edit.vue", ""));
        assert!(!names.owns_forms("resources/js/pages/photo-albums/Edit.vue", ""));
        let page = "resources/js/pages/Gallery/Edit.vue";
        assert!(!names.owns_forms(page, "import PhotoAlbum"));
        // a modell controllere vagy route-ja a szövegben
        for mine in [
            "import { store } from '@/actions/App/Http/Controllers/PhotoController';",
            "form.post(route('photos.store'))",
            "form.put('/manage/photos/' + props.id)",
            "form.put(`/photos/${props.photo.id}`)",
        ] {
            assert!(names.owns_forms(page, mine), "{mine}");
        }
        for other in [
            "import PhotoAlbumController from '@/actions/PhotoAlbumController';",
            "form.post(route('photos.albums.store'))",
            "form.post('/photo-albums')",
            "t('photo.title')",
        ] {
            assert!(!names.owns_forms(page, other), "{other}");
        }
        // az általános mappanév nem modell
        let page_model = Names::of("Page", &[]);
        assert!(!page_model.owns_forms("resources/js/pages/Gallery/Edit.vue", ""));
        assert!(page_model.owns_forms("resources/js/pages/Pages/Edit.vue", ""));
    }

    #[test]
    fn a_longer_models_type_is_not_this_models_type() {
        let ts = "export type ManagePhotoAlbumListItem = {\n    title: string;\n};\nexport type ManagePhotoItem = {\n    title: string;\n};\nexport interface Photography {\n    title: string;\n}\n";
        let names = Names::of("Photo", &["Photo".to_owned(), "PhotoAlbum".to_owned()]);
        // `PhotoAlbum…` másik modellé (kimarad), a `Photography` csak részszöveg (ha lenne magában, `?`)
        assert_eq!(
            labels_in(ts, "title", &names, false),
            ["5 type ManagePhotoItem"]
        );
        let loose = "export interface Photography {\n    title: string;\n}\n";
        assert_eq!(
            labels_in(loose, "title", &names, false),
            ["2 type Photography?"]
        );
    }

    #[test]
    fn type_parents_come_from_extends_and_intersections() {
        let ts = "export interface Client extends Address, Timestamps {\n    id: number;\n}\nexport type Site = Address & {\n    name: string;\n};\nexport type Depot = {\n    code: string;\n} & Address;\nexport interface Plain {\n    a: string;\n}\n";
        let parents: Vec<(String, Vec<String>)> = type_spans(ts)
            .into_iter()
            .map(|span| (span.name, span.parents))
            .collect();
        let list = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        assert_eq!(
            parents,
            [
                ("Client".to_owned(), list(&["Address", "Timestamps"])),
                ("Site".to_owned(), list(&["Address"])),
                ("Depot".to_owned(), list(&["Address"])),
                ("Plain".to_owned(), list(&[])),
            ]
        );
        let def = |name: &str, has_field: bool, parents: &[&str]| TypeDef {
            name: name.to_owned(),
            has_field,
            parents: list(parents),
        };
        // a lánc több szintű, és a körkörös hivatkozás sem akad el
        let defs = [
            def("Client", false, &["Address"]),
            def("Address", false, &["Geo"]),
            def("Geo", true, &["Client"]),
            def("Other", true, &[]),
        ];
        let line = ancestors(&defs, &list(&["Address"]));
        assert!(line.contains("Address") && line.contains("Geo") && line.contains("Client"));
        assert!(!line.contains("Other"));
        assert_eq!(type_label("type Address x2"), Some("Address"));
        assert_eq!(type_label("useForm"), None);
    }
}
