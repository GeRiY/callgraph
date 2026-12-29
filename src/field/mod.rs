//! `callgraph field <Modell>.<mező>`: egy Eloquent-mező minden érintési pontja egy rövid listában (legfeljebb ~15
//! sor, érintési pontonként egy sor `fájl:sor`-ral) — egyben ellenőrzőlista egy testvér-mező felvételéhez / egy mező
//! átnevezéséhez. Fajtánként: migrációs oszlop (típussal), modell (`$fillable` / `$guarded` / `$hidden` / casts /
//! accessor), validációs szabály (a `validation` nézet forrás-olvasójával: `rule_sources`), API Resource kulcs,
//! factory / seeder kulcs, frontend (TS típus, `useForm`, `v-model`, tulajdonság-olvasás).
//!
//! Nem épít projekt-gráfot: a Laravel konvenció szerinti mappákat olvassa (`app/`, `database/`, `resources/js/`), ezért
//! gyors hideg indulásnál is. A PHP-oldal szerkezeti (a tömb, amiben a kulcs áll, ismert), a frontend szó-határos
//! szöveg-keresés a modellre hivatkozó fájlokban; ami csak szöveg szerint egyezik, `?` jelet kap. Egy fájl vagy
//! típus neve akkor a modellé, ha a modell neve egész StudlyCase szó-sorozatként áll benne, és nem egy hosszabb nevű
//! ismert modell része (`Photo`: `StorePhotoRequest` igen, `PhotoAlbumRequest` nem). Az utolsó (`missing:`) sor csak
//! akkor jelenik meg, ha valami várt hiányzik; ha egyetlen biztos érintési pont sincs, a válasz egy sor. A modell-lista
//! mellé a mező PHP-írásai és -olvasásai is (`access`).
//!
//! Nem Laravel-projektben, vagy ha az osztály nem Laravel-modell: általános PHP-osztály mód (`access::report`) — a mező
//! deklarációja, írásai (`=`, `.=`, `[]=`, `++`, `unset` …) és olvasásai metódusonként.

pub(crate) mod access;
mod flow;
mod front;
mod php;

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Egy fájlban legfeljebb ennyi hely íródik ki (a többi `+N`).
const MAX_SITES: usize = 4;
/// Fajtánként legfeljebb ennyi fájl-sor (a többi `+N files` az utolsó sor végén).
const MAX_MIGRATIONS: usize = 2;
const MAX_RULES: usize = 3;
const MAX_PER_KIND: usize = 2;
const MAX_FRONT: usize = 5;
/// Ennyi fájlnál a bejárás megáll (védőkorlát óriási mappákra).
const MAX_FILES: usize = 4000;
/// A „nincs találat” válaszban legfeljebb ennyi ismert (`$fillable`) mezőnév.
const MAX_KNOWN: usize = 12;
/// Ezekbe a mappákba a bejárás nem megy be.
const SKIP_DIRS: [&str; 4] = ["node_modules", "vendor", "storage", "dist"];
/// A keretrendszer kezelte oszlopok: ezekhez nem vár `$fillable` elemet, validációs szabályt és factory-kulcsot.
const AUTO_COLUMNS: [&str; 5] = [
    "id",
    "created_at",
    "updated_at",
    "deleted_at",
    "remember_token",
];

/// A parancs használata (a CLI és a hibaüzenet közös szövege).
pub(crate) fn usage() -> &'static str {
    crate::t!(
        "callgraph field <Class>.<field> [--project <alias|dir>]  (where a PHP class field is declared, written (=, .=, []=, ++, unset …) and read, per method; for a Laravel model also every touchpoint: migration column, model fillable / casts / accessor, validation rules, API Resource, factory, TS types and Vue forms; ? = uncertain match; last line: what is missing; e.g. field Client.phone)",
        "callgraph field <Osztály>.<mező> [--project <alias|mappa>]  (hol deklarált, hol írják (=, .=, []=, ++, unset …) és olvassák egy PHP-osztály mezőjét, metódusonként; Laravel-modellnél minden érintési pontja is: migrációs oszlop, modell fillable / casts / accessor, validációs szabályok, API Resource, factory, TS-típusok és Vue-űrlapok; ? = bizonytalan egyezés; utolsó sor: mi hiányzik; pl. field Client.phone)"
    )
}

/// A kért mező: a modell rövid osztályneve és a mező (oszlop) neve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    model: String,
    field: String,
}

