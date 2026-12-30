//! `callgraph show <út> --uses <X>` (MCP: `search` `kind: "uses"`): minden, ami egy névhez nyúl, PHP-ban, egy hívásban —
//! deklaráció (`def`), írás (`write`), olvasás (`read`), metódus-hívás (`call`), tömb-kulcs / string-kulcs (`key`),
//! osztály-konstans (`const`) és Blade-sablon (`tpl`). Fajtánként egy sor `fájl:sor` + rövid környezet, fájl szerint
//! rendezve; a fajtánkénti sorok száma korlátos (`--full` oldja).
//!
//! Bemenet: `x` (név: mező / metódus / kulcs / konstans), `Osztály.x` vagy `Osztály::x` (az osztály családjának tagja:
//! maga, ősei, leszármazottai, trait-jei, mint a `field`-nél), `'x'` (idézőjelben: csak string / tömb-kulcs).
//! A mező írás/olvasás-forrása a `field` AST-szkennere (`crate::field::access`); a többi (hívás, kulcs, konstans, sablon)
//! soronkénti szöveg-keresés a PHP-fájlokon. A nem biztos egyezés (a fogadó nem bizonyíthatóan az osztály) ` ?` jelet kap.
//!
//! `Osztály::metódus`-nál (a nevet a család metódusként deklarálja) a `call` sorok a projekt hívó-indexéből jönnek
//! (`calls`: biztos / `≈` / `?`, mint a `callers`-nél), és ha a név nem deklarált mező, a `::` alaknál nincs `read` /
//! `write` sor. Az osztály teljes névvel is kérhető (`App\Billing\Invoice::total`): ha a rövid nevet több névtér is
//! viseli, a rövid névre az első sor felsorolja őket (az eredmény összevont), a teljes név egyet választ.
//!
//! Két további bemenet (PHP): egy deklarált osztály / interfész / trait neve (`PaymentGateway`, `App\X`) → az
//! osztály-mód (`class`: `def`, `impl`, `bind`, `cfg`, `new`, `static`, `type`), és egy konfig-kulcs
//! (`workflow.actions`: az első szegmens egy `config/<név>.php`) → a konfig-mód (`keys`: `def`, `cfg`, `read`, `call`).

mod access;
mod calls;
mod class;
pub(crate) mod config;
pub(crate) mod cssvars;
mod importers;
pub(crate) use importers::template_refs;
mod js;
mod jsname;
mod keys;
mod other;
mod py;
mod render;
mod rs;
pub(crate) mod styles;
mod text;

use std::path::{Path, PathBuf};

use crate::field::{Target, files_under, rel_path};

/// Egy érintés fajtája (a kimenet sorrendje is).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Kind {
    /// A `field` Laravel-blokkja: migrációs oszlop, modell, validációs szabály, Resource, factory / seeder, frontend.
    Col,
    Model,
    Rule,
    Res,
    Fact,
    Def,
    Import,
    /// Vue-komponens regisztrálása: `components: { X }`, `app.component('X', …)`.
    Register,
    /// Az osztály-mód (`class`) és a konfig-mód (`keys`) fajtái: megvalósító / leszármazott, konténer-bekötés,
    /// konfig-érték, példányosítás, statikus hivatkozás, típusjelzés.
    Impl,
    Bind,
    Cfg,
    New,
    Static,
    Type,
    Write,
    Read,
    Call,
    Key,
    Const,
    Tpl,
    /// CSS-szelektor (`.card { … }`) egy stíluslapban / `<style>` blokkban.
    Css,
    Fe,
}

