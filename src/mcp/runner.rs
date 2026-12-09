//! A lekérdezés futtatása: a projekt-gyökér feloldása (alias a `projects.json`-ból, vagy a munkakönyvtár), majd a
//! meglévő `show` (a `locate` eszköznél a `locate`) parancs, a kimenete és a hibaszövege pufferbe gyűjtve.

use std::path::PathBuf;

use super::guard::ProjectRoot;
use super::params::{GenerateParams, RenameParams, UndoParams};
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
    /// A munkakönyvtár tömör profilja (egyszer számolva, az `initialize`-kor).
    startup: std::sync::OnceLock<String>,
}

impl ShowRunner {
    pub(crate) fn new(home: SkillHome, cwd: PathBuf) -> Self {
        Self {
            home,
            cwd,
            allowed: Vec::new(),
            startup: std::sync::OnceLock::new(),
        }
    }

    /// Az indításkor engedélyezett további gyökerek (`callgraph mcp --allow`).
    pub(crate) fn with_allowed(mut self, allowed: Vec<PathBuf>) -> Self {
        self.allowed = allowed;
        self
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
        let command = CliArgs::parse(args)
            .and_then(build_command)
            .map_err(|e| match e {
                // a használati sor MCP-n felesleges (a séma ismert): csak az üzenet
                CallgraphError::Usage(text) => {
                    CallgraphError::Usage(compact_usage(&text)).to_string()
                }
                other => other.to_string(),
            })?;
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
        let path = self.registry()?.root(alias).ok_or_else(|| {
            crate::tf!(
                "Unknown project alias: {alias} (see the 'projects' tool)",
                "Ismeretlen projekt-alias: {alias} (lásd a 'projects' eszközt)"
            )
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
        Self::execute(args, &root)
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
        Self::execute(args, &root)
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
        Self::execute_plain(args)
    }

    fn rename(&self, params: &RenameParams) -> Result<String, String> {
        let root = self.root(params.project.as_deref())?;
        let mut args = params.to_args();
        args.push("--project".to_owned());
        args.push(root.root().display().to_string());
        Self::execute_plain(args)
    }

    fn undo(&self, params: &UndoParams) -> Result<String, String> {
        let root = self.root(params.project.as_deref())?;
        let mut args = params.to_args();
        args.push("--project".to_owned());
        args.push(root.root().display().to_string());
        Self::execute_plain(args)
    }

    fn startup_note(&self) -> String {
        self.startup
            .get_or_init(|| super::guide::startup_note(&self.cwd, crate::i18n::lang()))
            .clone()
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