impl Target {
    /// A modell (osztály) rövid neve.
    pub(crate) fn model(&self) -> &str {
        &self.model
    }

    /// A mező (tag) neve.
    pub(crate) fn field(&self) -> &str {
        &self.field
    }

    /// `Client.phone`, `Client::phone` vagy `App\Models\Client.phone`; más alak `None`.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (model, field) = text.rsplit_once("::").or_else(|| text.rsplit_once('.'))?;
        let model = model.rsplit('\\').next().unwrap_or(model).trim();
        let field = field.trim();
        (is_identifier(model) && is_identifier(field)).then(|| Self {
            model: model.to_owned(),
            field: field.to_owned(),
        })
    }
}

/// Azonosító-e: betűk, számok, `_`, és nem számmal kezdődik.
fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(is_ident_byte)
        && !text.starts_with(|c: char| c.is_ascii_digit())
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Egy érintési hely egy fájlon belül: a sor, egy rövid címke (típus, szabály, `useForm` …), és hogy csak szöveg
/// szerinti egyezés-e (`?`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Site {
    pub(crate) line: u32,
    pub(crate) label: String,
    pub(crate) unsure: bool,
}

/// Egy fájl érintési helyei (legalább egy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub(crate) file: String,
    pub(crate) sites: Vec<Site>,
}

impl Hit {
    /// `fájl:sor címke · :sor címke +N` — a bizonytalan hely címkéje után `?`.
    fn render(&self) -> String {
        let mut out = String::new();
        for (i, site) in self.sites.iter().take(MAX_SITES).enumerate() {
            if i == 0 {
                let _ = write!(out, "{}:{}", self.file, site.line);
            } else {
                let _ = write!(out, " · :{}", site.line);
            }
            if !site.label.is_empty() {
                let _ = write!(out, " {}", site.label);
            }
            if site.unsure {
                out.push('?');
            }
        }
        if self.sites.len() > MAX_SITES {
            let _ = write!(out, " +{}", self.sites.len() - MAX_SITES);
        }
        out
    }
}

/// A `text` első egész szavas (`word`) előfordulása a `from` bájt-helytől: előtte és utána nem áll azonosító-karakter.
fn find_word(text: &str, word: &str, from: usize) -> Option<usize> {
    if word.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let mut at = from;
    while let Some(pos) = text.get(at..)?.find(word) {
        let start = at + pos;
        let end = start + word.len();
        let before = start == 0 || !is_ident_byte(bytes[start - 1]);
        let after = end >= bytes.len() || !is_ident_byte(bytes[end]);
        if before && after {
            return Some(start);
        }
        at = end;
    }
    None
}

/// Egy név (fájlnév-tő, TS-típusnév, controller-név) viszonya a modellhez.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// A modell neve egész StudlyCase szó-sorozatként áll benne (`StorePhotoRequest`, `PhotosController`).
    Mine,
    /// Csak részszövegként áll benne (`Photography`): bizonytalan.
    Loose,
    /// Csak egy hosszabb nevű ismert modell részeként áll benne (`PhotoAlbumRequest`): másik modellé.
    Other,
    /// Nincs benne.
    Absent,
}

/// A `word` (és többes száma) előfordulásai a `name`-ben: `(kezdet, vég, StudlyCase szó-határon áll-e)`. Szó-határ:
/// előtte nem nagybetű, utána nem kisbetű áll (`StorePhotoRequest`-ben a `Photo` igen, `Photography`-ban nem).
fn word_spans(name: &str, word: &str) -> Vec<(usize, usize, bool)> {
    let mut spans = Vec::new();
    if word.is_empty() {
        return spans;
    }
    let bytes = name.as_bytes();
    let plural = crate::packages::frameworks::laravel::plural(word);
    // a megszámlálhatatlan szó többes száma önmaga: egyszer keressük
    let forms = if plural == word { 1 } else { 2 };
    for form in [word, plural.as_str()].into_iter().take(forms) {
        for (start, _) in name.match_indices(form) {
            let end = start + form.len();
            let before = start == 0 || !bytes[start - 1].is_ascii_uppercase();
            let after = end >= bytes.len() || !bytes[end].is_ascii_lowercase();
            spans.push((start, end, before && after));
        }
    }
    spans
}