impl Kind {
    pub(crate) const ALL: [Kind; 22] = [
        Kind::Col,
        Kind::Model,
        Kind::Rule,
        Kind::Res,
        Kind::Fact,
        Kind::Def,
        Kind::Import,
        Kind::Register,
        Kind::Impl,
        Kind::Bind,
        Kind::Cfg,
        Kind::New,
        Kind::Static,
        Kind::Type,
        Kind::Write,
        Kind::Read,
        Kind::Call,
        Kind::Key,
        Kind::Const,
        Kind::Tpl,
        Kind::Css,
        Kind::Fe,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Col => "col",
            Kind::Model => "model",
            Kind::Rule => "rule",
            Kind::Res => "res",
            Kind::Fact => "fact",
            Kind::Fe => "fe",
            Kind::Def => "def",
            Kind::Import => "import",
            Kind::Register => "register",
            Kind::Impl => "impl",
            Kind::Bind => "bind",
            Kind::Cfg => "cfg",
            Kind::New => "new",
            Kind::Static => "static",
            Kind::Type => "type",
            Kind::Write => "write",
            Kind::Read => "read",
            Kind::Call => "call",
            Kind::Key => "key",
            Kind::Const => "const",
            Kind::Tpl => "tpl",
            Kind::Css => "css",
        }
    }

    /// A `field` Laravel-blokkjának fajtái: fájlonként egy sorba vonva íródnak ki.
    pub(crate) fn grouped(self) -> bool {
        matches!(
            self,
            Kind::Col | Kind::Model | Kind::Rule | Kind::Res | Kind::Fact | Kind::Fe
        )
    }

    fn from_field(name: &str) -> Option<Self> {
        Some(match name {
            "col" => Kind::Col,
            "model" => Kind::Model,
            "rule" => Kind::Rule,
            "res" => Kind::Res,
            "fact" => Kind::Fact,
            "fe" => Kind::Fe,
            _ => return None,
        })
    }
}

/// Egy érintési hely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub kind: Kind,
    pub file: String,
    pub line: u32,
    /// Rövid környezet (a sor szövege, vagy metódus-név + művelet).
    pub text: String,
    pub unsure: bool,
}

/// A kért név.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Query {
    /// `x`: bármely osztály mezője / metódusa / konstansa, kulcs.
    Bare(String),
    /// `Osztály.x` / `Osztály::x`.
    Member { class: String, name: String },
    /// `'x'`: csak string-literál / tömb-kulcs.
    Quoted(String),
}

impl Query {
    pub(crate) fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        let quoted = input.len() > 2
            && ((input.starts_with('\'') && input.ends_with('\''))
                || (input.starts_with('"') && input.ends_with('"')));
        if quoted {
            let inner = &input[1..input.len() - 1];
            return (!inner.contains(['\'', '"', '\n'])).then(|| Self::Quoted(inner.to_owned()));
        }
        if let Some(target) = Target::parse(input) {
            return Some(Self::Member {
                class: target.model().to_owned(),
                name: target.field().to_owned(),
            });
        }
        let bare = input.trim_start_matches('$');
        let ident = !bare.is_empty()
            && bare.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && !bare.starts_with(|c: char| c.is_ascii_digit());
        ident.then(|| Self::Bare(bare.to_owned()))
    }

    /// A keresett név (osztály nélkül).
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Bare(n) | Self::Quoted(n) => n,
            Self::Member { name, .. } => name,
        }
    }
}

/// A parancs használata.
pub(crate) fn usage() -> &'static str {
    crate::t!(
        "callgraph show [<path>] --uses <X> [--full]  (everything touching X in PHP / JS / TS / Vue / Python: def, write, read, call, key, const, tpl (Blade, Vue, Twig template); X = name | Class.x | 'key' | PHP Class (impl, bind, cfg, new, static, type) | config.key (what it drives) | env.NAME (reads + .env keys, never values); ? = uncertain; --full lifts the per-kind caps)",
        "callgraph show [<út>] --uses <X> [--full]  (minden, ami X-hez nyúl PHP-ban / JS-ben / TS-ben / Vue-ban / Pythonban: def, write, read, call, key, const, tpl (Blade, Vue, Twig template); X = név | Osztály.x | 'kulcs' | PHP Osztály (impl, bind, cfg, new, static, type) | config.kulcs (mit hajt) | env.NÉV (olvasások + .env kulcsok, érték sosem); ? = bizonytalan; --full leveszi a fajtánkénti korlátot)"
    )
}

