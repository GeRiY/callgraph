//! Parancssori argumentumok: az alparancsok (`show`, `callers`, `locate` …), a parancsszó nélküli alak
//! (`callgraph <út|fájl::metódus> [kapcsolók]` = `show`, lásd `bare_args`), a nyers JSON-elemzés
//! (`callgraph [--json] [--lang <id,...>] [--cache <fájl>] [--no-cache] <fájl|mappa> [...]`) és a cache-takarítás
//! (`callgraph prune [--cache <fájl>] [--dry-run]`).

use std::path::PathBuf;

use crate::error::{CallgraphError, Result};
use crate::lang::LanguageRegistry;
use crate::query::format::BodyMode;

use super::bare_args::{bare_path_is_show, normalize, unknown_command, unknown_format};
use super::field_args::parse_field;
use super::generate_args::{parse_gen, parse_undo};
use super::help_args::{brief, parse_help};
use super::impact_args::parse_impact;
use super::next_args::parse_next;
use super::profile_args::{LayerArgs, parse_profile};
use super::rename_args::parse_rename;
use super::stats_args::parse_stats;
use super::telemetry_args::{TelemetryAction, parse_telemetry};
use super::trace_args::parse_trace;
use super::uses_args::{parse_deps, parse_uses};

/// A nyers JSON-elemzés használata (`callgraph help json`); a puszta út nézetét a `bare_path_is_show` dönti el.
pub(super) fn usage() -> String {
    let plain = if bare_path_is_show() {
        crate::t!(
            "without them `callgraph <file|dir>` is the outline: callgraph help show",
            "nélkülük a `callgraph <fájl|mappa>` az outline: callgraph help show"
        )
    } else {
        crate::t!(
            "a plain `callgraph <file|dir>` gives it too",
            "a puszta `callgraph <fájl|mappa>` is ezt adja"
        )
    };
    crate::tf!(
        "callgraph [--json] [--lang <id,...>] [--cache <file>] [--no-cache] <file|dir> [...]  (the raw analysis as JSON lines, one object per file, with method bodies: machine output; any of these switches selects it, {plain}; any command: --no-gitignore = ignore the .gitignore files)",
        "callgraph [--json] [--lang <id,...>] [--cache <fájl>] [--no-cache] <fájl|mappa> [...]  (a nyers elemzés JSON-sorokként, fájlonként egy objektum, metódustörzsekkel: gépi kimenet; e kapcsolók bármelyike ezt kéri, {plain}; bármely parancsnál: --no-gitignore = a .gitignore fájlok nélkül)"
    )
}

pub(super) fn prune_usage() -> &'static str {
    crate::t!(
        "callgraph prune [<dir|file> ...] [--cache <file>] [--dry-run]",
        "callgraph prune [<mappa|fájl> ...] [--cache <fájl>] [--dry-run]"
    )
}

pub(super) fn callers_usage() -> &'static str {
    crate::t!(
        "callgraph callers <file>::<method> [--depth N] [--project <dir>] [--full]  (the callers of that definition: certain ones, then name-only \"?\"; <method> may be Type::method or name@L<line>) | callgraph callers <Class>.<field> [--depth N]  (PHP, who can change it: level 0 = the writes, then the callers of the writing methods) | callgraph callers <pattern> [--depth N] [--project <dir>] [--by-layer] [--format json]  (Type::method: sectioned text like <file>::<method>; other patterns, --by-layer, --format json: JSON lines)",
        "callgraph callers <fájl>::<metódus> [--depth N] [--project <mappa>] [--full]  (a definíció hívói: a biztosak, utána a csak név szerintiek \"?\"; a <metódus> Típus::metódus vagy név@L<sor> is lehet) | callgraph callers <Osztály>.<mező> [--depth N]  (PHP, ki változtathatja meg: 0. szint = az írások, utána az író metódusok hívói) | callgraph callers <minta> [--depth N] [--project <mappa>] [--by-layer] [--format json]  (Típus::metódus: szakaszolt szöveg, mint a <fájl>::<metódus>; más minta, --by-layer, --format json: JSON-sorok)"
    )
}

/// A `callers` célja definícióként: `<fájl>::<metódus>` vagy `<fájl>::<Konténer>::<metódus>`, ha a `::` előtti
/// rész létező fájl (a munkakönyvtárhoz, vagy a `project` mappához képest). Más (minta, JS-kulcs): `None`.
fn definition_target(target: &str, project: Option<&std::path::Path>) -> Option<(PathBuf, String)> {
    for (at, _) in target.match_indices("::") {
        let (file, method) = (&target[..at], &target[at + 2..]);
        if file.is_empty() || method.is_empty() {
            continue;
        }
        let direct = PathBuf::from(file);
        let found = if direct.is_file() {
            Some(direct)
        } else {
            project
                .map(|root| root.join(file))
                .filter(|joined| joined.is_file())
        };
        if let Some(found) = found {
            return Some((found, method.to_owned()));
        }
    }
    None
}

/// A reguláris kifejezés jelei, amelyek fájl-útban nem szoktak állni: ilyen bal oldal minta, nem út.
const PATTERN_MARKS: [char; 12] = ['(', ')', '[', ']', '{', '}', '|', '^', '$', '*', '+', '?'];

/// A `callers` mintája fájlnak látszó céllal — `(fájl, metódus)` —, ha a `::` előtti rész útvonal: van benne `/`,
/// vagy regisztrált forrás-kiterjesztésre végződik (`app\Payments\Gateway.php` is), és nincs benne reguláris
/// kifejezés jele. A névteres `App\Services\Mailer::send` és a `(^|::|\.|->)save$` minta nem az. A fájl létezését
/// nem vizsgálja: a minta-keresés ezzel dönti el nulla találatnál, hogy elgépelt útról van-e szó (akkor hiba a
/// leghasonlóbb indexelt fájllal), vagy csak nincs hívó. A létező JS-kulcs (`useForm.js::submit`) így minta marad.
pub(crate) fn path_like_target(pattern: &str) -> Option<(&str, &str)> {
    let extensions = LanguageRegistry::with_defaults().extensions();
    for (at, _) in pattern.match_indices("::") {
        let (file, method) = (&pattern[..at], &pattern[at + 2..]);
        if file.is_empty() || method.is_empty() {
            continue;
        }
        if file.contains(PATTERN_MARKS) {
            return None;
        }
        // Windows-út (`\`) is: a kiterjesztés az utolsó tagé
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let source = name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty() && extensions.contains(&ext.to_ascii_lowercase().as_str())
        });
        if source || file.contains('/') {
            return Some((file, method));
        }
    }
    None
}