/// A `name` viszonya a `model`-hez; `models`: az ismert modellnevek (a hosszabb nevű modell szó-határos előfordulása
/// elfedi a benne álló rövidebbet: `PhotoAlbumFactory` a `PhotoAlbum`-é, nem a `Photo`-é).
fn name_owner(name: &str, model: &str, models: &[String]) -> Owner {
    let spans = word_spans(name, model);
    if spans.is_empty() {
        return Owner::Absent;
    }
    let longer: Vec<(usize, usize)> = models
        .iter()
        .filter(|other| other.len() > model.len())
        .flat_map(|other| word_spans(name, other))
        .filter(|(_, _, bounded)| *bounded)
        .map(|(start, end, _)| (start, end))
        .collect();
    let mut loose = false;
    for (start, end, bounded) in spans {
        if longer.iter().any(|(from, to)| *from <= start && end <= *to) {
            continue;
        }
        if bounded {
            return Owner::Mine;
        }
        loose = true;
    }
    if loose { Owner::Loose } else { Owner::Other }
}

/// Egy futás fájllistái: (mappa, kiterjesztések) → a bejárás eredménye.
type Listing = HashMap<(PathBuf, String), Vec<PathBuf>>;

thread_local! {
    /// Az éppen futó `field` / `--uses` lekérdezés fájllistái (`ListingScope`); azon kívül `None`.
    static LISTED: RefCell<Option<Listing>> = const { RefCell::new(None) };
}

/// Egy `field` / `--uses` futás idejére a `files_under` eredménye megmarad: a futás ugyanazt a mappát többször is
/// bejárná (mező-szkenner, szöveg-keresés, osztály-mód), így a fa egyszer olvasódik. A futás végén (az őr
/// eldobásakor) a listák eldobódnak — két lekérdezés között semmi sem marad meg, a kimenet változatlan.
pub(crate) struct ListingScope {
    /// Ez az őr nyitotta-e a tárat (egymásba ágyazva csak a külső zárja).
    owner: bool,
}

impl ListingScope {
    pub(crate) fn enter() -> Self {
        let owner = LISTED.with(|listed| {
            let mut listed = listed.borrow_mut();
            if listed.is_none() {
                *listed = Some(Listing::new());
                true
            } else {
                false
            }
        });
        Self { owner }
    }
}

impl Drop for ListingScope {
    fn drop(&mut self) {
        if self.owner {
            LISTED.with(|listed| *listed.borrow_mut() = None);
        }
    }
}

/// A `dir` alatti fájlok a megadott kiterjesztésekkel (rekurzívan, út szerint rendezve); a rejtett és a függőség- /
/// build-mappák nélkül. Nem létező mappára üres. Egy `ListingScope` alatt ugyanarra a kérdésre a bejárás egyszer fut.
pub(crate) fn files_under(dir: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let key = (dir.to_path_buf(), exts.join(","));
    let known = LISTED.with(|listed| {
        listed
            .borrow()
            .as_ref()
            .and_then(|lists| lists.get(&key).cloned())
    });
    if let Some(files) = known {
        return files;
    }
    let files = walk_files(dir, exts);
    LISTED.with(|listed| {
        if let Some(lists) = listed.borrow_mut().as_mut() {
            lists.insert(key, files.clone());
        }
    });
    files
}

/// A `files_under` bejárása (tár nélkül).
fn walk_files(dir: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let name: &str = &name;
            if name.starts_with('.') || SKIP_DIRS.contains(&name) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| exts.contains(&ext))
            {
                out.push(path);
            }
        }
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out.sort();
    out.truncate(MAX_FILES);
    out
}

/// A bájt-hely (1-től számolt) sora.
fn line_of(text: &str, offset: usize) -> u32 {
    let end = offset.min(text.len());
    let breaks = text.as_bytes()[..end]
        .iter()
        .filter(|b| **b == b'\n')
        .count();
    u32::try_from(breaks + 1).unwrap_or(u32::MAX)
}

