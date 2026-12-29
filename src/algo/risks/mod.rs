//! `--format risks`: a PHP / Laravel kockázati minták (jogosultság nélküli író route-ok, tömeges értékadás).
//!
//! Két minta, mindkettő csak forrásból és a hívásgráfból (nincs futtatás):
//! - `authz`: POST / PUT / PATCH / DELETE controller-route, amelyik biztosan ír az adatbázisba, és sem a route
//!   middleware-je (`can:`, `permission:`, `role:`, `ability:`), sem az akció / a hívási lánc kötelező pontjai
//!   (dominátorok) / a FormRequest / a konstruktor nem ellenőriz jogosultságot (`authz.rs`). Az `auth` / `verified`
//!   csak azonosítás. Ha csak egyes útvonalakon van ellenőrzés: `partial`.
//! - `mass-assign`: `Model::create($request->all())` és társai olyan modellen, amelynek nincs `$fillable`-je (és a
//!   `$guarded` hiányzik vagy üres) — a súlyosságot az érzékeny oszlopok (`is_admin`, `role`, …) emelik
//!   (`mass_assign.rs`).
//!
//! Hamis riasztás helyett `?` / `partial`: az egyedi middleware, a több kezdő metódus és a modell-védelem bizonytalansága
//! `?`-et ad (a sor megmondja az okot). Nem találat: a felhasználót és a rekordot együtt vizsgáló `abort_unless` /
//! `throw_if` / `Assert::..`, a felhasználóra szűkített lekérés (`owner.rs`) és a kérés alapján visszautasító egyedi
//! middleware (`middleware.rs`). A teszt-, factory-, seeder- és migrációs fájlok kimaradnak.

mod authz;
mod mass_assign;
mod middleware;
mod owner;
#[cfg(test)]
mod tests;

use std::fmt::Write as _;
use std::path::Path;

use super::project::{Facts, Project, Scope};
use crate::analysis::Analyzer;
use crate::i18n::Lang;
use crate::locate::ProjectSource;
use crate::model::FileGraph;
use crate::packages::frameworks::laravel::short_class;
use crate::packages::frameworks::{DiskProjectFiles, Laravel};
use authz::{AuthzFinding, AuthzReport, Doubt};
use mass_assign::{MassFinding, Why};

/// A kimenet sorainak felső határa (a fejléccel és a `+N` sorral együtt); `--full`: mind.
const MAX_LINES: usize = 25;
/// A fejléc sorai (összefoglaló + a jogosultság-megjegyzés).
const HEADER_LINES: usize = 2;

/// Az összes találat és a vizsgálat mérete.
#[derive(Debug, Default)]
pub(crate) struct Findings {
    pub authz: AuthzReport,
    pub mass: Vec<MassFinding>,
    /// A beolvasott modellek száma.
    pub models: usize,
}

/// `show <mappa> --format risks`: a kockázatok, `None`, ha a projekt gráfja nem olvasható.
pub(crate) fn run(root: &Path, scope: &Scope, lang: Lang, full: bool) -> Option<String> {
    super::project::open(root, &|project| report(project, scope, lang, full))
}

/// A szöveges jelentés (a gráf élettartamára megjegyezve, mint az `arch` / `clusters`).
pub(crate) fn report(project: &Project<'_>, scope: &Scope, lang: Lang, full: bool) -> String {
    let compute = || {
        let _timing = crate::timing::span("risks");
        render(&collect(project, scope), lang, full)
    };
    match project.cache() {
        Some(cache) => cache.report(
            &format!(
                "risks\u{0}{:?}\u{0}{scope:?}\u{0}{lang:?}\u{0}{full}",
                project.root()
            ),
            compute,
        ),
        None => compute(),
    }
}

/// A találatok a hatókörben: a route-tábla, a modellek és a hívások a projekt tényeiből.
pub(crate) fn collect(project: &Project<'_>, scope: &Scope) -> Findings {
    let php: Vec<(&Path, &FileGraph)> = project
        .facts
        .iter()
        .filter(|(path, _)| path.ends_with(".php"))
        .map(|&(path, graph)| (Path::new(path), graph))
        .collect();
    if php.is_empty() {
        return Findings::default();
    }
    let mut laravel = Laravel::new(project.root());
    laravel.scan(php.iter().copied(), &DiskProjectFiles, false);
    laravel.load_psr4(&DiskProjectFiles);
    laravel.scan_models(php.iter().copied(), &DiskProjectFiles);
    let read = |path: &str| std::fs::read_to_string(path).ok();
    let rel = |path: &str| project.rel(path);
    let in_scope = |path: &str| scope.contains(&project.rel(path));
    let mut authz = authz::scan(project.graph, project.facts, laravel.route_table(), &read);
    authz.findings.retain(|f| in_scope(&f.file));
    authz.skipped.retain(|s| in_scope(&s.file));
    let (mass, models) = laravel.model_data().map_or((Vec::new(), 0), |data| {
        let mut mass = mass_assign::scan(project.facts, data, &rel, &read);
        mass.retain(|f| in_scope(&f.file));
        (mass, data.models.len())
    });
    Findings {
        authz,
        mass,
        models,
    }
}

