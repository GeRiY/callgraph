//! A bejárás kizárási szabályai (a `.gitignore` és a `.callgraphignore`), git-szemantikával: a `.gitignore`
//! mintái a saját mappájához relatívak (`/public/build` csak a mappa alatt közvetlenül, `public/build` bármely
//! szinten a mappa alatt, a `/`-re végződő csak mappára, `**`, `!`-es visszavétel, `#` megjegyzés), minden almappa
//! `.gitignore`-ja a saját mappájára hat, a mélyebb fájl mintája erősebb. A felmenők `.gitignore`-ja is számít, a
//! git-tároló gyökeréig (a `.git`-et tartalmazó mappa); tároló nélkül a fájlrendszer gyökeréig.
//!
//! A `.callgraphignore` soronként: `ext`, `.ext` vagy `*.ext` (csak betű / számjegy) → kiterjesztés-szabály, a
//! legközelebbi `.callgraphignore` érvényes (kis-/nagybetűtől függetlenül, mint eddig); minden más sor
//! `.gitignore`-minta a fájl mappájához relatívan (`public/build`, `/storage/`, `*.d.ts`, `!keep.js`). A
//! `.callgraphignore` mintái a `.gitignore` után jönnek, így felülírhatják (`!`).
//!
//! `protect <minta>` sor: a találó fájl BENNE marad a térképben (teljesen lekérdezhető), de védettnek számít, a
//! kimenet `🔒`-val jelöli (`is_protected`). Ugyanazok a szabályok (mappához relatív minta, beágyazott fájl, `!`);
//! a külön álló `protect` szó továbbra is sima kiterjesztés-szabály, a `protect` sor sosem zár ki fájlt.
//!
//! `deps-ignore <csomag>` sor (`laravel/pint`, `@types/*`): a `deps` függőség-vizsgálat erről a csomagról nem jelez;
//! a bejárásra nincs hatása (nem útminta).
//!
//! Kapcsoló: `--no-gitignore` (CLI) / `CALLGRAPH_GITIGNORE=0` (MCP, hook) — ekkor a `.gitignore` fájlok nem
//! számítanak; a `.callgraphignore` és a beépített kihagyott mappák igen. A projekt-gráf (`.callgraph/`) a két módot
//! nem keveri: kulcsa a fájl útja, és minden teljes hatókörű lekérdezés / `refresh` a bejárás aktuális fájllistájára
//! szűkíti (`ProjectGraph::refresh` `full`), így módváltás után a csak a másik módban látott fájlok kikerülnek (a
//! visszaváltás ezeket egyszer újraelemzi). Az MCP-szerver egy folyamaton belül egy módban fut (a változó induláskor).
//!
//! A minifikált / bundlolt JS / CSS biztonsági hálója nem itt van, hanem az elemzőben
//! (`lang::filetype::looks_minified`): ott a tartalom úgyis be van olvasva, a bejárásnak így nem kell minden JS / CSS
//! fájlba belenéznie (a meleg lekérdezés csak `stat`-ol), és a projekt-gráf megjegyzi az eredményt.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// A projektenkénti kizárások fájlja (a `.gitignore`-hoz hasonlóan a projektben, commitolható).
pub const IGNORE_FILE: &str = ".callgraphignore";
/// A git kizárási fájlja.
const GITIGNORE_FILE: &str = ".gitignore";
/// A `.gitignore` kikapcsolása: `CALLGRAPH_GITIGNORE=0` (a `--no-gitignore` kapcsoló is ezt állítja be, így a
/// gyermek-folyamatok — háttér-`refresh` — is öröklik).
pub const GITIGNORE_ENV: &str = "CALLGRAPH_GITIGNORE";

/// Figyelembe veszi-e a bejárás a `.gitignore` fájlokat (alapból igen; `CALLGRAPH_GITIGNORE=0` / `false` / `off`
/// / `no` kikapcsolja).
pub fn gitignore_enabled() -> bool {
    !std::env::var(GITIGNORE_ENV).is_ok_and(|value| switched_off(&value))
}

/// Kikapcsoló érték-e (`0`, `false`, `off`, `no`; kis-/nagybetűtől és szélső szóközöktől függetlenül).
fn switched_off(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no"
    )
}