/// Az út a gyökérhez relatívan, `/` elválasztóval.
pub(crate) fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// A `target` mező érintési pontjai a `root` projektben; mindig rövid szöveg (hibás célra, ismeretlen osztályra egy-egy
/// sor). Laravel-modellnél a modell-lista, egyébként az általános PHP-osztály mód.
pub(crate) fn run(root: &Path, target: &str) -> String {
    let Some(target) = Target::parse(target) else {
        return format!("{}\n", usage());
    };
    let _timing = crate::timing::span("field");
    let _listing = ListingScope::enter();
    let laravel = crate::packages::open(root)
        .frameworks()
        .contains(&"laravel");
    if laravel && let Some(text) = report(root, &target) {
        return text;
    }
    let text = access::report(root, &target.model, &target.field);
    // nincs ilyen PHP-osztály: lehet Rust struct / enum (`Struct.mező`, `Enum::Variáns`) — a `uses` Rust-szkennere
    if text.contains("PHP files") || text.contains("PHP-fájljaiban") {
        let rust = crate::uses::run(
            root,
            root,
            &format!("{}.{}", target.model, target.field),
            false,
        );
        if !rust.contains("PHP files") && !rust.contains("PHP-fájljaiban") {
            return rust;
        }
    }
    text
}

/// A `uses` parancs Laravel-blokkja: a `field` modell-listájának érintési pontjai fajtánként (`col`, `model`, `rule`,
/// `res`, `fact`, `fe`), ugyanazzal a kóddal, mint a `field` kimenete. `None`, ha nem Laravel-projekt, az osztály nem
/// modell, vagy nincs egyetlen biztos érintési pont sem.
pub(crate) fn laravel_touchpoints(
    root: &Path,
    model: &str,
    field: &str,
) -> Option<Vec<(&'static str, Vec<Hit>)>> {
    if !crate::packages::open(root)
        .frameworks()
        .contains(&"laravel")
    {
        return None;
    }
    let info = php::model(root, model, field)?;
    let models = php::model_names(root, &info.file);
    let migrations = php::migrations(root, info.table.as_str(), field);
    let app = php::app_hits(root, model, &models, field);
    let data = php::database_hits(root, model, &models, field);
    let front = front::scan(root, model, &models, field);
    let sure = |hits: &[Hit]| {
        hits.iter()
            .any(|hit| hit.sites.iter().any(|site| !site.unsure))
    };
    let nothing = info.sites.is_empty()
        && migrations.is_empty()
        && !sure(&app.rules)
        && !sure(&app.resources)
        && !sure(&data.factories)
        && !sure(&data.seeders)
        && !sure(&front.hits);
    if nothing {
        return None;
    }
    let mut kinds = vec![("col", migrations)];
    if !info.sites.is_empty() {
        kinds.push((
            "model",
            vec![Hit {
                file: info.file.clone(),
                sites: info.sites.clone(),
            }],
        ));
    }
    kinds.push(("rule", app.rules));
    kinds.push(("res", app.resources));
    let mut fact = data.factories;
    fact.extend(data.seeders);
    kinds.push(("fact", fact));
    kinds.push(("fe", front.hits));
    Some(kinds)
}

/// A fajta sorai: fájlonként egy, legfeljebb `max`; a kimaradt fájlok száma az utolsó sor végén.
fn push(lines: &mut Vec<String>, kind: &str, hits: &[Hit], max: usize) {
    for (i, hit) in hits.iter().take(max).enumerate() {
        let mut line = format!("{kind:<10}{}", hit.render());
        if i + 1 == max && hits.len() > max {
            let _ = write!(line, " · +{} files", hits.len() - max);
        }
        lines.push(line);
    }
}