/// Az `env('NAME')` / `getenv('NAME')` olvasásai a PHP-fájlokban és a `NAME=` sorok a `.env*` fájlokban; nincs találat:
/// `None`. Legfeljebb 20 sor. A `.env*` fájlokból csak a hely, a kulcs és az „van-e értéke” jön, az érték soha.
fn env_hits(root: &Path, name: &str, in_scope: &dyn Fn(&str) -> bool) -> Option<String> {
    let reads = [
        format!("env('{name}'"),
        format!("env(\"{name}\""),
        format!("getenv('{name}'"),
        format!("getenv(\"{name}\""),
    ];
    let mut files: Vec<String> = files_under(root, crate::lang::filetype::PHP_EXTENSIONS)
        .iter()
        .map(|path| rel_path(root, path))
        .filter(|file| in_scope(file))
        .collect();
    files.sort();
    let mut out = String::new();
    let mut shown = 0usize;
    let mut total = 0usize;
    let dotenvs = [".env", ".env.example", ".env.testing", ".env.dusk.example"];
    for file in files.iter().map(String::as_str).chain(dotenvs) {
        let Ok(text) = std::fs::read_to_string(root.join(file)) else {
            continue;
        };
        let env_file = crate::io::envfile::is_env_file(file);
        let lines: Vec<String> = if env_file {
            crate::io::envfile::scan(text.lines())
                .into_iter()
                .map(|line| match line.entry {
                    Some((key, set)) if key == name => {
                        let state = if set {
                            crate::t!("set", "beállítva")
                        } else {
                            crate::t!("empty", "üres")
                        };
                        format!(" {key} ({state})")
                    }
                    _ => String::new(),
                })
                .collect()
        } else {
            text.lines()
                .map(|line| {
                    if reads.iter().any(|read| line.contains(read.as_str())) {
                        format!(" │ {}", line.trim())
                    } else {
                        String::new()
                    }
                })
                .collect()
        };
        for (at, hit) in lines.iter().enumerate() {
            if !hit.is_empty() {
                total += 1;
                if shown < 20 {
                    shown += 1;
                    out.push_str(&format!("{file}:{}{hit}\n", at + 1));
                }
            }
        }
    }
    (total > 0).then(|| {
        if total > shown {
            out.push_str(&format!("… +{} more\n", total - shown));
        }
        out
    })
}
/// A teljes névvel kért osztály névtere: `App\Billing\Invoice::total` → `App\Billing`; rövid névnél `None`.
fn namespace_of(input: &str) -> Option<String> {
    let input = input.trim();
    let (class, _) = input.rsplit_once("::").or_else(|| input.rsplit_once('.'))?;
    let (namespace, _) = class.trim().trim_start_matches('\\').rsplit_once('\\')?;
    (!namespace.is_empty()).then(|| namespace.to_owned())
}

/// Ha a rövid osztálynevet több névtér is viseli: egy sor a teljes nevekkel és a deklarációk helyével (az eredmény
/// ilyenkor az összes ilyen osztályé; a teljes név egyet választ). Egyértelmű névnél `None`.
fn same_name_note(class: &str, found: &crate::field::access::Access) -> Option<String> {
    let mut named: Vec<(&str, String)> = Vec::new();
    for (fqn, (file, line)) in found.fqns.iter().zip(&found.classes) {
        if !named.iter().any(|(seen, _)| *seen == fqn.as_str()) {
            named.push((fqn.as_str(), format!("{fqn} ({file}:{line})")));
        }
    }
    if named.len() < 2 {
        return None;
    }
    let count = named.len();
    let list = named
        .into_iter()
        .map(|(_, shown)| shown)
        .collect::<Vec<_>>()
        .join(", ");
    Some(crate::tfl!(
        crate::i18n::lang(),
        "{count} classes named {class}, merged below: {list} · the full name picks one\n",
        "{count} {class} nevű osztály, alább összevonva: {list} · a teljes név választ közülük\n"
    ))
}

/// A `root` projektben a `scope` (fájl vagy mappa) alatti érintések listája; mindig rövid szöveg.
pub(crate) fn run(root: &Path, scope: &Path, input: &str, full: bool) -> String {
    run_with(root, scope, input, full, true)
}