/// A `dir`-re érvényes (a mappától felfelé a legközelebbi) `.callgraphignore` kizárt kiterjesztései, kisbetűvel.
pub fn excluded_extensions(dir: &Path) -> Vec<String> {
    let mut at = Some(dir);
    while let Some(candidate) = at {
        if let Ok(contents) = std::fs::read_to_string(candidate.join(IGNORE_FILE)) {
            return parse_ignore(&contents);
        }
        at = candidate.parent();
    }
    Vec::new()
}

/// A `.callgraphignore` kiterjesztés-szabályai (`md`, `.md`, `*.md` → `md`), kisbetűvel; a többi sor útminta
/// (`path_patterns`).
pub fn parse_ignore(contents: &str) -> Vec<String> {
    rule_lines(contents)
        .filter_map(extension_rule)
        .map(str::to_ascii_lowercase)
        .collect()
}

/// A `.callgraphignore` útmintái (minden sor, ami nem kiterjesztés-szabály), változatlanul.
pub fn path_patterns(contents: &str) -> Vec<&str> {
    rule_lines(contents)
        .filter(|line| {
            extension_rule(line).is_none()
                && !matches!(*line, "." | "*.")
                && protect_pattern(line).is_none()
                && deps_ignore_pattern(line).is_none()
        })
        .collect()
}

/// A `deps-ignore <csomag>` sor csomagneve / mintája (a szó után szóköz / tab és nem üres név kell); különben `None`.
pub fn deps_ignore_pattern(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("deps-ignore")?;
    let pattern = rest.trim_start();
    (pattern.len() < rest.len() && !pattern.is_empty()).then_some(pattern)
}

/// A `.callgraphignore` `deps-ignore` csomagnevei / mintái, változatlanul.
pub fn deps_ignore_patterns(contents: &str) -> Vec<&str> {
    rule_lines(contents)
        .filter_map(deps_ignore_pattern)
        .collect()
}

/// A `protect <minta>` sor mintája (a `protect` szó után szóköz / tab és nem üres minta kell); különben `None`.
pub fn protect_pattern(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix("protect")?;
    let pattern = rest.trim_start();
    (pattern.len() < rest.len() && !pattern.is_empty()).then_some(pattern)
}

/// A `.callgraphignore` `protect` mintái, változatlanul.
pub fn protect_patterns(contents: &str) -> Vec<&str> {
    rule_lines(contents).filter_map(protect_pattern).collect()
}

/// Egy mappa `protect` matchere, a `.callgraphignore` módosítási idejével (az MCP-folyamat is frissen lásson).
type ProtectEntry = (Option<std::time::SystemTime>, Option<Rc<Gitignore>>);

thread_local! {
    static PROTECT: std::cell::RefCell<HashMap<PathBuf, ProtectEntry>> = Default::default();
}

fn protect_matcher(dir: &Path) -> Option<Rc<Gitignore>> {
    let file = dir.join(IGNORE_FILE);
    let mtime = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    if let Some(entry) = PROTECT.with(|c| c.borrow().get(dir).cloned())
        && entry.0 == mtime
    {
        return entry.1;
    }
    let matcher = mtime
        .and_then(|_| std::fs::read_to_string(&file).ok())
        .and_then(|contents| {
            let mut builder = GitignoreBuilder::new(dir);
            let mut lines = 0usize;
            for pattern in protect_patterns(&contents) {
                if builder.add_line(Some(file.clone()), pattern).is_ok() {
                    lines += 1;
                }
            }
            builder.build().ok().filter(|m| lines > 0 && !m.is_empty())
        })
        .map(Rc::new);
    PROTECT.with(|c| {
        c.borrow_mut()
            .insert(dir.to_path_buf(), (mtime, matcher.clone()))
    });
    matcher
}

/// Védett-e a fájl (`protect` minta a felmenő mappák `.callgraphignore`-jában, a git-tároló gyökeréig; a mélyebb
/// fájl, azon belül a későbbi sor az erősebb). `file`: a lekérdezésben használt (abszolút vagy munkamappához
/// relatív) út.
pub fn is_protected(file: &Path) -> bool {
    let Ok(abs) = std::path::absolute(file) else {
        return false;
    };
    let mut dir = abs.parent();
    while let Some(current) = dir {
        if let Some(matcher) = protect_matcher(current) {
            let found = matcher.matched_path_or_any_parents(&abs, false);
            if found.is_ignore() {
                return true;
            }
            if found.is_whitelist() {
                return false;
            }
        }
        if current.join(".git").exists() {
            break;
        }
        dir = current.parent();
    }
    false
}