/// A lista (Laravel-projektben): fejsor, fajtánként a sorok, a végén a hiányzó várt elemek; `None`, ha az osztály nem
/// Laravel-modell (az `app/` alatt nincs ilyen modell) — akkor az általános mód válaszol.
fn report(root: &Path, target: &Target) -> Option<String> {
    let Target { model, field } = target;
    let info = php::model(root, model, field)?;
    let table = info.table.as_str();
    let models = php::model_names(root, &info.file);
    let migrations = php::migrations(root, table, field);
    let app = php::app_hits(root, model, &models, field);
    let data = php::database_hits(root, model, &models, field);
    let front = front::scan(root, model, &models, field);
    let access = access::scan(root, model, field);
    let flows = flow::rows(root, model, field, Some(table), &access.family);

    // ha egyetlen biztos érintési pont sincs (csak más modellek azonos nevű mezőinek szöveg-egyezései), a mező ennél
    // a modellnél nem létezik: egy sor, nem egy csupa-hiány lista
    let sure = |hits: &[Hit]| {
        hits.iter()
            .any(|hit| hit.sites.iter().any(|site| !site.unsure))
    };
    let nothing = info.sites.is_empty()
        && migrations.is_empty()
        && !sure(&app.rules)
        && !sure(&app.resources)
        && !sure(&data.factories)
        && !sure(&data.seeders)
        && !sure(&front.hits)
        && !sure(&access.writes)
        && !flows.sure;
    if nothing {
        let mut text = crate::tf!(
            "{model}.{field}: no touchpoint found (table {table}, model {})\n",
            "{model}.{field}: nincs érintési pont (tábla: {table}, modell: {})\n",
            info.file
        );
        if let Some(known) = info.fillable.as_deref().filter(|known| !known.is_empty()) {
            let list = known
                .iter()
                .take(MAX_KNOWN)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(text, "fillable: {list}");
        }
        return Some(text);
    }

    let mut lines = vec![crate::tf!(
        "{model}.{field} · table {table}",
        "{model}.{field} · tábla: {table}"
    )];
    push(&mut lines, "migration", &migrations, MAX_MIGRATIONS);
    if info.sites.is_empty() {
        lines.push(format!("model     {}", info.file));
    } else {
        let hit = Hit {
            file: info.file.clone(),
            sites: info.sites.clone(),
        };
        push(&mut lines, "model", std::slice::from_ref(&hit), 1);
    }
    push(&mut lines, "rule", &app.rules, MAX_RULES);
    lines.extend(flows.lines);
    push(&mut lines, "resource", &app.resources, MAX_PER_KIND);
    push(&mut lines, "factory", &data.factories, MAX_PER_KIND);
    push(&mut lines, "seeder", &data.seeders, 1);
    push(&mut lines, "frontend", &front.hits, MAX_FRONT);
    access::lines(&access, &mut lines);
    // a modell mezője tömegesen értékadható, ha egy szűretlen kérés-adattal író hívás védelem nélküli modellen áll
    if !AUTO_COLUMNS.contains(&field.as_str())
        && let Some(line) = crate::algo::risks::mass_assignable(root, model)
    {
        lines.push(line);
    }

    // az ellenőrzőlista: ami egy testvér-mezőnél várható volna, de ennél nincs meg (a keretrendszer kezelte
    // oszlopnál — `id`, időbélyegek — nincs fillable / szabály / factory-kulcs elvárás)
    let auto = AUTO_COLUMNS.contains(&field.as_str());
    let mut missing: Vec<String> = Vec::new();
    if migrations.is_empty() {
        missing.push(crate::tf!(
            "migration column (table {table})",
            "migrációs oszlop (tábla: {table})"
        ));
    }
    if info.fillable.is_some() && !info.listed && !auto {
        missing.push("$fillable".to_owned());
    }
    if app.rules.is_empty() && !auto {
        missing.push(crate::t!("validation rule", "validációs szabály").to_owned());
    }
    if let Some(file) = &app.resource_gap {
        missing.push(crate::tf!(
            "Resource key ({file})",
            "Resource-kulcs ({file})"
        ));
    }
    if let Some(file) = data.factory_gap.as_ref().filter(|_| !auto) {
        missing.push(crate::tf!("factory key ({file})", "factory-kulcs ({file})"));
    }
    for gap in front.type_gaps.iter().take(MAX_PER_KIND) {
        missing.push(crate::tf!(
            "TS type {model} ({gap})",
            "TS-típus {model} ({gap})"
        ));
    }
    // se oszlop, se fillable-elem, se szabály: a mezőt csak olvassák (`withCount`, `selectRaw`, accessor) — a hiánylista
    // félrevezető volna
    if migrations.is_empty()
        && info.sites.is_empty()
        && !info.listed
        && app.rules.is_empty()
        && !auto
    {
        lines.push(crate::tf!(
            "not a column of {table} (computed / selected attribute?)",
            "nem oszlopa a(z) {table} táblának (számított / lekérdezett attribútum?)"
        ));
    } else if !missing.is_empty() {
        lines.push(crate::tf!(
            "missing: {}",
            "hiányzik: {}",
            missing.join(", ")
        ));
    }
    Some(lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_model_and_the_field() {
        let target = |text: &str| Target::parse(text).map(|t| (t.model, t.field));
        let client = Some(("Client".to_owned(), "phone".to_owned()));
        assert_eq!(target("Client.phone"), client);
        assert_eq!(target(" Client::phone "), client);
        assert_eq!(target("App\\Models\\Client.phone"), client);
        assert_eq!(
            target("WorkOrder.due_date"),
            Some(("WorkOrder".to_owned(), "due_date".to_owned()))
        );
        for bad in [
            "",
            "Client",
            "Client.",
            ".phone",
            "Client.pho ne",
            "Client.1x",
            "a b.c",
        ] {
            assert_eq!(target(bad), None, "{bad}");
        }
    }

    #[test]
    fn finds_whole_words_only() {
        assert_eq!(
            find_word("telephone phone_number phone", "phone", 0),
            Some(23)
        );
        assert_eq!(find_word("form.phone ?? ''", "phone", 0), Some(5));
        assert_eq!(find_word("'phone' => $x", "phone", 0), Some(1));
        assert_eq!(find_word("phone, phone", "phone", 1), Some(7));
        assert_eq!(find_word("telephone", "phone", 0), None);
        assert_eq!(find_word("phone", "", 0), None);
    }

    #[test]
    fn renders_sites_with_the_uncertain_mark_and_the_overflow() {
        let site = |line: u32, label: &str, unsure: bool| Site {
            line,
            label: label.to_owned(),
            unsure,
        };
        let hit = Hit {
            file: "a/B.vue".to_owned(),
            sites: vec![
                site(3, "useForm", false),
                site(9, "", false),
                site(12, "item.phone", true),
                site(14, "x", false),
                site(15, "y", false),
            ],
        };
        assert_eq!(
            hit.render(),
            "a/B.vue:3 useForm · :9 · :12 item.phone? · :14 x +1"
        );
        let mut lines = Vec::new();
        let hits = vec![hit.clone(), hit.clone(), hit];
        push(&mut lines, "frontend", &hits, 2);
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].starts_with("frontend  a/B.vue:3 useForm"),
            "{lines:?}"
        );
        assert!(lines[1].ends_with(" · +1 files"), "{lines:?}");
    }

    #[test]
    fn a_name_belongs_to_the_model_only_on_studly_word_boundaries() {
        let models = [
            "Photo".to_owned(),
            "PhotoAlbum".to_owned(),
            "Member".to_owned(),
            "MemberCar".to_owned(),
            "MembershipApplication".to_owned(),
            "Car".to_owned(),
        ];
        let owner = |name: &str, model: &str| name_owner(name, model, &models);
        for mine in [
            "Photo",
            "PhotoRequest",
            "StorePhotoRequest",
            "PhotoResource",
            "PhotosController",
            "ManagePhotoListItem",
            "Photo2Factory",
        ] {
            assert_eq!(owner(mine, "Photo"), Owner::Mine, "{mine}");
        }
        // a hosszabb nevű ismert modell része: másik modellé
        for other in [
            "PhotoAlbumRequest",
            "ManagePhotoAlbumListResource",
            "PhotoAlbumFactory",
            "PhotoAlbumsController",
        ] {
            assert_eq!(owner(other, "Photo"), Owner::Other, "{other}");
        }
        assert_eq!(owner("MemberCarRequest", "Member"), Owner::Other);
        assert_eq!(owner("MemberCarFactory", "Car"), Owner::Other);
        assert_eq!(
            owner("MembershipApplicationFactory", "Member"),
            Owner::Other
        );
        assert_eq!(owner("MemberCarRequest", "MemberCar"), Owner::Mine);
        // a saját és a hosszabb modell együtt: a saját előfordulás számít
        assert_eq!(owner("PhotoAlbumPhotoResource", "Photo"), Owner::Mine);
        // részszöveg szó-határ nélkül, ismert hosszabb modell nélkül: bizonytalan
        assert_eq!(owner("PhotographyRequest", "Photo"), Owner::Loose);
        assert_eq!(owner("MembershipPage", "Member"), Owner::Loose);
        assert_eq!(owner("XMLPhotoRequest", "Photo"), Owner::Loose);
        assert_eq!(owner("SignupRequest", "Photo"), Owner::Absent);
        // ismert modellek nélkül csak a szó-határ dönt
        assert_eq!(name_owner("PhotoAlbumRequest", "Photo", &[]), Owner::Mine);
        // a többes szám a szabálytalan végződéssel is
        assert_eq!(
            name_owner("CategoriesController", "Category", &[]),
            Owner::Mine
        );
    }

    #[test]
    fn counts_lines_from_one() {
        assert_eq!(line_of("a\nb\nc", 0), 1);
        assert_eq!(line_of("a\nb\nc", 2), 2);
        assert_eq!(line_of("a\nb\nc", 99), 3);
    }
}