/// `Osztály.mező` alakú `callers`-cél (`Order.status`, `App\Models\Order.status`): egyetlen `.`-tal elválasztott
/// azonosító-pár, az osztály rövid neve nagybetűvel kezdődik, nincs benne `::`, út vagy reguláris jel. Csak az alakot
/// nézi: hogy valóban egy PHP-osztály mezője-e, a parancs dönti el (ha nem, a cél minta marad, mint eddig).
pub(crate) fn field_target(pattern: &str) -> bool {
    let identifier = |text: &str| {
        !text.is_empty()
            && !text.starts_with(|c: char| c.is_ascii_digit())
            && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    let Some((class, field)) = pattern.rsplit_once('.') else {
        return false;
    };
    let class = class.trim_start_matches('\\');
    let short = class.rsplit('\\').next().unwrap_or(class);
    short.starts_with(|c: char| c.is_ascii_uppercase())
        && class.split('\\').all(identifier)
        && identifier(field)
}

pub(super) fn show_usage() -> &'static str {
    crate::t!(
        "callgraph show [--project <root>] [--label <name>] [--format <f>] [--body [--doc|--raw]|--lines <n>-<m>|--strings <pattern>|--const <pattern>|--uses <X>] [--grep <pattern>] [--category <cat,...>] [--depth N] [--budget [N]] [--guess] [--compact] [--notes <pattern>] [--layer <name,...>] [--layers] [--by-layer] [--full] <path[::m]>...",
        "callgraph show [--project <gyökér>] [--label <név>] [--format <f>] [--body [--doc|--raw]|--lines <n>-<m>|--strings <minta>|--const <minta>|--uses <X>] [--grep <minta>] [--category <kat,...>] [--depth N] [--budget [N]] [--guess] [--compact] [--notes <minta>] [--layer <név,...>] [--layers] [--by-layer] [--full] <út[::m]>..."
    )
}

pub(super) fn note_usage() -> &'static str {
    crate::t!(
        "callgraph note add <file>[::<method>] \"<text>\" | note list [<path>] | note rm <id>  [--project <alias|root>]",
        "callgraph note add <fájl>[::<metódus>] \"<szöveg>\" | note list [<út>] | note rm <id>  [--project <alias|gyökér>]"
    )
}

pub(super) fn refresh_usage() -> &'static str {
    crate::t!(
        "callgraph refresh [--project <alias|root>] [--background] [<file|dir> ...]  (no path: every changed / new / deleted file of the project)",
        "callgraph refresh [--project <alias|gyökér>] [--background] [<fájl|mappa> ...]  (út nélkül: a projekt minden változott / új / törölt fájlja)"
    )
}

pub(super) fn hook_usage() -> &'static str {
    crate::t!(
        "callgraph hook install|install-session|install-nudge|uninstall-nudge|uninstall|status [--settings <file>]  (Claude Code hooks: PostToolUse background refresh after Edit / Write / MultiEdit; SessionStart recommended settings and update notice; install-nudge = opt-in PreToolUse hint Grep/Read to locate; default settings: ~/.claude/settings.json) | callgraph hook post-edit|session-start|pre-nudge  (run by the hooks) | callgraph hook never hook|mcp|telemetry  (stop recommending it) | callgraph hook reset [item]  (recommend again)",
        "callgraph hook install|install-session|install-nudge|uninstall-nudge|uninstall|status [--settings <fájl>]  (Claude Code-hookok: PostToolUse háttér-frissítés Edit / Write / MultiEdit után; SessionStart ajánlott beállítások és frissítés-értesítés; install-nudge = opt-in PreToolUse tipp Grep/Read helyett locate; alapértelmezett beállítások: ~/.claude/settings.json) | callgraph hook post-edit|session-start|pre-nudge  (a hookok futtatják) | callgraph hook never hook|mcp|telemetry  (többé ne ajánlja) | callgraph hook reset [tétel]  (újra ajánlja)"
    )
}

pub(super) fn setup_usage() -> &'static str {
    crate::t!(
        "callgraph setup [--client claude,cursor,codex,vscode,windsurf] [--project <dir> | --user] [--dry-run] [--uninstall] [--yes]  (writes the MCP server entry and a use-callgraph-first rule for each client; default: the clients found, project scope; --dry-run writes nothing; --uninstall removes only what setup wrote; never asks, --yes is accepted for scripts)",
        "callgraph setup [--client claude,cursor,codex,vscode,windsurf] [--project <mappa> | --user] [--dry-run] [--uninstall] [--yes]  (kliensenként kiírja az MCP-szerver bejegyzést és egy callgraph-először szabályt; alapból a megtalált kliensek, projekt-hatókör; --dry-run nem ír; --uninstall csak a setup bejegyzéseit veszi ki; nem kérdez, a --yes szkriptekhez elfogadott)"
    )
}

pub(super) fn mcp_usage() -> &'static str {
    crate::t!(
        "callgraph mcp [--auto-update] [--allow <dir>]...  (MCP server on stdio; --auto-update: update itself at start, at most once a day; --allow: let the tools read this extra folder outside the project root, repeatable, or set CALLGRAPH_MCP_ALLOW; default: strict)",
        "callgraph mcp [--auto-update] [--allow <mappa>]...  (MCP-szerver stdio-n; --auto-update: indításkor frissíti magát, naponta legfeljebb egyszer; --allow: az eszközök a projekt-gyökéren kívüli ezen mappát is olvashatják, ismételhető, vagy a CALLGRAPH_MCP_ALLOW környezeti változó; alapból szigorú)"
    )
}

/// A `show` út nélkül: egysoros hiba a leggyakoribb alakokkal.
fn missing_path() -> CallgraphError {
    CallgraphError::Usage(
        crate::t!(
            "missing <path>: callgraph <file|dir>[::method] [--grep <name> | --format <f> | --body …] (callgraph help show)",
            "hiányzik az <út>: callgraph <fájl|mappa>[::metódus] [--grep <név> | --format <f> | --body …] (callgraph help show)"
        )
        .into(),
    )
}

/// A `show --depth` hibás értéke.
fn bad_depth(value: &str) -> CallgraphError {
    CallgraphError::Usage(crate::tf!(
        "--depth expects a positive integer (got: {value}) (callgraph help show)",
        "a --depth pozitív egészet vár (kaptam: {value}) (callgraph help show)"
    ))
}

/// Globális kapcsoló minden projektet bejáró parancshoz (`show`, `locate`, `profile`, `refresh`, `callers`, elemzés):
/// a `.gitignore` fájlok nem számítanak (a `.callgraphignore` és a beépített kihagyott mappák igen).
pub const NO_GITIGNORE_FLAG: &str = "--no-gitignore";

