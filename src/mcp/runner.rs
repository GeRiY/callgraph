//! A lekérdezés futtatása: a projekt-gyökér feloldása (alias a `projects.json`-ból, vagy a munkakönyvtár), majd a
//! meglévő `show` (a `locate` eszköznél a `locate`) parancs, a kimenete és a hibaszövege pufferbe gyűjtve.

use std::path::PathBuf;

use super::guard::ProjectRoot;
use super::params::{GenerateParams, ModifyParams, RenameParams, UndoParams};
use super::request::ShowQuery;
use crate::cli::{CliArgs, build_command, compact_usage};
use crate::error::CallgraphError;
use crate::skill::{ProjectRegistry, SkillHome};

/// Egy `show`-lekérdezés végrehajtója (DI: a szerver ezen át fut, a teszt cserélheti).
pub(crate) trait QueryRunner: Send + Sync {
    /// A lekérdezés szöveges kimenete, vagy a (kétnyelvű) hibaüzenet.
    fn run(&self, query: &ShowQuery) -> Result<String, String>;
    /// A regisztrált projektek: `alias<TAB>gyökér` soronként.
    fn projects(&self) -> Result<String, String>;
    /// A projekt-profil (`callgraph profile`) szövege; `project`: alias (`None` = a munkakönyvtár); `packages`: a
    /// közvetlen függőségek listája is (`--packages`).
    fn profile(&self, project: Option<&str>, full: bool, packages: bool) -> Result<String, String> {
        let _ = (project, full, packages);
        Err(crate::t!(
            "project_profile is not available",
            "a project_profile nem érhető el"
        )
        .into())
    }
    /// Egy függőség használata (`callgraph uses`); `calls`: fájlonként minden hívás-sor (`--calls`).
    fn uses(&self, project: Option<&str>, package: &str, calls: bool) -> Result<String, String> {
        let _ = (project, package, calls);
        Err(crate::t!(
            "package_usage is not available",
            "a package_usage nem érhető el"
        )
        .into())
    }
    /// A függőség-vizsgálat (`callgraph deps`): fölösleges, hiányzó és csak dev függőségek (`project_profile`
    /// `deps: true`).
    fn deps(&self, project: Option<&str>) -> Result<String, String> {
        let _ = project;
        Err(crate::t!(
            "project_profile is not available",
            "a project_profile nem érhető el"
        )
        .into())
    }
    /// Az `initialize` útmutatójának vége: a munkakönyvtár tömör profilja, vagy tipp a `project_profile`-ra.
    fn startup_note(&self) -> String {
        String::new()
    }
    /// A ritkán kellő eszközök közül melyik kerül a `tools/list`-be (indulási token); alapból mind.
    fn listing(&self) -> Listing {
        Listing::default()
    }
    /// Egy korábbi eredmény javasolt következő lépése(i) (`next` eszköz, `crate::next`): `id` (`r7`), a választások.
    fn next(&self, project: Option<&str>, id: &str, choices: &[usize]) -> Result<String, String> {
        let _ = (project, choices);
        Err(unknown_result(id))
    }
    /// Kód generálása (`generate` eszköz, opt-in, `crate::generate`): a CLI `gen` parancsának kimenete.
    fn generate(&self, params: &GenerateParams) -> Result<String, String> {
        let _ = params;
        Err(crate::t!("generate is not available", "a generate nem érhető el").into())
    }
    /// Biztonságos átnevezés (`rename` eszköz, opt-in, `crate::rename`): a CLI `rename` parancsának kimenete.
    fn rename(&self, params: &RenameParams) -> Result<String, String> {
        let _ = params;
        Err(crate::t!("rename is not available", "a rename nem érhető el").into())
    }
    /// Az utolsó generálás / átnevezés visszavonása (`undo` eszköz, opt-in): a CLI `undo` parancsának kimenete.
    fn undo(&self, params: &UndoParams) -> Result<String, String> {
        let _ = params;
        Err(crate::t!("undo is not available", "az undo nem érhető el").into())
    }
    /// Címzett sor-szerkesztés (`modify` eszköz, opt-in, `crate::modify`): a CLI `modify` parancsának kimenete.
    fn modify(&self, params: &ModifyParams) -> Result<String, String> {
        let _ = params;
        Err(crate::t!("modify is not available", "a modify nem érhető el").into())
    }
}