/// `field Model.col`: egy sor, ha a modell mezője egy szűretlen kérés-adattal író hívással tömegesen értékadható
/// (`mass-assignable: OrderController::store L31 Order::create($request->all())`); `None`, ha nincs ilyen hívás.
pub(crate) fn mass_assignable(root: &Path, model: &str) -> Option<String> {
    let found = ProjectSource::new(root, Analyzer::shared())
        .with_files(|files| {
            let php: Vec<(&Path, &FileGraph)> = files
                .iter()
                .filter(|f| f.code && f.path.extension().is_some_and(|e| e == "php"))
                .map(|f| (f.path, f.graph))
                .collect();
            let mut laravel = Laravel::new(root);
            laravel.scan_models(php.iter().copied(), &DiskProjectFiles);
            let data = laravel.model_data()?;
            let facts: Vec<Facts<'_>> = php
                .iter()
                .map(|&(path, graph)| (path.to_str().unwrap_or(""), graph))
                .collect();
            let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            let rel = |path: &str| {
                super::project::relative(Path::new(path), root, &base)
                    .unwrap_or_else(|| path.to_owned())
            };
            let read = |path: &str| std::fs::read_to_string(path).ok();
            let mut found = mass_assign::scan(&facts, data, &rel, &read);
            found.retain(|f| f.model == model || short_class(&f.model) == model);
            Some(found)
        })
        .ok()??;
    let first = found.first()?;
    let more = found.len() - 1;
    let mut line = format!(
        "mass-assignable: {} L{} {}",
        first.holder.replace('@', "::"),
        first.line,
        first.call
    );
    if more > 0 {
        let _ = write!(line, " (+{more})");
    }
    Some(line)
}

/// Miért bizonytalan a találat (röviden).
fn doubt_text(lang: Lang, doubt: &Doubt) -> String {
    match doubt {
        Doubt::Unresolved(name) => crate::tfl!(
            lang,
            "custom middleware {name} not resolved",
            "a(z) {name} egyedi middleware nem oldható fel"
        ),
        Doubt::NoAbort(name) => crate::tfl!(
            lang,
            "custom middleware {name}: no abort found",
            "a(z) {name} egyedi middleware-ben nincs abort"
        ),
        Doubt::Ambiguous(count) => crate::tfl!(
            lang,
            "action resolves to {count} methods",
            "az akció {count} metódusra oldódik"
        ),
        Doubt::Owner => crate::tfl!(
            lang,
            "owner of the written record unknown",
            "az írt rekord gazdája ismeretlen"
        ),
    }
}

/// Az `authz` sor.
fn authz_line(lang: Lang, f: &AuthzFinding) -> String {
    let mark = if f.guess { "?" } else { "⚠" };
    let name = f
        .name
        .as_ref()
        .map_or_else(String::new, |name| format!(" ({name})"));
    let why = f
        .doubts
        .iter()
        .map(|d| doubt_text(lang, d))
        .collect::<Vec<_>>()
        .join(", ");
    let tail = match (f.partial, f.guess) {
        (true, false) => crate::tfl!(
            lang,
            "partial: authorization on some paths only",
            "részleges: csak egyes útvonalakon van ellenőrzés"
        ),
        (true, true) => crate::tfl!(lang, "partial; {why}", "részleges; {why}"),
        (false, false) => crate::tfl!(
            lang,
            "no authorization on any path",
            "egyetlen útvonalon sincs jogosultság-ellenőrzés"
        ),
        (false, true) => why,
    };
    format!(
        "{mark} authz  {} {}{name} {} → db write {}  ({tail})",
        f.verb, f.uri, f.action, f.write
    )
}

/// A `mass-assign` sor.
fn mass_line(f: &MassFinding) -> String {
    let mark = if f.guess { "?" } else { "⚠" };
    let model = short_class(&f.model);
    let why = match f.why {
        Why::NoFillable => format!("{model}: no $fillable"),
        Why::Forced => format!("{model}: bypasses $fillable"),
        Why::Unguarded => format!("{model}: Model::unguard() is called"),
    };
    let cols = if f.sensitive.is_empty() {
        String::new()
    } else {
        format!(" (cols: {})", f.sensitive.join(", "))
    };
    format!(
        "{mark} mass-assign  {} L{} {} — {why}{cols}",
        f.holder, f.line, f.call
    )
}