/// A globális `--no-gitignore` kapcsoló kivétele az argumentumok közül (bárhol, az első `--` előtt); `true`, ha
/// szerepelt. A belépő ilyenkor `CALLGRAPH_GITIGNORE=0`-t állít be, így a bejáró (`io::FileWalker`) és a
/// gyermek-folyamatok (háttér-`refresh`) is ezt látják.
pub fn take_no_gitignore(args: &mut Vec<String>) -> bool {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let before = args.len();
    let mut at = 0;
    args.retain(|a| {
        at += 1;
        at > end || a != NO_GITIGNORE_FLAG
    });
    args.len() != before
}

/// A `hook` alparancs művelete (Claude Code-hookok: fájl-írás utáni frissítés, session-indítás; `crate::hook`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookAction {
    /// A hook maga: a stdin JSON-jából a szerkesztett fájl háttér-frissítése.
    PostEdit,
    /// A hook felvétele a `settings.json`-ba (idempotens, `.bak` mentéssel).
    Install,
    /// A hook eltávolítása a `settings.json`-ból.
    Uninstall,
    /// Telepítve van-e.
    Status,
    /// A `SessionStart` hook maga: ajánlások és frissítés-értesítés a session elején.
    SessionStart,
    /// A `SessionStart` hook felvétele a `settings.json`-ba.
    InstallSession,
    /// A `PreToolUse` tipp-hook maga: Grep / Read előtt nem blokkoló `locate`-tipp.
    PreNudge,
    /// A tipp-hook felvétele a `settings.json`-ba.
    InstallNudge,
    /// Csak a tipp-hook eltávolítása.
    UninstallNudge,
    /// Egy ajánlás végleges elhallgattatása (`hook never hook|mcp|telemetry`).
    Never(String),
    /// Az ajánlások állapotának visszaállítása (egy tételé, vagy tétel nélkül mindegyiké).
    Reset(Option<String>),
}

/// A `note` alparancs művelete (PILOT: jegyzetek fájlhoz / metódushoz).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteAction {
    /// Új jegyzet: `<fájl>[::<metódus>]` és a szöveg.
    Add { target: String, text: String },
    /// Jegyzetek listája, opcionálisan egy fájl / mappa alatt.
    List { path: Option<String> },
    /// Jegyzet törlése azonosító szerint.
    Rm { id: String },
}