/// Egy sor hozzáfűzése a szöveghez: a sortörés előtte pótolva, a sor végén törés.
pub(crate) fn push_line(text: &mut String, line: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line);
    text.push('\n');
}

/// A végrehajtó csomagolása: a szöveges eredményt adó eszközök (`run`, `projects`, `profile`, `uses`, `deps`, `next`)
/// sikeres kimenetét az `decorate` alakítja (pl. záró sor); a többi hívás változatlanul átmegy.
pub(crate) struct Decorated<F> {
    inner: std::sync::Arc<dyn QueryRunner>,
    decorate: F,
}

impl<F: Fn(String) -> String + Send + Sync> Decorated<F> {
    pub(crate) fn new(inner: std::sync::Arc<dyn QueryRunner>, decorate: F) -> Self {
        Self { inner, decorate }
    }
}

impl<F: Fn(String) -> String + Send + Sync> QueryRunner for Decorated<F> {
    fn run(&self, query: &ShowQuery) -> Result<String, String> {
        self.inner.run(query).map(&self.decorate)
    }

    fn projects(&self) -> Result<String, String> {
        self.inner.projects().map(&self.decorate)
    }

    fn profile(&self, project: Option<&str>, full: bool, packages: bool) -> Result<String, String> {
        self.inner
            .profile(project, full, packages)
            .map(&self.decorate)
    }

    fn uses(&self, project: Option<&str>, package: &str, calls: bool) -> Result<String, String> {
        self.inner.uses(project, package, calls).map(&self.decorate)
    }

    fn deps(&self, project: Option<&str>) -> Result<String, String> {
        self.inner.deps(project).map(&self.decorate)
    }

    fn startup_note(&self) -> String {
        self.inner.startup_note()
    }

    fn listing(&self) -> Listing {
        self.inner.listing()
    }

    fn next(&self, project: Option<&str>, id: &str, choices: &[usize]) -> Result<String, String> {
        self.inner.next(project, id, choices).map(&self.decorate)
    }

    fn generate(&self, params: &GenerateParams) -> Result<String, String> {
        self.inner.generate(params)
    }

    fn rename(&self, params: &RenameParams) -> Result<String, String> {
        self.inner.rename(params)
    }

    fn undo(&self, params: &UndoParams) -> Result<String, String> {
        self.inner.undo(params)
    }

    fn modify(&self, params: &ModifyParams) -> Result<String, String> {
        self.inner.modify(params)
    }
}

/// A helyzettől függő eszközök a `tools/list`-ben: minden munkamenet elején fizetett séma csak akkor, ha az eszköz
/// most adhat választ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Listing {
    /// `notes`: van jegyzet a munkakönyvtár vagy egy regisztrált projekt alatt.
    pub notes: bool,
    /// `projects`: van regisztrált alias, vagy a munkakönyvtár nem projekt (pl. Claude Desktop).
    pub projects: bool,
}

impl Default for Listing {
    fn default() -> Self {
        Self {
            notes: true,
            projects: true,
        }
    }
}

/// Az ismeretlen / lejárt eredmény-azonosító üzenete.
pub(crate) fn unknown_result(id: &str) -> String {
    crate::tf!(
        "Unknown or expired result id: {id} — run the query again.",
        "Ismeretlen vagy lejárt eredmény-azonosító: {id} — futtasd újra a lekérdezést."
    )
}

/// Az éles végrehajtó: a skill-mappa registryje és a szerver munkakönyvtára.
pub(crate) struct ShowRunner {
    home: SkillHome,
    cwd: PathBuf,
    /// A `--allow` gyökerek: a projekt-gyökéren kívül is elfogadott utak (alapból üres).
    allowed: Vec<PathBuf>,
    /// A munkakönyvtár tömör profilja (egyszer számolva, a szerver indulásakor); `None`: a munkakönyvtár nem projekt.
    startup: std::sync::OnceLock<Option<String>>,
    /// A munkamenetben megmutatott fájlok verziója (a `modify` sorszámos szerkesztéseinek őre, `seen`).
    seen: super::seen::Seen,
}