/// A védett fájl jelölője a kimenetben (a sor végén, két szóköz után).
pub const PROTECT_MARK: &str = "  🔒";

/// A `🔒` jelölő a fájl-sor végére, vagy üres, ha a fájl nem védett.
pub fn protect_mark(file: &str) -> &'static str {
    if is_protected(Path::new(file)) {
        PROTECT_MARK
    } else {
        ""
    }
}

/// A nem üres, nem megjegyzés sorok, a szélső szóközök nélkül.
fn rule_lines(contents: &str) -> impl Iterator<Item = &str> {
    contents
        .lines()
        .map(|line| line.trim_start_matches('\u{feff}').trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// `ext`, `.ext` vagy `*.ext` (az `ext` csak ASCII betű / számjegy) → az `ext`; különben `None`.
fn extension_rule(line: &str) -> Option<&str> {
    let ext = line
        .strip_prefix("*.")
        .or_else(|| line.strip_prefix('.'))
        .unwrap_or(line);
    (!ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric())).then_some(ext)
}

/// Egy mappára érvényes matcherek, a legkülsőtől a mappa sajátjáig.
type Layers = Rc<Vec<Rc<Gitignore>>>;

/// A mappánkénti szabályok egy bejáráshoz (vagy egy `includes` híváshoz): mappánként egyszer olvasva, a szülő
/// szabályaira építve.
pub(crate) struct IgnoreTree {
    gitignore: bool,
    layers: HashMap<PathBuf, Layers>,
    /// A mappák `.callgraphignore`-ja (`None`: nincs / nem olvasható), mappánként egyszer beolvasva: az útminták
    /// (`own`) és a kiterjesztés-szabályok (`excluded_extensions`) közös forrása.
    ignore_files: HashMap<PathBuf, Option<Rc<str>>>,
    /// A mappára érvényes kizárt kiterjesztések, a szülőére építve.
    extensions: HashMap<PathBuf, Rc<Vec<String>>>,
}

impl IgnoreTree {
    /// `gitignore`: a `.gitignore` fájlok is számítanak-e (a `.callgraphignore` mindig).
    pub(crate) fn new(gitignore: bool) -> Self {
        Self {
            gitignore,
            layers: HashMap::new(),
            ignore_files: HashMap::new(),
            extensions: HashMap::new(),
        }
    }

    /// A `dir`-re érvényes kizárt kiterjesztések — ugyanaz, mint a szabad `excluded_extensions` (a mappától
    /// felfelé a legközelebbi olvasható `.callgraphignore`, a projekt-gyökér fölött is), de a felmenők eredménye
    /// megmarad: egy bejárásban mappánként egy olvasás, nem a teljes felmenő-lánc.
    pub(crate) fn excluded_extensions(&mut self, dir: &Path) -> Rc<Vec<String>> {
        if let Some(found) = self.extensions.get(dir) {
            return found.clone();
        }
        let found = match self.ignore_file(dir) {
            Some(contents) => Rc::new(parse_ignore(&contents)),
            None => match dir.parent() {
                Some(parent) => self.excluded_extensions(parent),
                None => Rc::new(Vec::new()),
            },
        };
        self.extensions.insert(dir.to_path_buf(), found.clone());
        found
    }

    /// A mappa `.callgraphignore`-jának tartalma, ha olvasható (bejárásonként egyszer olvasva).
    fn ignore_file(&mut self, dir: &Path) -> Option<Rc<str>> {
        if let Some(found) = self.ignore_files.get(dir) {
            return found.clone();
        }
        let found: Option<Rc<str>> = std::fs::read_to_string(dir.join(IGNORE_FILE))
            .ok()
            .map(Rc::from);
        self.ignore_files.insert(dir.to_path_buf(), found.clone());
        found
    }

    /// Kizárja-e a `dir` mappa egy bejegyzését (`path`: a `dir` alatti teljes út, ugyanabban az alakban) a mappára
    /// érvényes minták közül a legerősebb: a mélyebb fájlé, azon belül a későbbi sor.
    pub(crate) fn ignored(&mut self, dir: &Path, path: &Path, is_dir: bool) -> bool {
        for matcher in self.layers_for(dir).iter().rev() {
            let found = matcher.matched(path, is_dir);
            if found.is_ignore() {
                return true;
            }
            if found.is_whitelist() {
                return false;
            }
        }
        false
    }

    fn layers_for(&mut self, dir: &Path) -> Layers {
        if let Some(layers) = self.layers.get(dir) {
            return layers.clone();
        }
        // a git-tároló gyökere fölé nem megy (a tárolón kívüli `.gitignore` nem a projekté)
        let top = dir.join(".git").exists();
        let parent = match dir.parent() {
            Some(parent) if !top => self.layers_for(parent),
            _ => Rc::new(Vec::new()),
        };
        let ignore = self.ignore_file(dir);
        let layers = match self.own(dir, ignore.as_deref()) {
            Some(own) => {
                let mut all = parent.to_vec();
                all.push(Rc::new(own));
                Rc::new(all)
            }
            None => parent,
        };
        self.layers.insert(dir.to_path_buf(), layers.clone());
        layers
    }

    /// A mappa saját mintái: a `.gitignore` (ha be van kapcsolva), utána a `.callgraphignore` útmintái. Hibás
    /// minta kimarad (a git is figyelmen kívül hagyja). `ignore`: a mappa `.callgraphignore`-ja (`ignore_file`).
    fn own(&self, dir: &Path, ignore: Option<&str>) -> Option<Gitignore> {
        let mut builder = GitignoreBuilder::new(dir);
        let mut lines = 0usize;
        if self.gitignore {
            let file = dir.join(GITIGNORE_FILE);
            if let Ok(contents) = std::fs::read_to_string(&file) {
                for line in contents.lines() {
                    let line = line.trim_start_matches('\u{feff}');
                    if builder.add_line(Some(file.clone()), line).is_ok() {
                        lines += 1;
                    }
                }
            }
        }
        let file = dir.join(IGNORE_FILE);
        if let Some(contents) = ignore {
            for line in path_patterns(contents) {
                if builder.add_line(Some(file.clone()), line).is_ok() {
                    lines += 1;
                }
            }
        }
        if lines == 0 {
            return None;
        }
        builder.build().ok().filter(|matcher| !matcher.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use crate::io::FileWalker;
    use crate::lang::LanguageRegistry;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// Ideiglenes projekt: létrehozza a fájlokat, a végén törlődik.
    struct Project(PathBuf);

    impl Project {
        fn new(files: &[(&str, &str)]) -> Self {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "callgraph-ignore-{}-{}",
                std::process::id(),
                N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            let root = path.canonicalize().unwrap();
            for (name, text) in files {
                let file = root.join(name);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, text).unwrap();
            }
            Self(root)
        }

        fn walker(gitignore: bool) -> FileWalker {
            FileWalker::for_registry(&LanguageRegistry::with_defaults()).with_gitignore(gitignore)
        }

        /// A bejárt fájlok a gyökérhez relatívan, `/`-rel, rendezve.
        fn walked(&self, gitignore: bool) -> Vec<String> {
            let mut files: Vec<String> = Self::walker(gitignore)
                .collect(std::slice::from_ref(&self.0), &mut |_| {})
                .iter()
                .map(|file| rel(&self.0, file))
                .collect();
            files.sort();
            files
        }

        /// Az `includes` döntése a fájlokra (a bejárással egyeznie kell), rendezve.
        fn included(&self, names: &[&str], gitignore: bool) -> Vec<String> {
            let walker = Self::walker(gitignore);
            let mut files: Vec<String> = names
                .iter()
                .filter(|name| walker.includes(&self.0, &self.0.join(name)))
                .map(|name| name.to_string())
                .collect();
            files.sort();
            files
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn rel(root: &Path, file: &Path) -> String {
        file.strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    }

    const FILES: [&str; 6] = [
        "app/A.php",
        "public/build/assets/app-CBW7lKWe.js",
        "public/build/manifest.js",
        "public/index.php",
        "resources/build/keep.js",
        "resources/js/Comp.vue",
    ];
    const ASSET: &str = "public/build/assets/app-CBW7lKWe.js";
    const MANIFEST: &str = "public/build/manifest.js";
    const KEEP: &str = "resources/build/keep.js";

    /// A Laravel + Vite projekt a megadott ignore-fájllal.
    fn laravel(ignore_name: &str, ignore: &str) -> Project {
        let mut files: Vec<(&str, &str)> = FILES.iter().map(|name| (*name, "x")).collect();
        files.push((ignore_name, ignore));
        Project::new(&files)
    }

    /// A bejárás és az `includes` ugyanazt adja: a várt listát.
    fn assert_walks(project: &Project, gitignore: bool, expected: &[String], label: &str) {
        let walked = project.walked(gitignore);
        let included = project.included(&FILES, gitignore);
        assert_eq!(walked, expected, "{label} (gitignore: {gitignore})");
        assert_eq!(included, expected, "{label} (gitignore: {gitignore})");
    }

    /// A `FILES` a kihagyottak nélkül, rendezve.
    fn without(skip: &[&str]) -> Vec<String> {
        FILES
            .iter()
            .filter(|name| !skip.contains(name))
            .map(|name| name.to_string())
            .collect()
    }

    /// Minden mintaforma, a bejárásban és az `includes`-ban ugyanúgy; kikapcsolt `.gitignore`-ral nem hat.
    #[test]
    fn gitignore_pattern_forms() {
        let cases: [(&str, Vec<&str>); 10] = [
            // gyökérhez kötött
            ("/public/build\n", vec![ASSET, MANIFEST]),
            // a középen álló `/` is a mappához köt
            ("public/build\n", vec![ASSET, MANIFEST]),
            ("public/build/\n", vec![ASSET, MANIFEST]),
            ("public/build/**\n", vec![ASSET, MANIFEST]),
            // `/` nélkül: bármely szinten
            ("build/\n", vec![ASSET, MANIFEST, KEEP]),
            ("**/assets\n", vec![ASSET]),
            ("*.js\n", vec![ASSET, MANIFEST, KEEP]),
            // megjegyzés és visszavétel
            ("# build output\n*.js\n!manifest.js\n", vec![ASSET, KEEP]),
            // a gyökérhez kötött minta mélyebb szinten nem illeszkedik
            ("/build\n", vec![]),
            // csak mappára: a fájlra nem
            ("manifest.js/\n", vec![]),
        ];
        for (pattern, skip) in cases {
            let project = laravel(".gitignore", pattern);
            assert_walks(&project, true, &without(&skip), pattern);
            assert_walks(&project, false, &without(&[]), pattern);
        }
    }

    /// Almappa `.gitignore`-ja a saját mappájához relatív; a mélyebb minta erősebb; egy visszavett mappa
    /// `*.js` fájljai kizártak maradnak (mint a gitnél).
    #[test]
    fn nested_gitignore_is_relative_to_its_folder() {
        let project = Project::new(&[
            (".gitignore", "*.js\n!/build/\n"),
            ("public/.gitignore", "/build\n"),
            ("resources/.gitignore", "!keep.js\n"),
            ("public/build/app.php", "x"),
            ("build/tool.js", "x"),
            ("resources/keep.js", "x"),
            ("resources/drop.js", "x"),
            ("a.php", "x"),
        ]);
        assert_eq!(project.walked(true), ["a.php", "resources/keep.js"]);
        let names = [
            "public/build/app.php",
            "build/tool.js",
            "resources/keep.js",
            "resources/drop.js",
            "a.php",
        ];
        let included = project.included(&names, true);
        assert_eq!(included, ["a.php", "resources/keep.js"]);
        assert_eq!(project.included(&names, false).len(), names.len());
    }

    /// A git-tároló gyökere fölötti `.gitignore` nem számít; a tárolón belül a felmenőké igen (almappát bejárva is).
    #[test]
    fn ancestor_gitignores_up_to_the_repository_root() {
        let project = Project::new(&[
            (".gitignore", "*.php\n"),
            ("repo/.git/HEAD", "ref: x"),
            ("repo/.gitignore", "/app/gen/\n"),
            ("repo/app/A.php", "x"),
            ("repo/app/gen/G.php", "x"),
        ]);
        let files: Vec<String> = Project::walker(true)
            .collect(&[project.0.join("repo/app")], &mut |_| {})
            .iter()
            .map(|file| rel(&project.0, file))
            .collect();
        assert_eq!(files, ["repo/app/A.php"]);
    }

    /// `.callgraphignore`: az útminta `.gitignore` nélkül és kikapcsolt `.gitignore`-ral is hat; a kiterjesztés-sor
    /// a régi módon; a `.gitignore` után jön, így `!`-tel visszaveheti.
    #[test]
    fn callgraphignore_paths_and_extensions() {
        for pattern in ["public/build\n", "/public/build/\n", "public/build/**\n"] {
            let project = laravel(super::IGNORE_FILE, pattern);
            for gitignore in [true, false] {
                assert_walks(&project, gitignore, &without(&[ASSET, MANIFEST]), pattern);
            }
        }
        let project = laravel(super::IGNORE_FILE, "vue\n*.PHP\n");
        assert_eq!(
            project.walked(true),
            without(&["app/A.php", "public/index.php", "resources/js/Comp.vue"])
        );
        let project = Project::new(&[
            (".gitignore", "/public/build\n"),
            (super::IGNORE_FILE, "!/public/build\n"),
            ("public/build/app.js", "x"),
        ]);
        assert_eq!(project.walked(true), ["public/build/app.js"]);
    }

    #[test]
    fn switch_values() {
        for off in ["0", " OFF ", "false", "no"] {
            assert!(super::switched_off(off), "{off:?}");
        }
        for on in ["1", "", "yes", "true"] {
            assert!(!super::switched_off(on), "{on:?}");
        }
    }

    /// A `protect` sor külön fajta: nem kiterjesztés, nem útminta; a puszta `protect` marad kiterjesztés-szabály.
    #[test]
    fn protect_lines_are_their_own_kind() {
        let text =
            "md\nprotect migrations/\nprotect\tapp/Generated/\nprotect\nprotects/\n# protect x\n";
        assert_eq!(
            super::protect_patterns(text),
            ["migrations/", "app/Generated/"]
        );
        assert_eq!(super::parse_ignore(text), ["md", "protect"]);
        assert_eq!(super::path_patterns(text), ["protects/"]);
    }

    /// A `deps-ignore` sor sem kiterjesztés, sem útminta: csak a `deps` vizsgálat kivétele.
    #[test]
    fn deps_ignore_lines_are_their_own_kind() {
        let text = "md\ndeps-ignore laravel/pint\ndeps-ignore\t@types/*\ndeps-ignore\nvendor/\n";
        assert_eq!(
            super::deps_ignore_patterns(text),
            ["laravel/pint", "@types/*"]
        );
        assert_eq!(super::path_patterns(text), ["deps-ignore", "vendor/"]);
        assert_eq!(super::parse_ignore(text), ["md"]);
    }

    /// Védett fájl a térképben marad; mappához relatív, beágyazott fájl, `!` visszavétel.
    #[test]
    fn protected_files_stay_in_the_walk() {
        let project = Project::new(&[
            (
                ".callgraphignore",
                "protect migrations/\nprotect *.gen.php\n",
            ),
            ("migrations/a.php", "x"),
            ("app/b.php", "x"),
            ("app/c.gen.php", "x"),
            ("sub/migrations/d.php", "x"),
            (
                "sub/.callgraphignore",
                "protect /lib/\nprotect !c.gen.php\n",
            ),
            ("sub/lib/e.php", "x"),
            ("sub/c.gen.php", "x"),
        ]);
        let names = [
            "migrations/a.php",
            "app/b.php",
            "app/c.gen.php",
            "sub/migrations/d.php",
            "sub/lib/e.php",
            "sub/c.gen.php",
        ];
        assert_eq!(project.included(&names, true).len(), names.len());
        let protected: Vec<&str> = names
            .into_iter()
            .filter(|n| super::is_protected(&project.0.join(n)))
            .collect();
        assert_eq!(
            protected,
            [
                "migrations/a.php",
                "app/c.gen.php",
                "sub/migrations/d.php",
                "sub/lib/e.php"
            ]
        );
        assert_eq!(super::protect_mark("/nonexistent/x.php"), "");
    }
}