/// A feldolgozott parancssori argumentumok — alparancsonként egy változat (Command minta bemenete). Futásonként
/// egyszer jön létre, ezért a nagy `Show`-változat dobozolása nem érné meg.
#[derive(Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum CliArgs {
    /// Elemzendő fájlok és mappák; `cache`: explicit cache-fájl (`None` = alapértelmezett), `no_cache`: kikapcsolva.
    Analyze {
        paths: Vec<PathBuf>,
        lang: Option<Vec<String>>,
        cache: Option<PathBuf>,
        no_cache: bool,
    },
    /// Cache-takarítás, opcionális cache-útvonallal és írás nélküli móddal.
    Prune {
        paths: Vec<PathBuf>,
        cache: Option<PathBuf>,
        dry_run: bool,
    },
    /// Projekt-szintű fordított hívó-keresés.
    Callers {
        pattern: String,
        depth: usize,
        project: Option<PathBuf>,
        /// `--by-layer`: a hívók rétegek szerint rendezve, `layer` mezővel.
        by_layer: bool,
        /// `--format json`: JSON-sorok (különben a `Típus::metódus` minta szakaszolt szöveget ad).
        json: bool,
    },
    /// Definícióhoz horgonyzott hívó-keresés: `callers <fájl>::<metódus>` (a fájl létezik), vagy `callers
    /// <Osztály>.<mező>` (üres `file`: a mező írói és azok hívói).
    CallersOf {
        file: PathBuf,
        /// A metódus neve, vagy `Konténer::név` / `Ns\Konténer::név` / `név@L<sor>`; üres `file` mellett a teljes
        /// `Osztály.mező` cél.
        method: String,
        depth: usize,
        project: Option<PathBuf>,
        /// `--full`: a kimeneti korlát nélkül.
        full: bool,
    },
    /// Egy vagy több fájl gráfjának lekérdezése.
    Show {
        paths: Vec<PathBuf>,
        project: Option<PathBuf>,
        label: Option<String>,
        format: String,
        full: bool,
        limit: Option<usize>,
        lines: Option<String>,
        strings: Option<String>,
        const_filter: Option<String>,
        body: bool,
        /// A `--body` nézete: tömör (alap), `--doc` (docblockkal) vagy `--raw` (szűretlen); mindkettő `--body`-t is jelent.
        body_mode: BodyMode,
        grep: Option<String>,
        category: Option<Vec<String>>,
        depth: usize,
        guess: bool,
        notes: Option<String>,
        /// A réteg-kapcsolók (`--layer`, `--layers`, `--by-layer`; `profile_args.rs`).
        layers: LayerArgs,
        /// `--compact`: the `--grep --depth N` output as a file-grouped list without call-site code.
        compact: bool,
        /// `--tests`: a `--strings` a tesztfájlok találatait is kiírja.
        tests: bool,
        /// `--budget [N]`: a `--format layout` bájt-keretes, fájlnév nélküli mappa-indexe.
        budget: Option<usize>,
    },
    /// `profile [--project <alias|mappa>] [--full] [--with-vendor] [--packages]`: a projekt-profil (architektúra,
    /// rétegek, minták); `with_vendor`: a beágyazott külső kód is számít; `packages`: a közvetlen függőségek listája.
    Profile {
        project: Option<String>,
        full: bool,
        with_vendor: bool,
        packages: bool,
    },
    /// `note add|list|rm` (PILOT); `project`: alias vagy gyökér-út.
    Note {
        action: NoteAction,
        project: Option<String>,
    },
    /// `refresh`: a megadott fájlok / mappák (út nélkül a teljes projekt) naprakészre hozása a projekt-gráfban;
    /// `project`: alias vagy gyökér-út; `background`: leválasztott folyamatban, azonnal visszatér.
    Refresh {
        paths: Vec<PathBuf>,
        project: Option<String>,
        background: bool,
    },
    /// `locate`: kiindulópont-kereső a feladat neveire / fogalmaira; `all`: minden egyező fájl (alapból 5);
    /// `project`: alias vagy gyökér-út.
    Locate {
        terms: Vec<String>,
        all: bool,
        project: Option<String>,
    },
    /// `uses <csomag> [--calls]`: hol és hogyan használja a projekt egy függőségét; `calls`: fájlonként minden
    /// hívás-sor; `project`: alias vagy gyökér-út.
    Uses {
        package: String,
        calls: bool,
        project: Option<String>,
    },
    /// `trace <cél>`: a feladat-szelet egy route-ra, controller-akcióra vagy oldalra (egy tömör lánc); `project`:
    /// alias vagy gyökér-út; `effects`: `--effects [--depth N]`, a hívásmélység (a cél mellékhatásai a szelet helyett);
    /// `to`: `--to <B> [--depth N]`, a másik végpont és a hívásmélység (hívás-út a cél és a B között); `budget`:
    /// `--budget [N]`, a token-keret (a cél módosításához kellő kontextus).
    Trace {
        target: String,
        project: Option<String>,
        effects: Option<usize>,
        to: Option<(String, usize)>,
        /// `--to <C>` másodszor, harmadszor…: a további végpontok (két vagy több `--to`: az összekötő fa, `crate::algo::connect`).
        extra_to: Vec<String>,
        budget: Option<usize>,
        /// `--effects --full`: minden hívási hely (alapból célonként legfeljebb 4).
        full: bool,
    },
    /// `field <Osztály>.<mező>`: egy PHP-osztály mezőjének írásai / olvasásai, Laravel-modellnél minden érintési pontja (`crate::field`); `project`: alias vagy
    /// gyökér-út.
    Field {
        target: String,
        project: Option<String>,
    },
    /// `show [<út>] --uses <X> [--full]`: minden, ami X-hez nyúl (PHP, JS / TS / Vue, Python) (`crate::uses`); a `path` üres = a gyökér.
    Touches {
        target: String,
        path: Option<PathBuf>,
        project: Option<PathBuf>,
        full: bool,
        tests: bool,
    },
    /// `impact [--diff [<tartomány>|-]] [--staged] [--depth N] [--compact] [--format json]`: mit érint a jelenlegi
    /// változtatás (`crate::impact`); `project`: alias vagy gyökér-út.
    Impact {
        source: crate::impact::DiffSource,
        depth: usize,
        project: Option<String>,
        compact: bool,
        json: bool,
        full: bool,
        cochange: bool,
    },
    /// `deps`: fölösleges, hiányzó és csak dev függőségek; `project`: alias vagy gyökér-út.
    Deps { project: Option<String> },
    /// `hook post-edit|install|uninstall|status`; `settings`: a Claude Code `settings.json` helye (alapból
    /// `~/.claude/settings.json`).
    Hook {
        action: HookAction,
        settings: Option<PathBuf>,
    },
    /// `stats [--events] [--days N]`: a helyi használati statisztika az elmúlt N napról (`crate::stats`);
    /// `--events`: a helyi eseménynapló és a leggyakoribb parancs-átmenetek; `--clear`: a helyi adat törlése.
    Stats {
        days: u32,
        events: bool,
        clear: bool,
    },
    /// `next <rN> <k>[,<k>] [--project X]`: egy korábbi eredmény javasolt következő lépése (`crate::next`).
    Next {
        id: String,
        choices: Vec<usize>,
        project: Option<String>,
    },
    /// `next --eval [--project X]`: a helyi napló kiértékelése (a tanuló rangsoroló offline vizsgálata).
    NextEval { project: Option<String> },
    /// `gen '<kifejezés>' [--dry|--write|--into|--replace …]`: kód-generálás rövid kifejezésből (`crate::generate`).
    Generate {
        request: crate::generate::GenRequest,
        project: Option<String>,
        /// `--in <Osztály::metódus>`: a címzett soroknak ezen a szimbólumon belül kell lenniük.
        pin: Option<String>,
    },
    /// `rename <route|class|method> <régi> <új> [--dry] [--strings] [--keep-table]`: biztonságos átnevezés (`crate::rename`).
    Rename {
        request: crate::rename::RenameRequest,
        project: Option<String>,
    },
    /// `modify <fájl>[@rev] [szerkesztések]`: címzett sor-szerkesztés (`crate::modify`); szerkesztés-argumentum
    /// nélkül a stdin-ről.
    Modify {
        request: crate::modify::ModifyRequest,
        project: Option<String>,
    },
    /// `undo [<fájl>]`: a legutóbbi generátor-módosítás visszavonása a `.callgraph/backups/` mappából.
    Undo {
        file: Option<String>,
        project: Option<String>,
    },
    /// `telemetry on|off|status|preview`: a helyi statisztika opt-in beküldése (`crate::stats::telemetry`).
    Telemetry { action: TelemetryAction },
    /// `--version` / `-V`: a verzió és a platform.
    Version,
    /// `--help` / `-h` / `help`: a rövid súgó; `help <téma>` / `<parancs> --help`: a téma (`all` = a teljes súgó).
    Help { topic: Option<String> },
    /// `gen --help` / `gen -h`: a generátor súgó-szakasza.
    GenHelp,
    /// `mcp [--auto-update] [--allow <mappa>]…`: MCP-szerver stdio-n; `--auto-update`: indításkor naponta egyszer
    /// frissít; `--allow`: a projekt-gyökéren kívüli, engedélyezett mappa (alapból az őr szigorú).
    Mcp {
        auto_update: bool,
        /// `--allow <mappa>` (ismételhető): további gyökerek, amelyek alatti utakat az MCP-őr elfogad.
        allow: Vec<String>,
    },
    /// `setup [--client <lista>] [--project <mappa> | --user] [--dry-run] [--uninstall] [--yes]`: callgraph bekötése az
    /// AI-kliensekbe (`crate::setup`); `clients` üres: észlelés.
    Setup {
        clients: Vec<crate::setup::Client>,
        project: Option<PathBuf>,
        user: bool,
        dry_run: bool,
        uninstall: bool,
    },
    /// Skill-parancs (`project`, `feedback`, `wrap`, `error`, `set-lang`, `self-update`) nyers argumentumokkal.
    Skill { command: String, args: Vec<String> },
}