impl ShowRunner {
    pub(crate) fn new(home: SkillHome, cwd: PathBuf) -> Self {
        Self {
            home,
            cwd,
            allowed: Vec::new(),
            startup: std::sync::OnceLock::new(),
            seen: super::seen::Seen::default(),
        }
    }

    /// Az indításkor engedélyezett további gyökerek (`callgraph mcp --allow`).
    pub(crate) fn with_allowed(mut self, allowed: Vec<PathBuf>) -> Self {
        self.allowed = allowed;
        self
    }

    /// A munkakönyvtár tömör profilja (a nevekből, elemzés nélkül); `None`, ha a munkakönyvtár nem projekt.
    fn startup_profile(&self) -> Option<&str> {
        self.startup
            .get_or_init(|| crate::profile::startup_summary(&self.cwd, crate::i18n::lang()))
            .as_deref()
    }

    /// Van-e (nem üres) jegyzetfájl a gyökér alatt; csak metaadat, a fájl olvasása nélkül.
    fn has_notes(root: &std::path::Path) -> bool {
        std::fs::metadata(crate::notes::NoteStore::at_root(root).path())
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    }

    /// Az `impact` közvetlenül, a CLI-parancs megkerülésével: az a folyamat stdin-jét zárolja (`--diff -` miatt), a
    /// szerver stdin-jét viszont a protokoll olvasója tartja zárolva, amíg a következő üzenetre vár — a hívás addig
    /// nem térne vissza. Itt a diff forrása mindig a git (`ShowQuery::impact` a `-` forrást elutasítja).
    fn impact(project: Option<String>, request: &crate::impact::Request) -> Result<String, String> {
        let root = match project {
            Some(root) => PathBuf::from(root),
            None => std::env::current_dir().map_err(|e| e.to_string())?,
        };
        crate::impact::run(&root, request, &mut std::io::empty()).map_err(|e| match e {
            // egy sor (nincs git, nem repó, hibás tartomány), a „használat:” előtag nélkül — mint a CLI-ben
            CallgraphError::Usage(message) => message,
            other => other.to_string(),
        })
    }