/// A `run`, de a `tests: false` a tesztfájlok érintéseit elrejti (egy számláló sor jelzi; `--tests` / `--full`: mind).
pub(crate) fn run_with(root: &Path, scope: &Path, input: &str, full: bool, tests: bool) -> String {
    let _timing = crate::timing::span("uses");
    // `--x`: CSS egyedi tulajdonság (mint a `--strings --x`), nem név
    if input.trim().starts_with("--") {
        return cssvars::search(root, scope, input.trim(), None, full);
    }
    // a futás fájllistái egyszer (a mező-szkenner, a szöveg-keresés és az osztály-mód ugyanazt a fát járná be)
    let _listing = crate::field::ListingScope::enter();
    // a hatókör a gyökéren kívül: a hatókör maga a gyökér
    let (root, scope_rel): (PathBuf, String) = match scope.strip_prefix(root) {
        Ok(_) => (root.to_path_buf(), rel_path(root, scope)),
        Err(_) => (
            if scope.is_file() {
                scope.parent().unwrap_or(scope).to_path_buf()
            } else {
                scope.to_path_buf()
            },
            String::new(),
        ),
    };
    let scope_rel = if scope_rel == "." {
        String::new()
    } else {
        scope_rel
    };
    let in_scope = |file: &str| {
        scope_rel.is_empty()
            || file == scope_rel
            || file
                .strip_prefix(scope_rel.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    };
    // van-e PHP-fájl a hatókörben (a „nincs érintési pont” válasz csak ekkor említi a PHP-t)
    let php_files = files_under(&root, crate::lang::filetype::PHP_EXTENSIONS)
        .iter()
        .any(|path| in_scope(&rel_path(&root, path)));
    // az osztály- és a konfig-mód találatai: hatókör, sorrend, kiírás
    let finish = |mut items: Vec<Item>, note: Option<String>| {
        items.retain(|item| in_scope(&item.file));
        items.sort_by(|a, b| {
            (a.kind, &a.file, a.line, a.unsure).cmp(&(b.kind, &b.file, b.line, b.unsure))
        });
        items.dedup_by(|b, a| a.kind == b.kind && a.file == b.file && a.line == b.line);
        note.unwrap_or_default() + &render::render(input.trim(), &items, full, php_files, tests)
    };
    // Twig-sablon útja vagy neve (`blog/_tags.html.twig`): ki `extends` / `include` / `import` … — sosem a súgó
    let template = input.trim();
    if template.ends_with(".twig") && !template.contains(char::is_whitespace) {
        let items = importers::run(&root, template);
        if items.is_empty() {
            return crate::tf!("no use of {template}\n", "nincs használat: {template}\n");
        }
        return finish(items, None);
    }
    // egy fájl útja (`src/comp/Card.vue`): ki importálja / regisztrálja / rendereli
    let file_input = input.trim();
    if file_input.contains('.')
        && !file_input.contains(char::is_whitespace)
        && root.join(file_input).is_file()
    {
        let items = importers::run(&root, file_input);
        if items.is_empty() {
            return crate::tf!(
                "{file_input}: no file imports, registers or renders it\n",
                "{file_input}: egy fájl sem importálja, regisztrálja vagy rendereli\n"
            );
        }
        return finish(items, None);
    }
    // `card-box`: CSS-osztálynév (nem azonosító) — a stíluslapok és `<style>` blokkok szelektorai
    let trimmed = input.trim();
    if trimmed.contains('-')
        && !trimmed.starts_with('-')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return finish(styles::items(&root, trimmed), None);
    }
    // `env.APP_KEY` / `env:APP_KEY`: az `env('APP_KEY')` olvasásai és a `.env*` sorai; találat nélkül a szokásos út
    if let Some(name) = trimmed
        .strip_prefix("env.")
        .or_else(|| trimmed.strip_prefix("env:"))
        .filter(|name| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        })
        && let Some(text) = env_hits(&root, name, &in_scope)
    {
        return text;
    }
    // konfig-kulcs (`workflow.actions`): ha a fájl megvan, de a kulcs nincs, előbb az `Osztály.x` mód próbálkozik
    let unknown_key = match keys::run(&root, input) {
        keys::Outcome::Found(items) => return finish(items, None),
        keys::Outcome::Unknown(line) => Some(line),
        keys::Outcome::No => None,
    };
    // deklarált PHP-osztály / interfész / trait neve
    if let Some((items, note)) = class::run(&root, input) {
        return finish(items, note);
    }
    let Some(query) = Query::parse(input) else {
        if let Some(line) = unknown_key {
            return line;
        }
        // `config.app.name` / `config:app.name`, konfig-fájl nélkül is: nincs találat (nem a súgó)
        if let Some(rest) = trimmed
            .strip_prefix("config.")
            .or_else(|| trimmed.strip_prefix("config:"))
            .filter(|rest| !rest.is_empty())
        {
            return crate::tf!(
                "no hits for config key {rest} (searched config('{rest}'), Config::get, config()->get)\n",
                "nincs találat a(z) {rest} konfig-kulcsra (keresve: config('{rest}'), Config::get, config()->get)\n"
            );
        }
        // több szó: nem név — a szövegkereséshez a `--strings` való
        if input.trim().contains(char::is_whitespace) {
            return crate::t!(
                "uses takes one name (or obj.prop); for text use kind=strings\n",
                "a uses egy nevet vár (vagy obj.prop-ot); szöveghez a kind=strings való\n"
            )
            .to_owned();
        }
        return format!("{}\n", usage());
    };

    let mut items: Vec<Item> = Vec::new();
    let mut family = None;
    // az `Osztály::metódus` hívásai a hívó-indexből jöttek (a szöveg-keresés ne adjon `call` sort)
    let mut index_calls = false;
    // több azonos rövid nevű osztály: a kimenet első sora
    let mut note: Option<String> = None;
    let mut laravel: Vec<Item> = Vec::new();
    // JS / TS / Vue és Python: AST-ből, fájlonként (a PHP-tól függetlenül)
    let others = other::scan(&root, &query);
    // az `Osztály.x` osztálya PHP-ban vagy valamely másik nyelven létezik-e (különben a PHP-s „nincs ilyen osztály”)
    let mut php = true;
    match &query {
        Query::Member { class, name } => {
            let namespace = namespace_of(input);
            let access::Member {
                access: found,
                items: mut own,
            } = access::member(&root, namespace.as_deref(), class, name);
            if found.classes.is_empty() {
                if !others.class_known {
                    // PHP-fájl nélküli projekt / hatókör: nem a PHP-s „nincs ilyen osztály”, hanem az általános válasz
                    if !php_files {
                        return render::render(input.trim(), &[], full, php_files, tests);
                    }
                    return unknown_key.unwrap_or_else(|| access::not_found(&found, class, name));
                }
                php = false;
            }
            if php {
                if calls::declares_method(&root, &found, name) {
                    // `Osztály::metódus`, és a név nem deklarált mező: a `->név` tulajdonság-hozzáférések más tagéi
                    if input.contains("::") && found.declared.is_none() {
                        own.retain(|item| !matches!(item.kind, Kind::Write | Kind::Read));
                    }
                    if let Some(called) = calls::from_index(&root, &found, name) {
                        items.extend(called);
                        index_calls = true;
                    }
                }
                items.extend(own);
                note = same_name_note(class, &found);
                family = Some(found);
                // Laravel-modellnél a `field` érintési pontjai is: ami ugyanazon a fájl:soron áll, csak egyszer szerepel
                if let Some(kinds) = crate::field::laravel_touchpoints(&root, class, name) {
                    for (label, hits) in kinds {
                        let Some(kind) = Kind::from_field(label) else {
                            continue;
                        };
                        for hit in hits {
                            for site in hit.sites {
                                laravel.push(Item {
                                    kind,
                                    file: hit.file.clone(),
                                    line: site.line,
                                    text: site.label,
                                    unsure: site.unsure,
                                });
                            }
                        }
                    }
                }
            }
        }
        Query::Bare(name) => {
            items.extend(access::bare(&root, name));
            items.extend(styles::items(&root, name));
        }
        Query::Quoted(_) => {}
    }
    if php {
        let files = files_under(&root, &["php", "phtml", "twig"]);
        items.extend(text::scan(
            &root,
            &files,
            &query,
            family.as_ref(),
            index_calls,
        ));
    }
    items.extend(others.items);

    let seen: std::collections::HashSet<(String, u32)> = laravel
        .iter()
        .map(|item| (item.file.clone(), item.line))
        .collect();
    items.retain(|item| !seen.contains(&(item.file.clone(), item.line)));
    items.extend(laravel);
    items.retain(|item| in_scope(&item.file));
    items.sort_by(|a, b| {
        (a.kind, &a.file, a.line, a.unsure).cmp(&(b.kind, &b.file, b.line, b.unsure))
    });
    items.dedup_by(|b, a| a.kind == b.kind && a.file == b.file && a.line == b.line);
    // PHP: a `key` sor (a sor szövege), ha ugyanaz a fájl:sor már `write` / `read` — ugyanazt a sort nem mutatja kétszer
    let accessed: std::collections::HashSet<(String, u32)> = items
        .iter()
        .filter(|item| {
            matches!(item.kind, Kind::Write | Kind::Read)
                && crate::lang::filetype::is_php_path(&item.file)
        })
        .map(|item| (item.file.clone(), item.line))
        .collect();
    items.retain(|item| {
        item.kind != Kind::Key || !accessed.contains(&(item.file.clone(), item.line))
    });
    let text = render::render(input.trim(), &items, full, php_files, tests);
    match note {
        Some(note) => note + &text,
        None => text,
    }
}