impl CliArgs {
    /// `setup [--client <lista>] [--project <mappa> | --user] [--dry-run] [--uninstall] [--yes]`.
    fn parse_setup(args: &[String]) -> Result<Self> {
        let usage = || CallgraphError::Usage(setup_usage().into());
        let (mut clients, mut project, mut user, mut dry_run, mut uninstall) =
            (Vec::new(), None, false, false, false);
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f, Some(v.to_owned())),
                _ => (arg.as_str(), None),
            };
            match flag {
                "--client" | "--project" => {
                    let value = inline.or_else(|| rest.next().cloned()).ok_or_else(usage)?;
                    if flag == "--project" {
                        project = Some(PathBuf::from(value));
                    } else {
                        for name in value.split(',').filter(|n| !n.trim().is_empty()) {
                            if name.trim().eq_ignore_ascii_case("all") {
                                clients.extend(crate::setup::Client::ALL);
                            } else {
                                clients.push(crate::setup::Client::parse(name).ok_or_else(usage)?);
                            }
                        }
                    }
                }
                "--user" if inline.is_none() => user = true,
                "--dry-run" if inline.is_none() => dry_run = true,
                "--uninstall" if inline.is_none() => uninstall = true,
                "--yes" | "-y" if inline.is_none() => {}
                _ => return Err(usage()),
            }
        }
        if user && project.is_some() {
            return Err(usage());
        }
        let mut seen = Vec::new();
        clients.retain(|c| {
            let new = !seen.contains(c);
            seen.push(*c);
            new
        });
        Ok(Self::Setup {
            clients,
            project,
            user,
            dry_run,
            uninstall,
        })
    }

    /// `mcp [--auto-update] [--allow <mappa>]…` (a `--allow=<mappa>` alak is jó).
    fn parse_mcp(args: &[String]) -> Result<Self> {
        let usage = || CallgraphError::Usage(mcp_usage().into());
        let (mut auto_update, mut allow) = (false, Vec::new());
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            if arg == crate::mcp::AUTO_UPDATE_FLAG {
                auto_update = true;
            } else if arg == "--allow" {
                allow.push(rest.next().ok_or_else(usage)?.clone());
            } else if let Some(dir) = arg.strip_prefix("--allow=") {
                allow.push(dir.to_owned());
            } else {
                return Err(usage());
            }
        }
        Ok(Self::Mcp { auto_update, allow })
    }

    /// A program neve nélküli argumentumlistából állít elő parancsot. A parancsszó nélküli alak (`<út> --grep x`,
    /// `<fájl>::m --body`, `<fájl>`) `show`-ként értelmeződik (`bare_args`); a hosszú használati hiba egy sorra rövidül
    /// (`help_args::brief`).
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Self> {
        let args: Vec<String> = args.into_iter().collect();
        if args.len() == 1 && matches!(args[0].as_str(), "--version" | "-V" | "version") {
            return Ok(Self::Version);
        }
        if let Some(help) = parse_help(&args) {
            return help;
        }
        let args = normalize(args);
        if let Some(message) = unknown_command(&args, crate::i18n::lang()) {
            return Err(CallgraphError::Usage(message));
        }
        let command = args.first().cloned().unwrap_or_default();
        Self::dispatch(&args)
            .map_err(|error| brief(&command, args.get(1..).unwrap_or_default(), error))
    }

    /// Az első szó szerinti alparancs; ami nem alparancs, az a nyers JSON-elemzés útjai és kapcsolói.
    fn dispatch(args: &[String]) -> Result<Self> {
        if args.first().is_some_and(|a| a == "mcp") {
            return Self::parse_mcp(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "setup") {
            return Self::parse_setup(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "prune") {
            return Self::parse_prune(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "callers") {
            return Self::parse_callers(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "note") {
            return Self::parse_note(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "show") {
            return Self::parse_show(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "refresh") {
            return Self::parse_refresh(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "locate") {
            return Self::parse_locate(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "uses") {
            return parse_uses(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "trace") {
            return parse_trace(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "field") {
            return parse_field(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "impact") {
            return parse_impact(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "deps") {
            return parse_deps(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "hook") {
            return Self::parse_hook(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "profile") {
            return parse_profile(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "stats") {
            return parse_stats(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "next") {
            return parse_next(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "gen") {
            return parse_gen(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "rename") {
            return parse_rename(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "undo") {
            return parse_undo(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "modify") {
            return super::generate_args::parse_modify(&args[1..]);
        }
        if args.first().is_some_and(|a| a == "telemetry") {
            return parse_telemetry(&args[1..]);
        }
        // a skill-parancsok maguk értelmezik az argumentumaikat (a hibáik error-id-t kapnak)
        if let Some(command) = args.first().filter(|a| {
            matches!(
                a.as_str(),
                "project"
                    | "feedback"
                    | "wrap"
                    | "error"
                    | "set-lang"
                    | "self-update"
                    | "usage-check"
            )
        }) {
            return Ok(Self::Skill {
                command: command.clone(),
                args: args[1..].to_vec(),
            });
        }
        Self::parse_analyze(args.to_vec())
    }

    fn parse_show(args: &[String]) -> Result<Self> {
        let mut opts = ShowOpts::scan(args)?;
        // a hibás formátumnév itt bukik el: a lista a valódi formátumoké, a gyakori tévesztés a jó nézetre mutat
        if let Some(message) = unknown_format(&opts.format, crate::i18n::lang()) {
            return Err(CallgraphError::Usage(message));
        }
        if opts.budget.is_some() && opts.format != "layout" {
            return Err(CallgraphError::Usage(
                crate::t!(
                    "--budget [N] needs --format layout",
                    "a --budget [N] mellé --format layout kell"
                )
                .into(),
            ));
        }
        if let Some(target) = opts.touches {
            return Ok(Self::Touches {
                target,
                path: opts.paths.into_iter().next(),
                project: opts.project,
                full: opts.full,
                tests: opts.tests,
            });
        }
        if opts.paths.is_empty() {
            // réteg-kapcsolóhoz (`--layer`, `--layers`, `--by-layer`) út nélkül a projekt gyökere (mint a `profile`-nál);
            // a mappa-nézetekhez (`--format hotspots|arch|unused|clusters|routes…`) szintén; a fájl-nézetek (outline, json,
            // gráf-rajz, törzs) és a `flow` (az egész projektre túl nagy) útja nem találgatható
            let directory_view = !matches!(
                opts.format.as_str(),
                "outline"
                    | "flow"
                    | "api"
                    | "json"
                    | "jsonl"
                    | "mermaid"
                    | "dot"
                    | "body"
                    | "method-index"
                    | "grep-outline"
            );
            if !opts.layers.any() && !directory_view && opts.strings.is_none() {
                return Err(missing_path());
            }
            opts.paths
                .push(opts.project.clone().unwrap_or_else(|| PathBuf::from(".")));
        }
        Ok(Self::Show {
            paths: opts.paths,
            project: opts.project,
            label: opts.label,
            format: opts.format,
            full: opts.full,
            limit: opts.limit,
            lines: opts.lines,
            strings: opts.strings,
            const_filter: opts.const_filter,
            body: opts.body,
            body_mode: opts.body_mode,
            grep: opts.grep,
            category: opts.category,
            depth: opts.depth,
            guess: opts.guess,
            notes: opts.notes,
            layers: opts.layers,
            compact: opts.compact,
            tests: opts.tests,
            budget: opts.budget,
        })
    }

    /// `note <add|list|rm> …`; a `--project` bárhol állhat, `--` után minden szöveg (pl. `-`-sal kezdődő jegyzet).
    fn parse_note(args: &[String]) -> Result<Self> {
        let usage = || CallgraphError::Usage(note_usage().into());
        let mut project = None;
        let mut positional: Vec<String> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--" => {
                    positional.extend(args[i + 1..].iter().cloned());
                    break;
                }
                "--project" if i + 1 < args.len() => {
                    project = Some(args[i + 1].clone());
                    i += 1;
                }
                x if x.starts_with("--project=") => project = Some(x[10..].to_owned()),
                x if x.starts_with('-') && x.len() > 1 => return Err(usage()),
                x => positional.push(x.to_owned()),
            }
            i += 1;
        }
        let Some((action, rest)) = positional.split_first() else {
            return Err(usage());
        };
        let action = match (action.as_str(), rest) {
            ("add", [target, words @ ..]) if !words.is_empty() => {
                let text = words.join(" ");
                if text.trim().is_empty() {
                    return Err(usage());
                }
                NoteAction::Add {
                    target: target.clone(),
                    text,
                }
            }
            ("list" | "ls", []) => NoteAction::List { path: None },
            ("list" | "ls", [path]) => NoteAction::List {
                path: Some(path.clone()),
            },
            ("rm" | "remove", [id]) => NoteAction::Rm { id: id.clone() },
            _ => return Err(usage()),
        };
        Ok(Self::Note { action, project })
    }

    /// `refresh [--project <alias|út>] [--background] [<út>…]`; `--` után minden út.
    fn parse_refresh(args: &[String]) -> Result<Self> {
        let usage = || CallgraphError::Usage(refresh_usage().into());
        let mut paths = Vec::new();
        let mut project = None;
        let mut background = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--" => {
                    paths.extend(args[i + 1..].iter().map(PathBuf::from));
                    break;
                }
                "--background" => background = true,
                "--project" if i + 1 < args.len() => {
                    project = Some(args[i + 1].clone());
                    i += 1;
                }
                x if x.starts_with("--project=") => project = Some(x[10..].to_owned()),
                x if x.starts_with('-') && x.len() > 1 => return Err(usage()),
                x => paths.push(PathBuf::from(x)),
            }
            i += 1;
        }
        if project.as_deref().is_some_and(str::is_empty) {
            return Err(usage());
        }
        Ok(Self::Refresh {
            paths,
            project,
            background,
        })
    }

    /// `locate <kifejezés>… [--all] [--project <alias|út>]`; `--` után minden kifejezés (a `-`-sel kezdődők is);
    /// egy ismeretlen `--…` argumentum is kifejezés (CSS-változó), az egy kötőjeles ismeretlen kapcsoló hiba.
    fn parse_locate(args: &[String]) -> Result<Self> {
        let usage = || CallgraphError::Usage(crate::locate::usage().into());
        let mut terms = Vec::new();
        let mut project = None;
        let mut all = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--" => {
                    terms.extend(args[i + 1..].iter().cloned());
                    break;
                }
                "--all" => all = true,
                "--project" if i + 1 < args.len() => {
                    project = Some(args[i + 1].clone());
                    i += 1;
                }
                "--project" => return Err(usage()),
                x if x.starts_with("--project=") => project = Some(x[10..].to_owned()),
                // egy ismeretlen `--név` kifejezés (CSS custom property: `--orange-500`), nem kapcsoló
                x if x.starts_with("--") && x.len() > 2 => terms.push(x.to_owned()),
                x if x.starts_with('-') && x.len() > 1 => return Err(usage()),
                x => terms.push(x.to_owned()),
            }
            i += 1;
        }
        if terms.iter().all(|t| t.trim().is_empty())
            || project.as_deref().is_some_and(str::is_empty)
        {
            return Err(usage());
        }
        Ok(Self::Locate {
            terms,
            all,
            project,
        })
    }

    /// `hook post-edit|install|uninstall|status [--settings <fájl>]`.
    fn parse_hook(args: &[String]) -> Result<Self> {
        let usage = || CallgraphError::Usage(hook_usage().into());
        let mut action = None;
        let mut settings = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--settings" if i + 1 < args.len() => {
                    settings = Some(PathBuf::from(&args[i + 1]));
                    i += 1;
                }
                x if x.starts_with("--settings=") => settings = Some(PathBuf::from(&x[11..])),
                "never" if action.is_none() && i + 1 < args.len() => {
                    action = Some(HookAction::Never(args[i + 1].clone()));
                    i += 1;
                }
                "reset" if action.is_none() => {
                    let item = args.get(i + 1).filter(|a| !a.starts_with("--")).cloned();
                    if item.is_some() {
                        i += 1;
                    }
                    action = Some(HookAction::Reset(item));
                }
                x if action.is_none() => {
                    action = Some(match x {
                        "post-edit" => HookAction::PostEdit,
                        "install" => HookAction::Install,
                        "uninstall" | "remove" => HookAction::Uninstall,
                        "status" => HookAction::Status,
                        "session-start" => HookAction::SessionStart,
                        "install-session" => HookAction::InstallSession,
                        "pre-nudge" => HookAction::PreNudge,
                        "install-nudge" => HookAction::InstallNudge,
                        "uninstall-nudge" => HookAction::UninstallNudge,
                        _ => return Err(usage()),
                    });
                }
                _ => return Err(usage()),
            }
            i += 1;
        }
        let action = action.ok_or_else(usage)?;
        Ok(Self::Hook { action, settings })
    }

    /// `callers <minta|fájl::metódus> [kapcsolók]`: a cél az egyetlen pozicionális argumentum (bárhol állhat). Ha
    /// a cél `<fájl>::<metódus>` és a fájl létezik (a munkakönyvtárhoz vagy a `--project` mappához képest), a
    /// keresés a definícióhoz horgonyzott; a `--def` ezt kikényszeríti (hiányzó fájlnál hiba, nem minta-keresés).
    /// A fájlnak látszó, de nem létező cél ([`path_like_target`]) minta marad (JS-kulcs is lehet): a
    /// `CallersCommand` nulla találatnál hibát ad rá a leghasonlóbb indexelt fájllal (itt még nincs index).
    fn parse_callers(args: &[String]) -> Result<Self> {
        let mut pattern: Option<&String> = None;
        let mut depth = 1;
        let mut project = None;
        let mut by_layer = false;
        let mut definition = false;
        let mut full = false;
        let mut json = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--format" if i + 1 < args.len() => {
                    match args[i + 1].as_str() {
                        "json" => json = true,
                        "text" => json = false,
                        _ => return Err(CallgraphError::Usage(callers_usage().into())),
                    }
                    i += 2;
                }
                "--by-layer" => {
                    by_layer = true;
                    i += 1;
                }
                "--full" => {
                    full = true;
                    i += 1;
                }
                "--def" => {
                    definition = true;
                    i += 1;
                }
                "--depth" if i + 1 < args.len() => {
                    depth = args[i + 1]
                        .parse()
                        .map_err(|_| CallgraphError::Usage(callers_usage().into()))?;
                    i += 2;
                }
                value if value.starts_with("--depth=") => {
                    depth = value[8..]
                        .parse()
                        .map_err(|_| CallgraphError::Usage(callers_usage().into()))?;
                    i += 1;
                }
                "--project" if i + 1 < args.len() => {
                    project = Some(PathBuf::from(&args[i + 1]));
                    i += 2;
                }
                value if value.starts_with("--project=") => {
                    project = Some(PathBuf::from(&value[10..]));
                    i += 1;
                }
                value if !value.starts_with('-') && pattern.is_none() => {
                    pattern = Some(&args[i]);
                    i += 1;
                }
                _ => return Err(CallgraphError::Usage(callers_usage().into())),
            }
        }
        let Some(pattern) = pattern else {
            return Err(CallgraphError::Usage(callers_usage().into()));
        };
        if depth == 0 {
            return Err(CallgraphError::Usage(callers_usage().into()));
        }
        let target = definition_target(pattern, project.as_deref());
        match target {
            Some((file, method)) if !by_layer => Ok(Self::CallersOf {
                file,
                method,
                depth,
                project,
                full,
            }),
            None if definition => Err(CallgraphError::Usage(crate::tf!(
                "No such file in '{pattern}' — expected <file>::<method>",
                "Nincs ilyen fájl ebben: '{pattern}' — a várt alak <fájl>::<metódus>"
            ))),
            // `Osztály.mező`: a mező írói és azok hívói (üres `file`); ha nem PHP-mező, a parancs mintaként keresi
            None if !by_layer && !json && field_target(pattern) => Ok(Self::CallersOf {
                file: PathBuf::new(),
                method: pattern.clone(),
                depth,
                project,
                full,
            }),
            _ => Ok(Self::Callers {
                pattern: pattern.clone(),
                depth,
                project,
                by_layer,
                json,
            }),
        }
    }

    /// A nyers JSON-elemzés: `[--json] [--lang <id,...>] [--cache <fájl>] [--no-cache] <fájl|mappa>…`. A `--json`
    /// csak ezt a módot választja ki (`bare_args`), saját jelentése nincs.
    fn parse_analyze(args: Vec<String>) -> Result<Self> {
        let mut paths = Vec::new();
        let mut lang = None;
        let mut cache = None;
        let mut no_cache = false;
        let expects_value = |flag: &str| {
            CallgraphError::Usage(crate::tf!(
                "{flag} expects a value (callgraph help json)",
                "a {flag} értéket vár (callgraph help json)"
            ))
        };
        let mut it = args.into_iter().filter(|arg| arg != "--json");
        while let Some(arg) = it.next() {
            if arg == "--no-cache" {
                no_cache = true;
            } else if arg == "--lang" {
                let value = it.next().ok_or_else(|| expects_value("--lang"))?;
                lang = Some(parse_lang(&value)?);
            } else if let Some(value) = arg.strip_prefix("--lang=") {
                lang = Some(parse_lang(value)?);
            } else if arg == "--cache" {
                let value = it.next().ok_or_else(|| expects_value("--cache"))?;
                cache = Some(PathBuf::from(value));
            } else if let Some(value) = arg.strip_prefix("--cache=") {
                cache = Some(PathBuf::from(value));
            } else if arg.starts_with("--")
                && !matches!(arg.as_str(), "--" | "--project" | "--label")
                && !arg.starts_with("--project=")
            {
                // ismeretlen kapcsoló: nem út, így nem indul el az elemzés (és nem ömlik ki nyers JSONL)
                return Err(CallgraphError::Usage(crate::tf!(
                    "unknown option {arg}; --json / --lang / --cache / --no-cache (raw JSON) take only paths; views: callgraph <path> --format <name> (callgraph --help)",
                    "ismeretlen kapcsoló: {arg}; a --json / --lang / --cache / --no-cache (nyers JSON) mellett csak út állhat; nézet: callgraph <út> --format <név> (callgraph --help)"
                )));
            } else {
                paths.push(PathBuf::from(arg));
            }
        }
        if paths.is_empty() {
            return Err(CallgraphError::Usage(
                crate::t!(
                    "callgraph <file|dir>[::method] [options] | callgraph <command> …  (callgraph --help)",
                    "callgraph <fájl|mappa>[::metódus] [kapcsolók] | callgraph <parancs> …  (callgraph --help)"
                )
                .into(),
            ));
        }
        Ok(Self::Analyze {
            paths,
            lang,
            cache,
            no_cache,
        })
    }

    fn parse_prune(args: &[String]) -> Result<Self> {
        let mut paths = Vec::new();
        let mut cache = None;
        let mut dry_run = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--cache" if cache.is_none() && i + 1 < args.len() => {
                    i += 1;
                    cache = Some(PathBuf::from(&args[i]));
                }
                "--dry-run" if !dry_run => dry_run = true,
                value if value.starts_with("--cache=") && cache.is_none() => {
                    cache = Some(PathBuf::from(&value[8..]));
                }
                value if !value.starts_with('-') => paths.push(PathBuf::from(value)),
                _ => return Err(CallgraphError::Usage(prune_usage().into())),
            }
            i += 1;
        }
        Ok(Self::Prune {
            paths,
            cache,
            dry_run,
        })
    }
}

fn parse_lang(value: &str) -> Result<Vec<String>> {
    let available = LanguageRegistry::with_defaults().language_ids();
    let ids: Vec<String> = value.split(',').map(str::trim).map(str::to_owned).collect();
    if ids.iter().any(String::is_empty) {
        return Err(CallgraphError::Usage(crate::tf!(
            "empty --lang id; available ids: {}",
            "üres --lang id; lehetséges id-k: {}",
            available.join(", ")
        )));
    }
    if let Some(unknown) = ids
        .iter()
        .find(|id| !available.iter().any(|known| known == id))
    {
        return Err(CallgraphError::Usage(crate::tf!(
            "unknown language id: {unknown}; available ids: {}",
            "ismeretlen nyelv-id: {unknown}; lehetséges id-k: {}",
            available.join(", ")
        )));
    }
    Ok(ids)
}

/// A `--limit` értéke: pozitív egész, különben használati hiba.
fn bad_limit(value: &str) -> Result<usize> {
    value.parse().map_err(|_| {
        CallgraphError::Usage(crate::tf!(
            "--limit needs a whole number, got: {value}",
            "A --limit egész számot vár, kaptam: {value}"
        ))
    })
}
/// A `show` kapcsolóinak gyűjtött értékei (a `parse_show` közbülső állapota).
struct ShowOpts {
    paths: Vec<PathBuf>,
    project: Option<PathBuf>,
    label: Option<String>,
    format: String,
    full: bool,
    limit: Option<usize>,
    lines: Option<String>,
    strings: Option<String>,
    const_filter: Option<String>,
    touches: Option<String>,
    body: bool,
    body_mode: BodyMode,
    grep: Option<String>,
    category: Option<Vec<String>>,
    depth: usize,
    guess: bool,
    notes: Option<String>,
    layers: LayerArgs,
    compact: bool,
    tests: bool,
    budget: Option<usize>,
}

impl ShowOpts {
    /// Végigolvassa a kapcsolókat és az utakat; ismeretlen kapcsolónál használati hiba.
    fn scan(args: &[String]) -> Result<Self> {
        let mut opts = Self {
            paths: Vec::new(),
            project: None,
            label: None,
            format: "outline".to_owned(),
            full: false,
            limit: None,
            lines: None,
            strings: None,
            const_filter: None,
            touches: None,
            body: false,
            body_mode: BodyMode::Compact,
            grep: None,
            category: None,
            depth: 1,
            guess: false,
            notes: None,
            layers: LayerArgs::default(),
            compact: false,
            tests: false,
            budget: None,
        };
        let mut i = 0;
        while i < args.len() {
            if let Some(used) = opts.layers.take(&args[i..])? {
                i += used;
                continue;
            }
            i += opts.take(args, i)?;
        }
        Ok(opts)
    }

    /// Az `i`. argumentum feldolgozása; a felhasznált argumentumok számát adja.
    fn take(&mut self, args: &[String], i: usize) -> Result<usize> {
        match args[i].as_str() {
            "--budget" => {
                let next = args
                    .get(i + 1)
                    .and_then(|value| value.parse::<usize>().ok());
                self.budget =
                    Some(next.unwrap_or(crate::query::format::budget_layout::BUDGET_DEFAULT));
                Ok(1 + usize::from(next.is_some()))
            }
            x if x.starts_with("--budget=") => {
                self.budget = Some(
                    x[9..]
                        .parse()
                        .map_err(|_| CallgraphError::Usage(show_usage().into()))?,
                );
                Ok(1)
            }
            "--tests" => {
                self.tests = true;
                Ok(1)
            }
            "--compact" => {
                self.compact = true;
                Ok(1)
            }
            x if x.starts_with("CALLGRAPH_OUT_LIMIT=") => {
                self.limit = x.split_once('=').and_then(|(_, v)| v.parse().ok());
                Ok(1)
            }
            "--full" => {
                self.full = true;
                Ok(1)
            }
            "--body" => {
                self.body = true;
                Ok(1)
            }
            "--doc" => {
                self.body = true;
                if self.body_mode != BodyMode::Raw {
                    self.body_mode = BodyMode::Doc;
                }
                Ok(1)
            }
            "--raw" => {
                self.body = true;
                self.body_mode = BodyMode::Raw;
                Ok(1)
            }
            "--guess" => {
                self.guess = true;
                Ok(1)
            }
            "--depth" if i + 1 < args.len() => {
                self.depth = args[i + 1].parse().map_err(|_| bad_depth(&args[i + 1]))?;
                Ok(2)
            }
            x if x.starts_with("--depth=") => {
                self.depth = x[8..].parse().map_err(|_| bad_depth(&x[8..]))?;
                Ok(1)
            }
            "--limit" if i + 1 < args.len() => {
                self.limit = Some(bad_limit(&args[i + 1])?);
                Ok(2)
            }
            x if x.starts_with("--limit=") => {
                self.limit = Some(bad_limit(&x[8..])?);
                Ok(1)
            }
            x if !x.starts_with('-') => {
                self.paths.push(PathBuf::from(x));
                Ok(1)
            }
            _ => self.take_value(args, i),
        }
    }

    /// Az értéket váró kapcsolók (`--grep X` vagy `--grep=X` alak).
    fn take_value(&mut self, args: &[String], i: usize) -> Result<usize> {
        match args[i].as_str() {
            "--grep" if i + 1 < args.len() => {
                self.grep = Some(args[i + 1].clone());
                Ok(2)
            }
            x if x.starts_with("--grep=") => {
                self.grep = Some(x[7..].to_owned());
                Ok(1)
            }
            "--notes" if i + 1 < args.len() => {
                self.notes = Some(args[i + 1].clone());
                Ok(2)
            }
            x if x.starts_with("--notes=") => {
                self.notes = Some(x[8..].to_owned());
                Ok(1)
            }
            "--category" if i + 1 < args.len() => {
                self.category = Some(args[i + 1].split(',').map(str::to_owned).collect());
                Ok(2)
            }
            x if x.starts_with("--category=") => {
                self.category = Some(x[11..].split(',').map(str::to_owned).collect());
                Ok(1)
            }
            "--lines" if i + 1 < args.len() => {
                self.lines = Some(args[i + 1].clone());
                Ok(2)
            }
            x if x.starts_with("--lines=") => {
                self.lines = Some(x[8..].to_owned());
                Ok(1)
            }
            "--strings" if i + 1 < args.len() => {
                self.strings = Some(args[i + 1].clone());
                Ok(2)
            }
            x if x.starts_with("--strings=") => {
                self.strings = Some(x[10..].to_owned());
                Ok(1)
            }
            "--uses" if i + 1 < args.len() => {
                self.touches = Some(args[i + 1].clone());
                Ok(2)
            }
            x if x.starts_with("--uses=") => {
                self.touches = Some(x[7..].to_owned());
                Ok(1)
            }
            "--const" if i + 1 < args.len() => {
                self.const_filter = Some(args[i + 1].clone());
                Ok(2)
            }
            x if x.starts_with("--const=") => {
                self.const_filter = Some(x[8..].to_owned());
                Ok(1)
            }
            "--project" if i + 1 < args.len() => {
                self.project = Some(PathBuf::from(&args[i + 1]));
                Ok(2)
            }
            x if x.starts_with("--project=") => {
                self.project = Some(PathBuf::from(&x[10..]));
                Ok(1)
            }
            "--label" if i + 1 < args.len() => {
                self.label = Some(args[i + 1].clone());
                Ok(2)
            }
            x if x.starts_with("--label=") => {
                self.label = Some(x[8..].to_owned());
                Ok(1)
            }
            "--format" if i + 1 < args.len() => {
                self.format = args[i + 1].clone();
                Ok(2)
            }
            x if x.starts_with("--format=") => {
                self.format = x[9..].to_owned();
                Ok(1)
            }
            _ => Err(CallgraphError::Usage(show_usage().into())),
        }
    }
}

#[cfg(test)]
mod tests;