/// A kihagyott route-ok lábléce (üres, ha nincs ilyen); `--full` alatt a felsorolásuk is.
fn skipped_lines(found: &Findings, lang: Lang, full: bool) -> Vec<String> {
    let public = found.authz.skipped.iter().filter(|s| s.public).count();
    let own = found.authz.skipped.len() - public;
    let mut parts = Vec::new();
    if own > 0 {
        parts.push(crate::tfl!(
            lang,
            "{own} self-scoped",
            "{own} saját hatókörű"
        ));
    }
    if public > 0 {
        parts.push(crate::tfl!(
            lang,
            "{public} public routes (no auth)",
            "{public} nyilvános route (auth nélkül)"
        ));
    }
    let guarded = found.authz.guarded;
    let mut extra = Vec::new();
    if full && guarded > 0 {
        extra.push(crate::tfl!(
            lang,
            "guarded by custom middleware: {guarded}",
            "egyedi middleware védi: {guarded}"
        ));
    }
    if parts.is_empty() {
        return extra;
    }
    let parts = parts.join(" · ");
    let hint = if full { "" } else { " — --full" };
    let mut lines = vec![crate::tfl!(
        lang,
        "skipped: {parts}{hint}",
        "kihagyva: {parts}{hint}"
    )];
    if full {
        lines.extend(found.authz.skipped.iter().map(|s| {
            let why = if s.public { "public" } else { "self" };
            format!("  {why}  {}", s.route)
        }));
    }
    lines.extend(extra);
    lines
}

/// A szöveges kimenet: fejléc, a jogosultság-megjegyzés, a találatok (a két fajta felváltva fér a korlátba).
fn render(found: &Findings, lang: Lang, full: bool) -> String {
    let (authz_count, mass_count) = (found.authz.findings.len(), found.mass.len());
    let footer = skipped_lines(found, lang, full);
    if authz_count + mass_count == 0 {
        let mut out = crate::tfl!(
            lang,
            "risks · no findings\nchecked: authz on {} write routes with db writes · mass-assign on {} models\n",
            "kockázatok · nincs találat\nvizsgálva: jogosultság {} író route-on (adatbázis-írással) · tömeges értékadás {} modellen\n",
            found.authz.checked,
            found.models
        );
        for line in footer {
            out.push_str(&line);
            out.push('\n');
        }
        return out;
    }
    let mut lines = vec![
        crate::tfl!(
            lang,
            "risks · {} findings (authz: {authz_count} · mass-assign: {mass_count})",
            "kockázatok · {} találat (jogosultság: {authz_count} · tömeges értékadás: {mass_count})",
            authz_count + mass_count
        ),
        crate::tfl!(
            lang,
            "authz: auth/verified middleware counts as authentication only",
            "jogosultság: az auth/verified middleware csak azonosítás"
        ),
    ];
    let mut authz: Vec<&AuthzFinding> = found.authz.findings.iter().collect();
    // a hiányzó az részlegesnél előbb; a biztos a bizonytalannál előbb
    authz.sort_by_key(|f| (f.partial, f.guess));
    let mut mass: Vec<&MassFinding> = found.mass.iter().collect();
    // az érzékeny oszlopos modell előbb; a biztos a bizonytalannál előbb
    mass.sort_by_key(|f| (f.sensitive.is_empty(), f.guess));
    let slots = if full {
        usize::MAX
    } else {
        MAX_LINES - HEADER_LINES - 1 - footer.len()
    };
    let (mut authz_take, mut mass_take) = (authz.len(), mass.len());
    if authz_take + mass_take > slots {
        // a két fajta osztozik a helyen: egyik sem szorul ki teljesen
        authz_take = authz_take.min(slots.div_ceil(2).max(slots.saturating_sub(mass_take)));
        mass_take = mass_take.min(slots - authz_take);
    }
    lines.extend(authz.iter().take(authz_take).map(|f| authz_line(lang, f)));
    lines.extend(mass.iter().take(mass_take).map(|f| mass_line(f)));
    let hidden = authz_count + mass_count - authz_take - mass_take;
    if hidden > 0 {
        lines.push(crate::tfl!(
            lang,
            "+{hidden} more (--full)",
            "+{hidden} további (--full)"
        ));
    }
    lines.extend(footer);
    lines.join("\n") + "\n"
}