    /// Egy CLI-parancs futtatása pufferbe: siker → a kimenet (bekapcsolt javaslatoknál a végén a javaslat-sorral,
    /// `crate::next`), hiba → a hibaszöveg.
    fn execute(args: Vec<String>, root: &ProjectRoot) -> Result<String, String> {
        let mut text = Self::execute_plain(args.clone())?;
        if crate::next::enabled() {
            let project = Some(root.label()).filter(|label| !label.contains('/'));
            if let Some(line) = crate::next::annotate(&args, root.root(), &text, project) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        Ok(text)
    }

    /// `find_callers` `Osztály.mező` mintával (`Order.status`): ha a cél a projekt egy PHP-osztályának ismert mezője
    /// (deklarált, írt vagy olvasott — ugyanaz a feltétel, mint a CLI-ben), a CLI mező-módja fut (`callers
    /// <Osztály>.<mező> --depth <n>`: a mező írói és azok hívói). Különben `None`: a minta minta marad (`--grep`).
    fn field_mode(query: &ShowQuery, root: &ProjectRoot) -> Option<Result<String, String>> {
        let (pattern, depth, full) = query.field_target()?;
        let (class, field) = pattern.rsplit_once('.')?;
        let class = class.trim_start_matches('\\');
        let (namespace, class) = match class.rsplit_once('\\') {
            Some((namespace, class)) => (Some(namespace), class),
            None => (None, class),
        };
        // a mező-keresés a parancs előtt: a nem mező mintánál (`Inertia.render`) a `callers` hiába futna
        let access = crate::field::access::scan_in(root.root(), namespace, class, field);
        let known = !access.classes.is_empty()
            && (access.declared.is_some() || access.write_count + access.read_count > 0);
        if !known {
            return None;
        }
        let mut args = vec![
            "callers".to_owned(),
            "--project".to_owned(),
            root.root().display().to_string(),
            "--depth".to_owned(),
            depth.to_owned(),
        ];
        if full {
            args.push("--full".to_owned());
        }
        args.push(pattern.to_owned());
        Some(Self::execute(args, root))
    }

    /// `find_callers` fájlhoz kötött céllal (fájlnak látszó minta: `app/X.php::m`, vagy `path` + `method`), amelynek
    /// a fájlja nincs meg a gyökér alatt: a CLI `callers` parancsának őszinte hibája (`Not found: … (and no call
    /// target matches '…')`, alatta a leghasonlóbb indexelt fájlok: `Did you mean …`). Ha a `callers` nem hibázik (a
    /// mintára mégis van hívás-cél), vagy a fájl megvan, `None`: a szokásos válasz megy tovább. A fájl-rész a gyökérre ellenőrzött (kívül eső út:
    /// `None`, azt a `--grep` ág utasítja el vagy keresi mintaként).
    fn missing_file(query: &ShowQuery, root: &ProjectRoot) -> Option<String> {
        let (file, method, depth) = query.file_target()?;
        let relative = root.resolve(file).ok()?;
        if root.root().join(&relative).is_file() {
            return None;
        }
        let args = vec![
            "callers".to_owned(),
            "--project".to_owned(),
            root.root().display().to_string(),
            "--depth".to_owned(),
            depth.to_owned(),
            format!("{relative}::{method}"),
        ];
        Self::execute_plain(args).err()
    }

    fn execute_plain(args: Vec<String>) -> Result<String, String> {
        // a használati sor MCP-n felesleges (a séma ismert): csak az üzenet
        let usage = |e: CallgraphError| match e {
            CallgraphError::Usage(text) => CallgraphError::Usage(compact_usage(&text)).to_string(),
            other => other.to_string(),
        };
        let parsed = match CliArgs::parse(args).map_err(usage)? {
            CliArgs::Impact {
                source,
                depth,
                project,
                compact,
                json,
                full,
                cochange,
            } => {
                let request = crate::impact::Request {
                    source,
                    depth,
                    compact,
                    json,
                    full,
                    cochange,
                };
                return Self::impact(project, &request);
            }
            other => other,
        };
        let command = build_command(parsed).map_err(usage)?;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command.run(&mut out, &mut err).map_err(|e| e.to_string())?;
        // a `CALLGRAPH_STRICT` csak a CLI-é: itt a 3-as kód (szintaktikai hibás fájl) is siker, a `⚠` sor a kimenetben
        if code != 0 && code != crate::cli::strict::STRICT_EXIT_CODE {
            return Err(String::from_utf8_lossy(&err).trim_end().to_owned());
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn registry(&self) -> Result<ProjectRegistry, String> {
        ProjectRegistry::load_cached(self.home.registry_file()).map_err(|e| e.to_string())
    }

    /// Alias → a registry gyökere; alias nélkül a munkakönyvtár.
    fn root(&self, project: Option<&str>) -> Result<ProjectRoot, String> {
        let Some(alias) = project.filter(|a| !a.is_empty()) else {
            return ProjectRoot::new(&self.cwd, self.cwd.display().to_string())
                .map(|root| root.with_allowed(&self.allowed));
        };
        // az alias nyer; ha nincs ilyen, egy létező abszolút mappa-út is gyökér (a címke maga az út)
        let dir = PathBuf::from(alias);
        let registry = match self.registry() {
            Ok(registry) => registry,
            Err(_) if dir.is_absolute() && dir.is_dir() => {
                return ProjectRoot::new(&dir, alias.to_owned())
                    .map(|root| root.with_allowed(&self.allowed));
            }
            Err(error) => return Err(error),
        };
        if registry.root(alias).is_none() && dir.is_absolute() && dir.is_dir() {
            return ProjectRoot::new(&dir, alias.to_owned())
                .map(|root| root.with_allowed(&self.allowed));
        }
        let path = registry.root(alias).ok_or_else(|| {
            if registry.roots().is_empty() {
                // nincs alias: a `projects` eszköz ilyenkor nincs is a listán
                crate::tf!(
                    "Unknown project alias: {alias} (no alias is registered; omit 'project' to use the server's working directory)",
                    "Ismeretlen projekt-alias: {alias} (nincs regisztrált alias; a 'project' nélkül a szerver munkakönyvtára a gyökér)"
                )
            } else {
                crate::tf!(
                    "Unknown project alias: {alias} (see the 'projects' tool)",
                    "Ismeretlen projekt-alias: {alias} (lásd a 'projects' eszközt)"
                )
            }
        })?;
        ProjectRoot::new(&PathBuf::from(path), alias.to_owned())
            .map(|root| root.with_allowed(&self.allowed))
    }
}

impl QueryRunner for ShowRunner {
    fn run(&self, query: &ShowQuery) -> Result<String, String> {
        let _timing = crate::timing::span("mcp_call");
        let root = self.root(query.project.as_deref())?;
        if let Some(message) = Self::missing_file(query, &root) {
            return Err(message);
        }
        if let Some(answer) = Self::field_mode(query, &root) {
            return answer;
        }
        let mut args = query.head(&root);
        args.extend(query.to_args(&root)?);
        let answer = Self::execute(args, &root);
        if answer.is_ok() && query.shows_a_file() {
            let rel = query.path().trim_start_matches("./");
            self.seen.record(&root.root().join(rel));
        }
        answer
    }

    fn profile(&self, project: Option<&str>, full: bool, packages: bool) -> Result<String, String> {
        let root = self.root(project)?;
        let mut args = vec![
            "profile".to_owned(),
            "--project".to_owned(),
            root.root().display().to_string(),
        ];
        if full {
            args.push("--full".into());
        }
        if packages {
            args.push("--packages".into());
        }
        Self::execute(args, &root).map(|text| mcp_profile_tip(&text))
    }

    fn deps(&self, project: Option<&str>) -> Result<String, String> {
        let root = self.root(project)?;
        let args = vec![
            "deps".to_owned(),
            "--project".to_owned(),
            root.root().display().to_string(),
        ];
        Self::execute(args, &root)
    }

    fn uses(&self, project: Option<&str>, package: &str, calls: bool) -> Result<String, String> {
        let root = self.root(project)?;
        let mut args = vec![
            "uses".to_owned(),
            package.to_owned(),
            "--project".to_owned(),
            root.root().display().to_string(),
        ];
        if calls {
            args.push("--calls".into());
        }
        Self::execute(args, &root)
    }

    fn next(&self, project: Option<&str>, id: &str, choices: &[usize]) -> Result<String, String> {
        let root = self.root(project)?;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = crate::next::run_choices(root.root(), id, choices, &mut out, &mut err)
            .map_err(|e| e.to_string())?;
        if code != 0 && code != crate::cli::strict::STRICT_EXIT_CODE {
            return Err(String::from_utf8_lossy(&err).trim_end().to_owned());
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn generate(&self, params: &GenerateParams) -> Result<String, String> {
        let root = self.root(params.project.as_deref())?;
        let mut args = params.to_args();
        args.push("--project".to_owned());
        args.push(root.root().display().to_string());
        // más fájlokat is írhat: a látott verziók már nem érvényesek
        self.seen.clear();
        Self::execute_plain(args)
    }

    fn rename(&self, params: &RenameParams) -> Result<String, String> {
        let root = self.root(params.project.as_deref())?;
        let mut args = params.to_args();
        args.push("--project".to_owned());
        args.push(root.root().display().to_string());
        // más fájlokat is írhat: a látott verziók már nem érvényesek
        self.seen.clear();
        Self::execute_plain(args)
    }

    fn undo(&self, params: &UndoParams) -> Result<String, String> {
        let root = self.root(params.project.as_deref())?;
        let mut args = params.to_args();
        args.push("--project".to_owned());
        args.push(root.root().display().to_string());
        // más fájlokat is írhat: a látott verziók már nem érvényesek
        self.seen.clear();
        Self::execute_plain(args)
    }

    fn modify(&self, params: &ModifyParams) -> Result<String, String> {
        let root = self.root(params.project.as_deref())?;
        // a látott verzió a sorszámos szerkesztésekhez (az agentnek nem kell kiírnia)
        let params = self.seen.stamp(root.root(), params);
        let args = params.to_args(&root.root().display().to_string())?;
        let answer = Self::execute_plain(args);
        if let Ok(text) = &answer {
            self.seen.after_modify(root.root(), text);
        }
        answer
    }

    fn startup_note(&self) -> String {
        super::guide::startup_text(self.startup_profile(), crate::i18n::lang())
    }

    fn listing(&self) -> Listing {
        // hibás / hiányzó registry: nincs alias (a hívásnál a hiba úgyis megjelenik)
        let roots = self
            .registry()
            .map(|registry| registry.roots())
            .unwrap_or_default();
        Listing {
            notes: Self::has_notes(&self.cwd)
                || roots
                    .iter()
                    .any(|root| Self::has_notes(std::path::Path::new(root))),
            projects: !roots.is_empty() || self.startup_profile().is_none(),
        }
    }

    fn projects(&self) -> Result<String, String> {
        let registry = self.registry()?;
        let lines: Vec<String> = registry
            .list_lines()
            .iter()
            .filter_map(|line| line.split_once('\t').map(|(alias, _)| alias))
            .filter_map(|alias| registry.root(alias).map(|root| format!("{alias}\t{root}")))
            .collect();
        if lines.is_empty() {
            return Ok(crate::tf!(
                "No registered projects (registry: {}). Paths are resolved against the server's working directory: {}\n",
                "Nincs regisztrált projekt (registry: {}). Az utak a szerver munkakönyvtárához képest értendők: {}\n",
                self.home.registry_file().display(),
                self.cwd.display()
            ));
        }
        Ok(lines.join("\n") + "\n")
    }
}

/// A `project_profile` tippje MCP-nevekkel: a CLI-kapcsolós sor (`--layer`, `--layers`, `profile --full`) helyett a
/// paraméterek, röviden (a kapcsolók MCP-n nem léteznek). Más sor nem változik.
fn mcp_profile_tip(text: &str) -> String {
    let tip = crate::t!(
        "💡 one layer: `layer` (e.g. \"service\") on outline / search / find_callers; callers by layer: `by_layer`; details: `full: true`",
        "💡 egy réteg: `layer` (pl. \"service\") az outline / search / find_callers hívásban; hívók rétegenként: `by_layer`; részletek: `full: true`"
    );
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.starts_with('💡') && line.contains("--layer") {
            out.push_str(tip);
            out.push('\n');
        } else {
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_tip_names_mcp_parameters_and_keeps_the_other_lines() {
        let cli = "profile: laravel\n💡 one layer only: --layer service (MCP: layer); details: profile --full\n↪ r1 possible next: [1] x\n";
        let text = mcp_profile_tip(cli);
        assert!(text.starts_with("profile: laravel\n💡 "), "{text}");
        assert!(!text.contains("--"), "{text}");
        assert!(
            text.contains("`layer`") && text.contains("`by_layer`"),
            "{text}"
        );
        assert!(text.ends_with("↪ r1 possible next: [1] x\n"), "{text}");
        // tipp nélkül (`full: true`) változatlan
        assert_eq!(mcp_profile_tip("profile: x\n"), "profile: x\n");
    }

    /// A lista szűkítése csak a tudottan fölösleges eszközt rejti: a hamis / csomagoló végrehajtók alapból mindet mutatják.
    #[test]
    fn listing_shows_everything_by_default() {
        assert_eq!(
            Listing::default(),
            Listing {
                notes: true,
                projects: true
            }
        );
    }

    /// A `project` paraméter egy létező abszolút mappa útja is lehet (az alias nyer, ha van ilyen).
    #[test]
    fn an_existing_absolute_directory_is_accepted_as_the_project_root() {
        let dir = std::env::temp_dir();
        let home = SkillHome::new(
            dir.join("cg-no-such-skill-dir"),
            "skill".into(),
            dir.join("cg-no-such-skill-dir").join("projects.json"),
        );
        let runner = ShowRunner::new(home, dir.clone());
        let path = dir.display().to_string();
        let root = runner.root(Some(&path)).unwrap();
        assert_eq!(root.label(), path);
        assert_eq!(root.root(), dir.canonicalize().unwrap());
        // nem létező mappa (és nem alias): továbbra is ismeretlen alias
        let err = runner.root(Some("/no/such/dir/anywhere")).unwrap_err();
        assert!(
            err.contains("Unknown project alias") || err.contains("Ismeretlen"),
            "{err}"
        );
    }
}
